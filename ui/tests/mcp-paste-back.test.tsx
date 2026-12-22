import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test";
import type { Window } from "happy-dom";
import type { Root } from "react-dom/client";
import { installDom } from "./dom";

// Loading the window's modules reads the platform, and the theme, before any test has a DOM.
Object.assign(globalThis, {
	window: { matchMedia: () => ({ matches: false, addEventListener() {} }) },
	localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
});
const { wire } = await import("../src/wire");
const { replaceDesks, setActiveDesk, wireFor } = await import("../src/desks");
const { McpOAuthControls } = await import("../src/components/Settings");
Reflect.deleteProperty(globalThis, "localStorage");

const server = { id: "linear", type: "http" as const, name: "Linear", url: "https://mcp.example/mcp", auth: { mode: "oauth" } };
const local = { id: "local", name: "This computer", kind: "local" as const, origin: "", token: "" };
const remote = { id: "server-1", name: "Studio", kind: "remote" as const, origin: "", token: "" };
const CALLBACK = "http://127.0.0.1:41777/oauth/callback/linear?code=secret-code&state=the-state";

type Call = { cmd: string; params: Record<string, unknown> };
let calls: Call[];
let answer: (call: Call) => unknown;
let root: Root | null;
let container: HTMLDivElement;
let dom: Window;
let act: typeof import("react").act;
let restores: (() => void)[];
let teardown: () => Promise<void>;

const pending = { serverId: "linear", status: "pending", loginId: "login-1", authorizationUrl: "https://provider.example/authorize", redirectUri: "http://127.0.0.1:41777/oauth/callback/linear" };

beforeEach(async () => {
	restores = [];
	({ dom, teardown } = installDom());
	calls = [];
	answer = ({ cmd }) => {
		if (cmd === "mcp.auth_status") return pending;
		throw new Error(`Unexpected command ${cmd}`);
	};
	const command = spyOn(wire, "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
		const call = { cmd, params };
		calls.push(call);
		return answer(call);
	}) as typeof wire.command);
	restores.push(() => command.mockRestore());
	// React reads the DOM when it loads, so it loads once the DOM is here (as search.test.tsx does).
	act = (await import("react")).act;
	const { createRoot } = await import("react-dom/client");
	container = document.createElement("div");
	document.body.append(container);
	root = createRoot(container);
});
afterEach(async () => {
	await act(async () => {
		root?.unmount();
		root = null;
	});
	replaceDesks([]);
	for (const restore of restores.reverse()) restore();
	await teardown();
});

async function mount(desk: "local" | "server") {
	replaceDesks([local, remote]);
	setActiveDesk(desk === "server" ? remote.id : local.id);
	await act(async () => {
		root!.render(<McpOAuthControls server={server} />);
	});
}
const text = () => container.textContent ?? "";
const field = () => container.querySelector("textarea") as HTMLTextAreaElement | null;
function button(label: string) {
	const found = [...container.querySelectorAll("button")].find((node) => node.textContent === label);
	if (!found) throw new Error(`Missing button ${label}: ${text()}`);
	return found as HTMLButtonElement;
}
async function paste(value: string) {
	await act(async () => {
		Object.getOwnPropertyDescriptor(dom.HTMLTextAreaElement.prototype, "value")!.set!.call(field()!, value);
		field()!.dispatchEvent(new window.Event("input", { bubbles: true }));
	});
}
async function click(label: string) {
	await act(async () => {
		button(label).click();
	});
}
const callbacks = () => calls.filter(({ cmd }) => cmd === "mcp.auth_callback");

describe("MCP sign-in on a desk on a server", () => {
	test("asks for the address the browser lands on, in one sentence, while the sign-in is pending", async () => {
		await mount("server");
		expect(text()).toContain("Approve, then paste the address");
		expect(field()).not.toBeNull();
		expect(button("Finish sign-in").disabled).toBe(true);
		await paste("   ");
		expect(button("Finish sign-in").disabled).toBe(true);
	});

	test("finishes with the loginId and the pasted address, shows the returned status, and forgets the address", async () => {
		answer = ({ cmd }) => (cmd === "mcp.auth_status" ? pending : { ...pending, status: "signed_in" });
		await mount("server");
		await paste(`  ${CALLBACK}\n`);
		await click("Finish sign-in");
		expect(callbacks()).toEqual([{ cmd: "mcp.auth_callback", params: { loginId: "login-1", callbackUrl: CALLBACK } }]);
		expect(text()).toContain("Signed in");
		expect(field()).toBeNull();
		expect(text()).not.toContain("secret-code");
	});

	test("a refusal is one sentence of ours with the desk's words behind Details, and never shows the address", async () => {
		answer = ({ cmd }) => {
			if (cmd === "mcp.auth_status") return pending;
			throw new Error("MCP OAuth callback state did not match this sign-in.");
		};
		await mount("server");
		await paste(CALLBACK);
		await click("Finish sign-in");
		expect(text()).toContain("Sign-in not finished");
		expect(text()).not.toContain("state did not match");
		await click("Details");
		expect(container.querySelector("pre")?.textContent).toBe("MCP OAuth callback state did not match this sign-in.");
		expect(container.querySelector(".refusal")?.textContent).not.toContain("secret-code");
		// The sign-in is still pending, so the person can try the right address.
		expect(field()!.value).toBe(CALLBACK);
		expect(button("Finish sign-in").disabled).toBe(false);
	});

	test("offers nothing to paste unless a sign-in is pending", async () => {
		answer = ({ cmd }) => ({ serverId: "linear", status: cmd === "mcp.auth_status" ? "signed_out" : "failed" });
		await mount("server");
		expect(field()).toBeNull();
		expect(text()).not.toContain("Approve, then paste");
	});
});

describe("MCP sign-in on this computer's own desk", () => {
	test("is as it was: the provider's redirect arrives on this machine, so there is nothing to paste", async () => {
		await mount("local");
		expect(text()).toContain("Signing in…");
		expect(text()).toContain("Finish in your browser");
		expect(field()).toBeNull();
		expect(text()).not.toContain("Approve, then paste");
		expect(callbacks()).toEqual([]);
	});
});

/**
 * The sign-in return (task-612): on a desk on a server, the app listens on
 * the desk's loopback port for the browser's return just before the browser
 * opens, and hands what it caught to the desk through the paste's own
 * command. When the port is in use here, or the app stops listening, the
 * paste prompt is the way, as before. A desk on this computer catches its
 * own return, so the app never listens for it.
 */
describe("The sign-in return", () => {
	type Shell = { cmd: string; args: Record<string, unknown> };
	let shell: Shell[];
	let began: "ready" | "taken";
	let returned: (outcome: unknown) => void;
	/** What reached the server desk's own wire, rather than the open desk's. */
	let onTheServer: Call[];

	beforeEach(() => {
		shell = [];
		onTheServer = [];
		replaceDesks([local, remote]);
		const serverWire = spyOn(wireFor(remote.id), "command").mockImplementation((async (cmd: string, params: Record<string, unknown>) => {
			const call = { cmd, params };
			onTheServer.push(call);
			return answer(call);
		}) as typeof wire.command);
		restores.push(() => serverWire.mockRestore());
		began = "ready";
		let current: unknown = { serverId: "linear", status: "signed_out" };
		answer = ({ cmd }) => {
			if (cmd === "mcp.auth_status") return current;
			if (cmd === "mcp.auth_start") current = pending;
			else if (cmd === "mcp.auth_callback") current = { serverId: "linear", status: "signed_in" };
			else throw new Error(`Unexpected command ${cmd}`);
			return current;
		};
		(dom as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
			invoke: async (cmd: string, args: Record<string, unknown>) => {
				shell.push({ cmd, args });
				if (cmd === "signin_return_begin") return began;
				if (cmd === "signin_return_wait") {
					return new Promise((resolve) => {
						returned = resolve;
					});
				}
				if (cmd === "signin_return_cancel" || cmd === "plugin:opener|open_url") return null;
				throw new Error(`Unexpected shell command ${cmd}`);
			},
		};
	});

	const asked = (cmd: string) => shell.filter((call) => call.cmd === cmd);
	const order = () => shell.map(({ cmd }) => cmd).filter((cmd) => cmd !== "signin_return_wait");
	async function signIn(desk: "local" | "server") {
		await mount(desk);
		await click("Sign in");
	}
	async function comeBack(outcome: unknown) {
		await act(async () => {
			returned(outcome);
		});
	}

	test("remote_desk_begins_the_catcher_before_opening_the_browser", async () => {
		await signIn("server");
		expect(order()).toEqual(["signin_return_begin", "plugin:opener|open_url"]);
		expect(asked("signin_return_begin")[0]?.args).toEqual({ deskId: "server-1", loginId: "login-1", authorizationUrl: pending.authorizationUrl, whose: { redirectUri: pending.redirectUri } });
		// Nothing new while it listens: the status line, and the way to the paste prompt.
		expect(text()).toContain("Finish in your browser");
		expect(text()).toContain("Did not come back?");
		expect(field()).toBeNull();

		await comeBack({ outcome: "caught", callbackUrl: CALLBACK });
		expect(onTheServer).toEqual([{ cmd: "mcp.auth_callback", params: { loginId: "login-1", callbackUrl: CALLBACK } }]);
		expect(callbacks()).toEqual([]);
		expect(text()).toContain("Signed in");
		expect(text()).not.toContain("secret-code");
		expect(text()).not.toContain("Did not come back?");
		expect(field()).toBeNull();
	});

	test("the paste prompt stays reachable while it listens, and takes over once it stops", async () => {
		await signIn("server");
		await click("Paste");
		expect(field()).not.toBeNull();
		expect(text()).toContain("Approve, then paste the address");

		await comeBack({ outcome: "timeout" });
		expect(callbacks()).toEqual([]);
		expect(field()).not.toBeNull();
	});

	test("a return that stopped coming shows the paste prompt", async () => {
		await signIn("server");
		await comeBack({ outcome: "closed" });
		expect(field()).not.toBeNull();
		expect(text()).not.toContain("Did not come back?");
		expect(callbacks()).toEqual([]);
	});

	test("a_caught_return_goes_to_the_desk_that_started_it_even_if_another_is_active", async () => {
		await signIn("server");
		// The person opens a teammate on this computer's desk while the browser is out.
		await act(async () => {
			setActiveDesk(local.id);
		});
		await comeBack({ outcome: "caught", callbackUrl: CALLBACK });
		expect(onTheServer).toEqual([{ cmd: "mcp.auth_callback", params: { loginId: "login-1", callbackUrl: CALLBACK } }]);
		// The open desk's wire carried no part of it.
		expect(callbacks()).toEqual([]);
		expect(calls.some(({ params }) => JSON.stringify(params).includes("secret-code"))).toBe(false);
	});

	test("taken_shows_the_notice_and_the_paste_prompt", async () => {
		began = "taken";
		await signIn("server");
		expect(text()).toContain("Port 41777 in use here");
		expect(text()).toContain("Approve, then paste the address");
		expect(field()).not.toBeNull();
		expect(asked("signin_return_wait")).toEqual([]);
		// The browser still opens: the person approves there and pastes here.
		expect(order()).toEqual(["signin_return_begin", "plugin:opener|open_url"]);
	});

	test("leaving the page stops the app listening", async () => {
		await signIn("server");
		await act(async () => {
			root?.unmount();
			root = null;
		});
		expect(asked("signin_return_cancel").map(({ args }) => args)).toEqual([{ loginId: "login-1" }]);
	});

	test("local_desk_never_begins_the_catcher", async () => {
		await signIn("local");
		expect(order()).toEqual(["plugin:opener|open_url"]);
		expect(text()).not.toContain("Did not come back?");
		expect(field()).toBeNull();
	});
});
