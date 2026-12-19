# Mid-turn messages before Beta 9

18 December 2026 · Release plan and adapter audit · Open

A correction sent while a teammate works should change that work. A side question should get an answer while helpers keep running. The same rule applies on desktop and phone, in the main chat and in a work thread.

## Where we stand

Three backends can take a message during a turn today. Hotline queues messages on the other three. The shortest fix is to use each agent's supported input path and keep one delivery policy in Hotline.

| Backend checked | What Hotline does today | Before release |
| --- | --- | --- |
| Claude Agent ACP 0.78.0 | Advertises steering. Hotline calls `_session/steering`. | Keep this path and use it as the reference for helper waits. |
| Codex ACP 1.12.0 | Advertises the same extension. | Retain the late-message check. Verify that an unexpected new turn never repeats work. |
| Hotline Agent (Rig) | Hotline controls the model loop and accepts input directly. | Preserve running tool results and let the next model step hear the correction before starting more tools. |
| Antigravity 1.5.27 | Queues. The extension is absent. | Use another `session/prompt` on the same active session, as [Google documents](https://antigravity.google/docs/ide/extensions/acp/#work-with-the-agent). |
| Grok Build 2.0.15 | Queues. The unified CLI recognizes `_x.ai/interject` with a session ID and text. | Verify the response and turn ownership in a disposable session. Keep unsupported attachments together with their message. Treat legacy CLI variants separately. |
| Muse Code 1.5.1 | Queues. Native `muse acp` rejects all three steering methods tested. | Check native ACP with a controlled active turn. If it cannot steer, evaluate [Muse's session protocol](https://dev.meta.ai/docs/muse-code/changelog) and [the former adapter's translation](https://github.com/BrokkAi/muse-acp#readme) of `turn/steer`. Preserve existing sessions, sign-in, approvals and tool access. |

The installed adapters answered isolated handshakes. Claude and Codex set `_meta.steering.supported`. Antigravity, Grok and Muse returned JSON-RPC −32601 for the extension and `session/inject`. Grok and Muse also rejected `turn/steer` over ACP. Grok's own method reached session lookup and returned −32602 for a nonexistent session. These checks started no model turns. A recognized method alone cannot prove delivery during work.

## Implementation order

1. **Keep one queue.** In `session/turns.rs`, preserve the existing order and ownership of each person’s message and attachments. Keep background notices and helper reports separate. In `driver/acp/session.rs`, select a delivery method during initialization. Use the advertised extension first. Enable a native alternative only for a verified adapter and version. Derive `activeInput` from that choice.
2. **Fix Antigravity first.** In `driver/acp.rs` and `driver/acp/translate.rs`, admit a follow-up after the first prompt goes out and before the turn closes. Track each request under the same turn. Test both response orders. A follow-up acknowledgment must never close the main stream, settle permission cards or mark running helpers finished. Do not apply the extension's 30-second acknowledgment timeout to a prompt that can stay open until work ends.
3. **Prove the Grok and Muse paths separately.** For Grok, test what happens if the session goes idle before the interjection arrives. For Muse, distinguish native ACP from the separate session protocol. Never send a second copy through another route to discover whether the first worked. Keep the message visibly queued if no supported route exists.
4. **Separate refusal from uncertainty.** A definite refusal returns the message and all later messages to the queue in order. A lost acknowledgment can mean the agent already acted. Reconcile against the session before retrying and surface uncertainty if that cannot be established. Stop closes admission and cancels pending work according to existing Stop behavior. A normal correction never performs a Stop.

## Release checks

Run the same cases for all six backends with disposable data. Record the adapter version, session, turn, message ID, number of deliveries and visible replies. Test the main chat and a work thread from both clients.

- [ ] During a controlled tool wait, change the requested filename twice. After the wait only the final filename is used. Each correction occurs once, in order.
- [ ] While a helper waits, ask a side question. Its answer appears before the helper finishes. The helper then returns one useful result.
- [ ] Send text with a small file. Both arrive together. If unsupported, both remain queued.
- [ ] Race a message with turn completion and with compaction. It lands exactly once in the current or next turn. No orphan turns.
- [ ] Exercise rejection, a missing method, a delayed acknowledgment and a disconnect after acceptance. No silent loss or duplicate side effects.
- [ ] Check Stop, restart, and a pending permission prompt. A correction grants no permission. A cancelled message cannot revive stopped work.

Extend `driver/acp/tests/steering.rs`, `driver/rig/turn/tests.rs`, and the main and side thread tests under `session`. The release record should identify every verified path and any backend still queueing. A queue-only result remains a parity gap.
