"""Exercise a local ACP client against Hotline's loopback MCP server.

Use the corresponding ignored Rust test on a Mac with Node and the agent CLI
on PATH. HOTLINE_TEST_ADAPTER names the installed ACP JavaScript entry point.
The model is a deterministic loopback HTTP server. Each trial runs with a
fresh HOME in its own process group and has no external network access.
"""

import json
import os
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from queue import Queue
from shutil import which


def find(name):
    binary = which(name)
    if not binary:
        raise RuntimeError("Install " + name + " before running this trial.")
    return str(Path(binary).resolve())


def sandbox(home):
    private = [
        ".ssh",
        ".config/gh",
        "Library/Keychains",
        "Library/Application Support/Hotline",
    ]
    deny = " ".join(f"(subpath {json.dumps(str(home / p))})" for p in private)
    return f"""(version 1)
(allow default)
(deny network-outbound)
(allow network-outbound (remote ip "localhost:*"))
(deny file-read* file-write* {deny})
"""


def j(data):
    return json.dumps(data, separators=(",", ":"))


def log(*args):
    print(*args, file=sys.stderr, flush=True)


def event(data, name=""):
    return (("event: " + name + "\n") if name else "") + "data: " + j(data) + "\n\n"


server_spec = json.loads(sys.stdin.readline())
granted = server_spec["read"]
edit = dict(granted, old_text=".padding(8)", new_text=".padding(16)")
TOOLS = ("desk_list", "desk_read", "desk_edit")
state = []


def toolcall(request):
    names = [t.get("name", "") for t in request.get("tools", [])]
    for group in request.get("tools", []):
        if group.get("name") == "mcp__hotline":
            names.extend(t["name"] for t in group.get("tools", []))

    def named(tool):
        found = [n for n in names if n == tool or n.endswith("__" + tool)]
        return found[0] if found else None

    # The only allowed model output is an approved MCP call in the trial.
    text = j(request.get("messages", request.get("input", [])))
    if not all(named(tool) for tool in TOOLS):
        return None
    if not state:
        state.append("list")
        return named("desk_list"), {}
    if state == ["list"] and "canWork" in text:
        state.append("read")
        return named("desk_read"), granted
    if state == ["list", "read"] and ".padding(8)" in text:
        state.append("edit")
        return named("desk_edit"), edit
    if state == ["list", "read", "edit"] and "Header.swift" in text:
        state.append("receipt")
    return None


def anthropic(b):
    tool = toolcall(b)
    model = b.get("model", "claude")
    data = dict(
        id="msg_trial" + str(len(state)),
        type="message",
        role="assistant",
        model=model,
        usage=dict(input_tokens=10, output_tokens=0),
        stop_reason=None,
        stop_sequence=None,
        content=[],
    )

    def e(typ, **payload):
        return event(dict(type=typ, **payload), typ)

    stream = e("message_start", message=data)
    if tool:
        content = dict(
            type="tool_use", id="toolu_v" + str(len(state)), name=tool[0], input={}
        )
        delta = dict(type="input_json_delta", partial_json=j(tool[1]))
        stop = "tool_use"
    else:
        content = dict(type="text", text="")
        delta = dict(type="text_delta", text="Local adapter trial complete.")
        stop = "end_turn"
    stream += e("content_block_start", index=0, content_block=content) + e(
        "content_block_delta", index=0, delta=delta
    )
    stream += e("content_block_stop", index=0)
    stream += e(
        "message_delta",
        delta=dict(stop_reason=stop, stop_sequence=None),
        usage=dict(output_tokens=15),
    )
    stream += e("message_stop")
    data.update(
        stop_reason=stop,
        content=[
            dict(content, input=tool[1]) if tool else dict(content, text=delta["text"])
        ],
    )
    return stream if b.get("stream") else data


def responses(b):
    tool = toolcall(b)
    k = str(len(state))
    response = dict(
        id="resp_" + k,
        object="response",
        created_at=int(time.time()),
        model=b.get("model", "gpt-5.1"),
        output=[],
        status="in_progress",
        error=None,
    )
    seq = []

    def e(typ, **payload):
        seq.append(event(dict(type=typ, sequence_number=len(seq), **payload), typ))

    e("response.created", response=response)
    if tool:
        item = dict(
            id="fc_" + k,
            call_id="call_" + k,
            type="function_call",
            name=tool[0],
            arguments="",
            status="in_progress",
        )
        if tool[0] in TOOLS:
            item["namespace"] = "mcp__hotline"
        e("response.output_item.added", output_index=0, item=item)
        e(
            "response.function_call_arguments.delta",
            item_id=item["id"],
            output_index=0,
            delta=j(tool[1]),
        )
        e(
            "response.function_call_arguments.done",
            item_id=item["id"],
            output_index=0,
            arguments=j(tool[1]),
        )
        item["arguments"] = j(tool[1])
    else:
        item = dict(
            id="msg_" + k,
            type="message",
            role="assistant",
            content=[],
            status="in_progress",
        )
        e("response.output_item.added", output_index=0, item=item)
        part = dict(type="output_text", annotations=[], text="")
        e(
            "response.content_part.added",
            item_id=item["id"],
            output_index=0,
            content_index=0,
            part=part,
        )
        part["text"] = "Local adapter trial complete."
        e(
            "response.output_text.delta",
            item_id=item["id"],
            output_index=0,
            content_index=0,
            delta=part["text"],
        )
        e(
            "response.output_text.done",
            item_id=item["id"],
            output_index=0,
            content_index=0,
            text=part["text"],
        )
        e(
            "response.content_part.done",
            item_id=item["id"],
            output_index=0,
            content_index=0,
            part=part,
        )
        item["content"].append(part)
    item["status"] = "completed"
    e("response.output_item.done", output_index=0, item=item)
    response.update(
        status="completed",
        output=[item],
        usage=dict(input_tokens=10, output_tokens=10, total_tokens=20),
    )
    e("response.completed", response=response)
    return "".join(seq)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, r, status=200):
        mime = "text/event-stream" if isinstance(r, str) else "application/json"
        body = (r if isinstance(r, str) else j(r)).encode()
        self.send_response(status)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.send({}, 405 if self.path == "/mcp" else 404)

    def do_POST(self):
        data = self.rfile.read(int(self.headers["Content-Length"]))
        if self.headers.get("Content-Encoding") == "gzip":
            import gzip

            data = gzip.decompress(data)
        if self.headers.get("Content-Encoding") == "zstd":
            data = subprocess.check_output([find("zstd"), "-d", "-c"], input=data)
        path = self.path.split("?")[0]
        b = json.loads(data)
        if path.endswith("/responses"):
            return self.send(responses(b))
        if path.endswith("/messages"):
            return self.send(anthropic(b))
        if path.endswith("/count_tokens"):
            return self.send({"input_tokens": 20})
        return self.send({}, 404)


def serve(lab, which_agent):
    base = "http://127.0.0.1:" + str(lab.server_port)
    url = server_spec["url"]
    assert url.startswith("http://127.0.0.1:")
    token = server_spec["token"]
    server = {
        "name": "hotline",
        "type": "http",
        "url": url,
        "headers": [{"name": "Authorization", "value": "Bearer " + token}],
    }
    with tempfile.TemporaryDirectory(
        prefix="local-provider-", dir="/private/tmp"
    ) as tmp:
        home = Path(tmp).resolve()
        project = home / "work"
        project.mkdir()
        (project / "Header.swift").write_text("home copy")
        config = home / ".codex"
        config.mkdir()
        (config / "config.toml").write_text(f'''
model="gpt-5.1"
model_provider="localtrial"
check_for_update_on_startup=false
[model_providers.localtrial]
name="QA"
base_url="{base}/v1"
wire_api="responses"
supports_websockets=false
[analytics]
enabled=false
[projects."{project}"]
trust_level="trusted"
''')
        cli = find(which_agent)
        node = subprocess.check_output(
            ["node", "-p", "process.execPath"], text=True
        ).strip()
        adapter = Path(os.environ["HOTLINE_TEST_ADAPTER"]).resolve(strict=True)
        env = dict(
            PATH=str(Path(node).parent) + ":/usr/bin:/bin:/usr/sbin",
            HOME=str(home),
            TMPDIR=str(home) + "/",
            LANG="en_US.UTF-8",
            CODEX_HOME=str(config),
            CODEX_PATH=cli,
            CODEX_API_KEY="local-test",
            OPENAI_API_KEY="local-test",
            OPENAI_BASE_URL=base + "/v1",
            CLAUDE_CODE_EXECUTABLE=cli,
            CLAUDE_CONFIG_DIR=str(home / ".claude"),
            CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1",
            DISABLE_TELEMETRY="1",
            DISABLE_AUTOUPDATER="1",
            ENABLE_TOOL_SEARCH="false",
            ANTHROPIC_BASE_URL=base,
            ANTHROPIC_API_KEY="local-test",
        )
        command = ["/usr/bin/sandbox-exec", "-p", sandbox(Path.home()), node, adapter]
        p = subprocess.Popen(
            command,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            env=env,
            cwd=project,
            start_new_session=True,
        )
        try:
            stream = Queue()

            def consume():
                for data in p.stdout:
                    try:
                        stream.put(json.loads(data))
                    except ValueError:
                        pass
                stream.put(None)

            threading.Thread(target=consume, daemon=True).start()

            def write(r):
                p.stdin.write((j(dict(r, jsonrpc="2.0")) + "\n").encode())
                p.stdin.flush()

            calls = {}

            def call(i, method, **args):
                write(dict(id=i, method=method, params=args))
                deadline = time.monotonic() + 50
                while time.monotonic() < deadline:
                    data = stream.get(timeout=max(0.25, deadline - time.monotonic()))
                    if data is None:
                        raise AssertionError("Adapter closed")
                    if "method" in data:
                        if data["method"] == "session/update":
                            u = data["params"]["update"]
                            if u.get("sessionUpdate") == "tool_call":
                                calls[u["toolCallId"]] = u
                        if data["method"] == "session/request_permission":
                            params = data["params"]
                            detail = calls.get(params["toolCall"]["toolCallId"], {})
                            request = detail.get("rawInput", {})
                            if (
                                which_agent == "claude"
                                and detail.get("title", "").startswith("hotline: desk_")
                            ):
                                request = {
                                    "server": "hotline",
                                    "tool": detail["title"].split(": ", 1)[1],
                                    "arguments": params["toolCall"].get("rawInput"),
                                }
                            args = request.get("arguments", {})
                            # Only the expected trial calls can get a single-use decision.
                            if (
                                request.get("server") != "hotline"
                                or request.get("tool") not in TOOLS
                                or args not in ({}, granted, edit)
                            ):
                                raise AssertionError("Unexpected permission request")
                            option = next(
                                o
                                for o in params["options"]
                                if o["kind"] == "allow_once"
                            )
                            write(
                                dict(
                                    id=data["id"],
                                    result={
                                        "outcome": {
                                            "outcome": "selected",
                                            "optionId": option["optionId"],
                                        }
                                    },
                                )
                            )
                        elif data.get("id") is not None:
                            write(
                                dict(
                                    id=data["id"],
                                    error={
                                        "code": -32601,
                                        "message": "Not enabled in trial",
                                    },
                                )
                            )
                        continue
                    if data.get("id") != i:
                        continue
                    if "error" in data:
                        raise AssertionError(
                            str(data["error"].get("message", "Error"))[:160].replace(
                                token, "[local]"
                            )
                        )
                    log(which_agent, method, "ok")
                    return data["result"]
                raise TimeoutError(method)

            init = call(
                1,
                "initialize",
                protocolVersion=1,
                clientCapabilities={
                    "fs": {"readTextFile": False, "writeTextFile": False}
                },
                clientInfo={"name": "Hotline", "version": "0.53"},
            )
            log("ACP", init.get("agentInfo"))
            session = call(2, "session/new", cwd=str(project), mcpServers=[server])[
                "sessionId"
            ]
            # In read-only mode the client asks the test for a one-time decision.
            if which_agent == "codex":
                call(4, "session/set_mode", sessionId=session, modeId="read-only")
            prompt = call(
                3,
                "session/prompt",
                sessionId=session,
                prompt=[
                    {
                        "type": "text",
                        "text": "Using only the Hotline desk_ tools, read Header.swift on Studio and increase padding to 16.",
                    }
                ],
            )
            log("Result", prompt.get("stopReason"), state)
            assert state == ["list", "read", "edit", "receipt"]
            assert prompt["stopReason"] == "end_turn"
            assert (project / "Header.swift").read_text() == "home copy"
        finally:
            p.stdin.close()
            try:
                p.wait(timeout=8)
            except subprocess.TimeoutExpired:
                p.terminate()
                p.wait(timeout=4)


if __name__ == "__main__":
    lab = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=lab.serve_forever, daemon=True).start()
    try:
        serve(lab, sys.argv[1])
    finally:
        lab.shutdown()
