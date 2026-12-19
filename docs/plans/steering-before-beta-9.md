# Mid-turn messages before Beta 9

18 December 2026 · Implemented locally for five backends · Live verification pending

A correction sent while a teammate works should change that work. A side
question should get an answer while helpers keep running. This applies to
the main conversation and work threads from either client.

| Backend checked | Input during a turn |
| --- | --- |
| Claude Agent ACP 0.78.0 and Codex ACP 1.12.0 | Keep the advertised steering extension. |
| Hotline Agent (Rig) | Keep the in-process path, including running tools and background helpers. |
| Antigravity 1.5.27 | Send overlapping prompts as [Google documents](https://antigravity.google/docs/ide/extensions/acp/#work-with-the-agent). |
| Grok Build 2.0.15 | Use native text interjections. A line with a file waits intact. Close the session on Stop after an interjection. |
| Muse Code 1.5.1 | Deferred by George. Its existing queue stays in place. |

The installed adapters answered isolated handshakes. Claude and Codex set `_meta.steering.supported`. Antigravity, Grok and Muse returned JSON-RPC −32601 for the extension and `session/inject`. Grok and Muse also rejected `turn/steer` over ACP. Grok's own method reached session lookup and returned −32602 for a nonexistent session. The handshakes started no model turns.

### Local delivery checks

**Antigravity.** The installed CLI used an isolated local model gateway.
With the initial inference held open, each correction immediately completed
the previous prompt RPC. The last RPC stayed open. The next model request
contained the original line and both corrections, in order, including a
file link in the attachment check. Cancelling the last pending prompt
produced no additional inference. Hotline keeps the transcript and input
open until every outstanding prompt has answered or the person stops it.

**Grok Build.** A local Responses API stub held the first response open. The CLI emitted `_x.ai/session/interjection` and returned `queued` for the correction. Its next model request carried both messages before the original ACP prompt ended. The test client sent a single ACP prompt. Treat the acknowledgment as ownership by Grok. Replaying that line from Hotline risks a duplicate.

**Muse Code.** With the built-in echo provider, a second native ACP prompt sent during the first reply produced a second turn. Each returned its own `end_turn`. Under the separate `muse serve` protocol, `turn/steer` returned `accepted` with a different turn ID. The original echo transcript lacked the correction. The echo may have already finished generating when the second message arrived. Both launchers declined a local model on this installation. Before choosing a transport, confirm delivery during sustained work in a disposable session.

**Claude, Codex and Rig.** The shared ACP fixture passed injection, refusal, late delivery and Stop checks. The Rig tests passed input during retry, preservation of an active tool result and a side question while a job runs. The Claude and Codex checks used their real initialization responses and simulated turns for the delivery tests.

These local checks used synthetic input. No paid agent sessions or real user work were involved.

### Follow-up findings

The Grok CLI started another inference after ordinary cancellation when it
had already queued the correction. Closing the session alone discarded the
correction both before and after acknowledgment. On resume the original
context was present and the cancelled message was absent. The test used
the isolated unified CLI with a loopback model stub. Grok also accepts
interjections when idle. Hotline closes admission on the primary response
and never sends an idle note. The provider can still finish between a send
and its arrival. Check this boundary on a live session.

The [session rules](../sessions.md#steering-an-acp-turn) describe dispatch
and error handling. The ACP fixtures exercise both prompt response orders,
multiple corrections, rejection, unsupported versions, unknown receipts,
attachments, Stop and resume. Main and work thread tests exercise visible
answers, ordered input during a helper wait and a refused message racing Stop.

## Release checks

Run the same cases for the five in-scope backends with disposable data. Record the adapter version, session, turn, message ID, number of deliveries and visible replies. Test the main chat and a work thread from both clients.

- [ ] During a controlled tool wait, change the requested filename twice. After the wait only the final filename is used. Each correction occurs once, in order.
- [ ] While a helper waits, ask a side question. Its answer appears before the helper finishes. The helper then returns one useful result.
- [ ] Send text with a small file. Both arrive together. If unsupported, both remain queued.
- [ ] Race a message with turn completion and with compaction. It lands exactly once in the current or next turn. No orphan turns.
- [ ] Exercise rejection, a missing method, a delayed acknowledgment and a disconnect after acceptance. No silent loss or duplicate side effects.
- [ ] Check Stop, restart, and a pending permission prompt. A correction grants no permission. A cancelled message cannot revive stopped work.

Extend `driver/acp/tests/steering.rs`, `driver/rig/turn/tests.rs`, and the main and side thread tests under `session`. The release record should identify every verified path and any backend still queueing. A queue-only result remains a parity gap.
