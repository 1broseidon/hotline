# The wire

One WebSocket per client, carrying commands and subscriptions. Frames are
JSON text. Types are defined in `crates/hotline-contract/src/`; the
door that reads them is `crates/hotline-core/src/wire/`.

The door binds `127.0.0.1` on an ephemeral port. `Door::run` serves until
the listener itself is gone. A client that hung up before the handshake,
an interrupted call, or a brief shortage of file descriptors is waited
out — fifty milliseconds on the shortage, so that case is not a spin —
because returning here kills the wire for the life of the process.

One writer task per socket queues whole frames in the order they were
produced, so answers, snapshots and events never interleave. The reader
dispatches work without awaiting a command. Global mutations and
subscription controls share an ordered worker: a client that creates a
teammate and then subscribes sees the create. `client.hello` is applied on
the reader before dispatching the next frame, so capability negotiation and
the lean silence timer take effect immediately.

A command that names one teammate — by `personaId`, by a `thread` (a DM is
its teammate's), by a `sideId`, or as the `id` of a `persona.*` command —
keeps that teammate's own lane. It waits for that teammate's earlier
commands, not other teammates or global work. Replies are correlated by id
and may arrive out of order across lanes. `browser.snapshot` names a
teammate but is an independent read (below), so a seat driving a desk
browser has its picture while a `browser.go` on the lane waits on a load.

The person's answer to a card an agent has stopped to wait on goes ahead of
every line, its teammate's included, because what is ahead may be waiting on
that agent: `session.answer_permission`, `side.answer_permission`,
`desks.answer`, `secrets.use.answer`, `secrets.passkey.answer`,
`secrets.capture.answer`, `computer.cookies.answer`, and `thread.answer` with
anything but a `human` answer. It may so run before a command the same socket
sent earlier; a change to a teammate's reach still revokes what its agent was
asking for. The first answer to a card is the one taken. A
`request_human` card's answer is a message to the teammate and keeps its place.

Independent reads, including provider/model discovery, search, file reads,
status and catalog queries, run concurrently with global mutations. Link
previews and desk link/unlink requests also run independently. A read sees
committed state when it runs; a client needing a preceding mutation must
await its reply before sending that read. `ping` runs independently too: it
asks whether the desk is there, so a slow command ahead of it does not make
the desk look gone. It is a barrier for nothing.

The reader continues observing cancellation and the lean silence deadline
while commands wait. Accepted desktop mutations finish after disconnect. A
paired device's command that changes something is the desk's to finish once
taken: it runs on a task of its own, so a wire that closes mid-change (a
phone put away) does not leave it half-made. A read, and what only means
anything to the wire still open (a voice call, an upload, a sign-in or
pairing shown there, driving a browser by hand), is cancelled on disconnect,
and `mobile.prompt` keeps its own receipts. A taken change still ends with
its device's pairing, when the device is revoked or Remote is turned off,
except `remote.configure`, which ends every pairing's token itself; one still
going ten minutes after its wire closed is dropped there; and a device may
have sixteen going at once, a seventeenth refused before it starts with
"Your desktop is still making this phone's earlier changes. Try again in a
moment." Already dispatched effects are never rolled back.

A change carries no id of its own, so the same command with the same
params from the same device, while the first is still going, is taken as
its retry: it waits up to 12 s for that one's answer and gives it, and past
that is refused with "Your desktop is still making this change.", running
nothing. Once the first has finished, the same command again is always a
new change, whether or not its answer was heard: a second Stop stops the
turn a later message started. Nothing is kept for a change once it ends; a
device that missed the answer reads what it left. Subscriptions are aborted
when the seat ends, including when its ordered worker is still awaiting a
command.

A frame with no `id` is dropped. `id` is a JSON number (`i64`).

## Three frames a client may send

A command:

```json
{"id": 1, "cmd": "persona.create", "params": {"draft": {"name": "Ada"}}}
```

answered exactly once with success, or with an error:

```json
{"id": 1, "ok": true, "result": { … }}
{"id": 1, "ok": false, "error": "There is no teammate nobody."}
```

A refusal a client should act on by its reason, rather than show, also
carries a `code`: `forbidden` when the seat may not run the command or open
the subscription, `unknown_teammate` when a schedules subscription names a
teammate the room does not hold, `unreadable` when the room stream could
not be read, and `rule` when `settings.update` or `spaces.rename` is refused
by one of the Space's setting rules (a server's desktop-only key, a seat that
does not own the Space, changes too fast, a full Space, or one this desk
cannot change), whose sentence is the message to show as it stands. The
sentence stays for a person; the code is for the client, and the contract
spells the codes as `RefusalCode`.

A command whose result is JSON `null` — delete, stop, prompt, cancel,
revoke, `session.answer_permission`, `human.answer`, `schedule.cancel`,
`schedule.set_quiet`, `computer.stop`, `computer.remove`, `thread.prompt`,
`thread.cancel`, `thread.park`, `thread.close`, `thread.answer`, and a
successful unsubscribe — is answered
`{"id": n, "ok": true}` with no `result` field. `teammate.tools` is not
on that list: when there is no ledger it is answered
`{"id": n, "ok": true, "result": null}`, because that null is a value,
not a void. Absent `params` and `"params": {}` are the same thing.

A subscription:

```json
{"id": 7, "sub": "room"}
```

answered `{"id": 7, "ok": true}`, then one snapshot, then events as they
land:

```json
{"sub": 7, "snapshot": [ … ]}
{"sub": 7, "event": { … }}
```

The stream's fold and broadcast receiver are captured under the same writer
lock, so nothing lands in a gap or replays an older revision after the
snapshot. A stream subscriber that falls behind is sent a second snapshot
with a fresh receiver from that same boundary.

An unsubscribe, naming the subscription's id:

```json
{"id": 8, "unsub": 7}
```

answered `{"id": 8, "ok": true}`. An id that is not open is an error.

Anything else with an id is refused: `"A frame is a command, a subscription or an unsubscribe."`

## Commands

`cmd` is the enum tag, `params` the content. Field names on the wire are
camelCase. The table is the `Command` enum in `hotline-contract`'s `command.rs` and what
`wire/commands.rs` returns, or `wire/socket.rs` for a command the socket
answers itself (a phone's, a sign-in's, an upload's).

| cmd | params | result |
| --- | --- | --- |
| `persona.create` | `{draft}` | the created `Persona`. A draft's `faceSeed` (1 to 64 letters, digits, `-` and `_`; anything else is refused and nothing is made) is kept on the teammate, which `avatar.generate` then draws from in place of its id, so it gets the face `avatar.preview` showed for that seed; where the seed's own bubble differs from the id's, it is written as the teammate's `bubble`, so the face and its bubbles are one colour. `persona.update` never changes `faceSeed` |
| `mobile.persona_create` | `{requestId, name, goal?, backendId?, modelId?, effortId?}` | the created `Persona`, with workspace reach, this desk's default workspace, no computer and no background work — the fields the phone cannot name; a repeated `requestId` answers the same teammate unchanged |
| `mobile.persona_update` | `{id, name?, goal?}` | the teammate with its new name, goal or both — nothing else a patch could carry; an empty goal clears it, a blank name or an edit naming neither is refused. A goal restarts a live session as `persona.update` does, after the answer |
| `mobile.persona_access` | `{id, reach?, modeId?, backgroundWork?}` | the teammate after the change: a Hotline Agent teammate's reach, a harness teammate's mode, and whether it may keep background work; at least one is named, a reach for a harness or a mode for Hotline Agent is refused. Reach and background work restart a live session as `persona.update` does, after the answer; a mode switches live and is kept for the next start. The mode is set first, so a restart the same change asks for comes back in it; the call is not atomic, and a reach or background-work half that is then refused leaves the mode changed. Owner phone or local desk; advertised by the owner's `personaAccess` |
| `mobile.prompt` | `{operationId, personaId, text, attachmentIds?, replyTo?, thread?, aboutItem?}` | `{state: "accepted"\|"unknown"}`; the phone's `session.prompt`, which brings the teammate up first. `operationId` is the phone's own id for the message, so a retry is answered from its receipt and never runs twice. A retry while another call is still sending the operation waits up to 12 s for that call's answer and gives it, and past that is refused with "Your desktop is still sending this message.", which the phone keeps checking on. Once the receipt is written the send is the desk's to finish, so a phone wire that closes mid-send leaves it running to its answer; only the pairing ending (or Remote turned off) stops it. `unknown` means the desk lost track of whether it ran: it restarted mid-send, or could not record the result. A teammate that cannot be started for it is refused with the reason, which is also written on its tape as `session.start` writes it. `attachmentIds` name files this phone uploaded with `mobile.attachment`; `thread` says it in one of the teammate's work threads instead; `aboutItem` as on `session.prompt`, in the conversation only. A paired phone only |
| `mobile.attachment` | `{upload: {id, name, mimeType?, size, offset, data}}` | `{offset, complete}`; one base64 chunk of at most 32 KiB, in order from offset zero, of a file of at most 10 MB, kept for this phone alone (256 MB in all) until a `mobile.prompt` names its `id`. A paired phone only |
| `mobile.push_register` | `{token, platform}` | none; where to notify this phone: an Expo push token, for `ios` or `android` ([Pushes](#pushes)). A paired phone only |
| `persona.update` | `{id, patch}` | `PersonaSaved`: the teammate after the patch, once it is saved and, when it took something from the teammate's computer, its container stopped, with `told` `{senders, grew}` when the change grew what it reaches while senders' Always is in force for it; a restart the patch asks for goes on after the answer (see the patch rules below). A patch naming `allowedSenders` is refused, and so is one naming `modeId` ("Use the mode picker": a mode is `session.set_mode`'s alone) |
| `persona.delete` | `{id}` | none — the agent is stopped, its exchanges stopped, its tape kept, and a computer it had on removed before the answer; an archived teammate is deleted the same way, without being restored first |
| `persona.archive` | `{id}` | none — the teammate is kept whole and taken off the team: its agent stopped, its exchanges stopped, its own computer stopped with its disk kept, and `archivedAt` stamped on its record; archiving an archived teammate changes nothing. The roster view sends `removed` for it |
| `persona.restore` | `{id}` | none — `archivedAt` is removed and the teammate is on the team as it was, pins and place included; its jobs resume from now with no missed runs made up. Desk and owner seats only |
| `collaboration.revoke` | `{from, to}` | none — the person's Always for `from` to hand `to` work is taken away on every footing, and `to` is restarted so work it let in stops; a direction with no live Always takes nothing away and restarts nobody. Desk and owner seats only |
| `persona.pin` | `{id, slot?}` | the desk's pinned ids, in order — pins the teammate at `slot` (0-based, shifting the rest along, past the end appends) or unpins it when `slot` is absent; a pinned teammate given a slot moves; a fourth pin is refused; owner or local desk only |
| `persona.arrange` | `{ids}` | the desk's order of its team, as it now stands — the teammates in the order `ids` names, first to last (`teamOrder` below); an id that is no teammate on the desk, or a repeat, is dropped; an empty list leaves the desk unarranged; owner or local desk only |
| `persona.lead` | `{id?}` | the desk's lead id, or `null` — makes the teammate lead, moving the role from whoever had it, or clears the lead when `id` is absent; clearing a desk of one teammate is refused (`teamLead` below); owner or local desk only |
| `settings.update` | `{patch}` | every setting, defaults included |
| `images.status` | `{}` | `ImagesStatus` `{available, unavailable?, provider?, model?, spending?, spendingUnavailable?}`; owner or local desk only |
| `websearch.status` | `{}` | `WebSearchStatus` `{providers: [{provider, name, enabled, hasKey, takesUrl?, url?}]}` — each web search provider (`parallel`, `exa`, `keenable`, `firecrawl`, `searxng`), whether the desk has it on and whether a key is saved, never the key. SearXNG, the person's own instance, has `takesUrl` and, once set, its `url`; it is on only when switched on with a URL; owner or local desk only |
| `websearch.set_enabled` | `{provider, enabled}` | `WebSearchStatus`; one provider on or off for the whole desk. SearXNG is refused on until its URL is set; owner or local desk only |
| `websearch.set_key` | `{provider, key?}` | `WebSearchStatus`; saves the provider's key in the vault, or forgets it when `key` is absent or blank. A keyed provider is tried before the keyless ones. SearXNG's key is sent to its instance as `Authorization: Bearer` and `X-API-Key`; owner or local desk only |
| `websearch.set_url` | `{provider, url?}` | `WebSearchStatus`; sets SearXNG's instance URL (http or https, a host, an optional path; no user, password, query or fragment), kept in the `webSearch` setting, or clears it when `url` is absent or blank, which switches SearXNG off. Any other provider is refused; owner or local desk only |
| `capabilities.options` | `{}` | `CapabilityOptions` `{images, stt, tts, dispatcher, spending}`; owner or local desk only. Each job is `{selected?, automatic?, unavailable?, options}`: `selected` is the owner's pick (absent means automatic), `automatic` is what automatic resolves to now, `unavailable` is a sentence when no connected provider can do the job, and `options` is `[{providerId, providerName, models: [{id, label?, voices?}]}]` from connected providers only. `spending` is `{dayUsd, monthUsd, spentDayUsd, spentMonthUsd, unavailable?}` |
| `credential.create` | `{providerId, label, secret}` | the `Credential` (no secret) |
| `credential.login` | `{providerId}` | `LoginPrompt` `{loginId, userCode, verificationUri}` |
| `credential.login_status` | `{loginId}` | `LoginStatus` `{state, credential?, error?}` |
| `credential.login_cancel` | `{loginId}` | none; stops a pending sign-in, as `credential.login` below describes |
| `credential.connect_local` | `{baseUrl}` | the `Credential`, a `local` one for an Ollama server |
| `credential.custom_save` | `{id?, draft}` | the `Credential`, a custom connection made or edited |
| `credential.custom_models` | `{id?, baseUrl, secret?}` | model ids, sorted, nothing saved |
| `credential.refresh_models` | `{providerId}` | `CatalogModel[]` that provider's catalogue after a re-fetch |
| `credential.revoke` | `{id}` | none |
| `credential.delete` | `{id}` | none |
| `backends.list` | `{}` | `BackendChoice[]`: Hotline Agent first, then the ACP catalogue |
| `credential.list` | `{}` | `Credential[]`, never a secret |
| `welcome` | `{}` | `Welcome`: where a fresh room stands on its way to a first turn |
| `desk.looking` | `{looking}` | none; whether the person is at the window, which keeps the phone quiet ([Pushes](#pushes)) |
| `mcp.auth_start` | `{serverId}` | secret free OAuth status plus authorization URL and native callback |
| `mcp.auth_callback` | `{loginId, callbackUrl}` | secret free OAuth status |
| `mcp.auth_status` | `{serverId}` | secret free OAuth status |
| `mcp.auth_reconnect` | `{serverId}` | secret free OAuth status plus authorization URL and native callback |
| `mcp.auth_sign_out` | `{serverId}` | none; invalidates live sessions and clears the protected registration, and a pasted token with it |
| `mcp.secret_set` | `{serverId, url, secret}` | none; saves a bearer or header server's token in the protected vault, bound to the URL |
| `providers.list` | `{}` | `Provider[]` Hotline Agent can hold a key for, whether or not the desk holds one |
| `models.list` | `{}` | `ConfigChoice[]` the desk's keys can reach |
| `models.catalog` | `{providerId}` | `CatalogModel[]` that provider's catalogue, newest first |
| `models.efforts` | `{modelId}` | `EffortChoices` — `choices` that model's effort levels, empty when it has none, and `defaultId` the one a teammate with none stored runs at |
| `models.manual_set` | `{providerId, modelIds}` | `CatalogModel[]`, that provider's catalogue with its manual ids replaced |
| `session.start` | `{personaId}` | `SessionInfo`. A start that is refused leaves the teammate stopped with the reason in `SessionInfo.error`, and, when that refusal is what it rests with, writes it on its tape as an error `notice`, "<Name> did not start: <reason>" (not again while that is still the tape's last line), so a phone, which shows no band, reads why too. `mobile.prompt`, a call's handoff, and a message whose new chapter starts the teammate again say it the same way |
| `session.stop` | `{personaId}` | none |
| `session.retry` | `{personaId}` | none; runs the last turn again when it failed and nothing was said after it, without writing the person's message again; otherwise refused |
| `session.prompt` | `{personaId, text, replyTo?, attachments?, aboutItem?}` | none |
| `session.cancel` | `{personaId, interrupt?}` | none; stops the turn in flight and drops what waited behind it, failing at once a colleague's question among that. Without `interrupt`, as the phone and an older window send it, it is the person's Stop: a question the turn was answering fails to its asker with "The person stopped the answer to this question. Do not ask it again unless they ask.", and a first-contact card up expires. `interrupt` is the window's Interrupt and Esc: that answer fails with "The person interrupted the answer to this question. Ask it again if you still need it.", and a first-contact card stays up. An older desk ignores the flag and stops |
| `session.set_model` | `{personaId, modelId}` | `SessionInfo` |
| `session.set_mode` | `{personaId, modeId}` | `SessionInfo` |
| `plan.refresh` | `{personaId}` | none, at once; the model picker opened on that teammate. Its login's plan (one reading per harness login, kept across restarts) is read again, out of band, when the reading is over two minutes old, whether or not the teammate is running: Claude Code by its CLI's `get_usage` control request, Codex by `codex app-server`'s `account/rateLimits/read` (its session logs when that cannot be reached), Grok Build by its CLI's `_x.ai/billing` (1.x) or `_x.ai/account/usage` (2.0); none sends a prompt (see security.md, "A harness login's plan, read out of band"). The reading arrives on `SessionInfo.planUsage` of every teammate on that login. An agent whose plan the desk does not read does nothing; an unknown teammate is refused |
| `session.set_config` | `{personaId, configId, value}` | `SessionInfo`. A companion phone may set only a config the live session reports as an effort; any other is refused with "Change that on your desktop." |
| `session.answer_permission` | `{personaId, requestId, optionId}` | none; `collab:` request ids are room-owned collaboration cards |
| `agent.auth.start` | `{personaId, methodId}` | `{id}`; starts signing a harness teammate's agent in, by one of the methods its session offers. The attempt is this socket's: another socket naming its id is refused, and it ends when this socket closes |
| `agent.auth.poll` | `{personaId, id}` | `{state: "running"\|"succeeded"\|"failed", output, error?}`, what the sign-in has printed so far |
| `agent.auth.input` | `{personaId, id, input}` | none; a line typed into the sign-in |
| `agent.auth.cancel` | `{personaId, id}` | none |
| `backend.auth.start` | `{backendId, cols?, rows?, withoutCode?}` | `{id}`; `cols` and `rows` are the size of the sheet's terminal, which a terminal login's PTY takes (kept within 40–120 by 10–50; 80 by 24 when unsaid); signs an agent in from its row in the switcher or on Settings › Agents, with no teammate on it (`driver/acp/signin.rs`). The desk's own seat, a paired desktop's and the owner's phone's: a companion, and a grant that does not say what it is, are refused with "Sign in at the desk.", and so is everyone away from it by a desk on Windows. Only an agent already found wanting sign-in (the rows with the key); anything else is refused before it runs. The method is chosen by kind, the agent's order within each: its own sign-in (an ACP Agent method, in the browser) first, its terminal login next, a method that only takes an API key last and only when the key it names (`<PROVIDER>_API_KEY` from `_meta["api-key"].provider`) is set. Only the id crosses the wire; the agent starts from its registry launch, with the desk's environment plus that launch's variables and no teammate's, in its empty look folder. For a person away from the desk, a login by a code comes before all of those where the agent has one (Codex), unless `withoutCode`, and a terminal login before the agent's own sign-in, which may need the desk's screen (Antigravity). One attempt per agent; this socket's, ended when it closes, but a phone's is the phone's, on any of its sockets, ended with its pairing: opening the page puts the app away and closes the socket it began on. The same client starting again ends its own earlier one. One asked for at the desk takes over from one asked for elsewhere |
| `backend.auth.poll` | `{backendId, id}` | `{state, output, error?, method?, open?, code?, confirming?}`, `open` said once and only to a person away from the desk: the https address the login asked a browser to open, for their own; `code` with it when the login goes by one, to type on that page, and then nothing comes back; `method` being `"agent"` (the agent's own login, in the browser), `"api-key"` (an API key that is set, which bills the key; the row says "Signed in with API key") or `"terminal"` once chosen; `confirming` true once a terminal login is over and the desk is only checking that the agent now opens, which can take a while and wants nothing of the person. Succeeded, the agent no longer reads as wanting sign-in in `backends.list` |
| `backend.auth.input` | `{backendId, id, input}` | none; terminal input |
| `backend.auth.return` | `{backendId, id, callbackUrl}` | none; the address that browser came back to. The desk takes it once, only when it is the return the login's own address asked for (host, port, path and `state`), and gives the login `code`, `state`, `iss` and `error` from it over its own loopback. How the sign-in then went is the next poll's |
| `backend.auth.cancel` | `{backendId, id}` | none; ends the attempt and the agent's process group |
| `process.output` | `{personaId, id}` | `ProcessOutput` `{command, tail}`: a command the teammate left running, whole, and the latest of its output; `id` is a running process's job id or a running `shell` run's id ([sessions.md](sessions.md#running-processes)) |
| `process.stop` | `{personaId, id}` | none; stops that command, without waking the teammate on its end |
| `human.answer` | `{personaId, actionId, status: "done"|"declined", note?}` | none |
| `file.read` | `{personaId, eventId, index?, offset?, size?}` | `FileChunk` `{name, mimeType, size, offset, data, next?}` — at most 512 KiB of the file that message carries (or the capture a `computer_frame` with `whole` names, by the frame's id), as base64, from `offset` (0 when absent); `next` is where the next part starts, absent at the end. `index` is which of the message's attachments, the first when absent. `size` asks for a picture at most that many px on its longer side (48 to 1600), as a JPEG the desk makes once and keeps, rather than the file itself; a file that is not a picture is refused |
| `avatar.read` | `{personaId, hash, offset?, size?}` | `FileChunk`, as `file.read` answers — a teammate's kept picture, a square PNG; with `size`, a copy at most that many px wide, still a PNG. `hash` is the 64 lowercase hex digits from the teammate's `avatar.hash` or `avatar.poses.shut`; anything else, or a picture the desk does not keep, is refused in a sentence. The desk, owner and phone seats may all read one |
| `avatar.generate` | `{personaId}` | none, once the teammate has a face: setup's Picture. The desk draws one at once, with no image provider and no network, in a creature style picked from the teammate's id (`pixelbot`, `moods` or `sprouts`) wearing its bubble colour on a dark ground of the same hue (Pixelbot glows in the bubble's hue on a screen of that hue), kept as its own (`by: "self"`) with a recipe made by the desk; the roster carries it. No job is made and no model turn is spent: the teammate draws a face of its own only when the person asks it to. Refused when the person chose the current picture |
| `avatar.preview` | `{seed}` | `{svg}`: the face setup would draw for a teammate made with this `faceSeed`, as the desk's own SVG (DiceBear art, no script, no image), in the style and bubble colour that seed gives. Nothing is written or kept. The seed is checked as a draft's is, and a bad one is refused. The desk and owner seats may ask, as they may `persona.create`; the phone may not |
| `link.preview` | `{url}` | `LinkPreview` `{url, title, site, description?, image?}`, the card for a link written in a message, read by the desk: `site` is the page's address, with the site's own name after a `·` when it adds one; `image` is the page's picture as a `data:` URL the desk fetched once, shrank and keeps, so the window never asks the site. JSON `null` when the page has none, is not one the desk will read, or `linkPreviews` is off. Answered off the read loop, so it holds up nothing behind it |
| `link.icon` | `{site}` | a site's icon (`https://<site>/favicon.ico`) as a `data:` URL the desk fetched once and keeps; JSON `null` when it has none, `site` is not a bare host, or `linkPreviews` is off. Answered off the read loop |
| `search.thread` | `{personaId, query, limit?}` | `{hits, truncated}`; a teammate the room does not keep, on the team or archived, is refused |
| `search.all` | `{query, limit?}` | `{hits, truncated}`, without the hits of a teammate the room no longer keeps |
| `chapter.list` | `{personaId}` | chapter summaries, newest first; a teammate the room does not keep is refused |
| `backup.create` | `{path}` | `BackupMade`; the desk seat only ([backup.md](backup.md)) |
| `backup.inspect` | `{path}` | `BackupSummary`; the desk seat only |
| `backup.status` | `{}` | `BackupStatus`; the desk seat only |
| `chapter.start_fresh` | `{personaId}` | the chapter that closed, with its note |
| `chapter.resume` | `{personaId}` | the chapter that reopened, with the earlier note |
| `teammate.tools` | `{personaId}` | a `TeammateToolLedger`, or JSON `null` |
| `skills.list` | `{personaId?}` | `SkillEntry[]` `{source, name, description, path, invalid?, offered?, version?}`: the built-in skills, the gateway folder's entries, valid or not, the person's own (`home`) ones with whether each is `offered`, and, given a teammate, the skills in its workspace ([sessions.md](sessions.md)) |
| `skills.add` | `{path}` | the `SkillEntry`; copies the skill folder at `path` into the gateway under its own name. Refused when it is not a skill or the gateway has one of that name |
| `skills.remove` | `{name}` | none; removes a gateway skill. A teammate granted it loses it at its next start |
| `skills.offer` | `{name, offered}` | the `SkillEntry`; offers one of the person's own skills to teammates, or withdraws it. Nothing is copied: the skill is read from the person's folder at every start |
| `schedule.create` | `{personaId, kind, when?, every?, at?, days?, prompt, quiet?, reminder?}` | the created `ScheduledJob` |
| `schedule.list` | `{}` | `ScheduledJob[]` still to fire, soonest first |
| `schedule.cancel` | `{id}` | none; a living job ends with a final post, an ended one leaves the list |
| `schedule.set_quiet` | `{id, quiet}` | none |
| `peers.list` | `{personaId}` | `PeerThreadSummary[]`, newest first |
| `peers.mark_read` | `{key, eventIds}` | how many messages moved to read |
| `teammates.exchange_resume` | `{a, b}` | none; answers a pair's `exchange_paused` card with Keep going (below) |
| `teammates.exchange_stop` | `{a, b}` | none; answers it with Stop (below) |
| `teammate.quiet_resume` | `{personaId}` | none; answers a teammate's `quiet_paused` card with Keep going (below) |
| `teammate.quiet_stop` | `{personaId}` | none; answers it with Stop (below) |
| `side.start` | `{personaId, text}` | the new `SideThreadSummary`, returned at once with the task already written to the thread: its agent starts on its own task and the first turn begins when it is up, so the summary is `working` until then; one opened without a task runs no turn and is not `working` while its agent starts. A line said meanwhile waits behind it, and an agent that cannot start says so in the thread, which is then archived as failed; past three running agents the idlest thread is parked, and it is refused only while all are mid-turn |
| `side.prompt` | `{sideId, text, attachments?}` | none; returns at once, the answer is on the `{"side": id}` subscription; a parked thread is brought back first, an archived one is refused until it is continued. In a thread a teammate handed over, while its handoff waits on a `request_human` card there, the words are that card's answer (and attachments are refused); a card asking a yes or a no is answered only by its buttons, and the words are a line |
| `side.cancel` | `{sideId}` | none; the person's Stop, as `thread.cancel` without `interrupt` |
| `side.archive` | `{sideId}` | none; ends a live or parked thread, and archiving an archived thread is also none. Ending one a taken item opened is the person's End thread: the handoff into it is released and stopped with no result, and its item closes as dropped, its sender never woken |
| `side.continue` | `{sideId}` | the `SideThreadSummary`, live again; brings back a parked or archived thread, resuming its saved session when the harness can |
| `side.list` | `{personaId}` | `SideThreadSummary[]`: live first, then parked, then archived, each newest first; each carries a one-line `preview` of the newest thing said; a teammate the room does not keep is refused |
| `side.answer_permission` | `{sideId, requestId, optionId}` | none |
| `client.hello` | `{capabilities}` | `{capabilities}`: what this core can do for the seat. Names this socket as reading `threads2`, see [Threads](#threads), `rosterOptions` ([roster catalog updates](#the-roster-view)), and a remote one as `lean` ([the phone seat](#the-phone-seat)); the desk, owner and phone seats; an unknown name is ignored |
| `thread.list` | `{personaId?}` | `ThreadSummary[]` for that teammate, or for the whole room without `personaId`; live first, then parked, then closed, each newest first. A phone is not shown calls, and no seat a thread whose subscription would be refused, such as a work thread handed to a teammate since deleted |
| `thread.open` | `{personaId, text}` | the new work thread's `ThreadSummary`, returned at once and starting as `side.start` describes |
| `thread.prompt` | `{thread, text, replyTo?, attachments?}` | none; returns at once, the answer is on the thread's subscription. The main conversation and a work thread only (`session.prompt`, `side.prompt`) |
| `thread.cancel` | `{thread, interrupt?}` | none; stops the turn in flight, the thread stays as it was. On a pair it stops the automatic exchange; on a subagent's run it is the person's Stop, which ends the run cancelled and reports that to its teammate (refused for a harness's subagent, which has no way to stop one run); on a job, the firing or line running, and the job keeps its schedule (refused when none runs). Without `interrupt`, as the phone and an older window send it, it is the person's Stop: on a work thread it drops what waited behind the turn and ends for good the work taken from a colleague's item it reaches (the cut turn's, a dropped line's, or one an Interrupt left the thread carrying), whose item closes as dropped and whose sender is never woken; the thread closes as `stopped` when the handoff's own turn was cut. `interrupt` is the window's Interrupt and Esc: on a work or call thread it only cuts the turn, what waited behind it is heard next, and the work the turn was doing goes on in the turn the person's next line there starts; on the main conversation it is `session.cancel`'s; elsewhere it changes nothing ([Stop and Interrupt](sessions.md#stop-and-interrupt)) |
| `thread.park` | `{thread}` | none; lets go of a work thread's agent and keeps it open: saying something in it brings one back. Parking a parked thread is none; one mid-turn is refused, since parking would cut the turn |
| `thread.close` | `{thread}` | none; ends a work thread, transcript kept (`side.archive`: on one a taken item opened, the person's End thread, which ends the handoff too), or cancels a job (`schedule.cancel`) |
| `thread.continue` | `{thread}` | the thread's `ThreadSummary`, live again. A parked or closed work thread, or, on a pair, a paused exchange |
| `thread.answer` | `{thread, answer}` | none; `answer` is `{kind: "permission", requestId, optionId}` or `{kind: "human", actionId, status: "done"\|"declined", note?}`, routed by the thread's kind |
| `thread.page` | `{thread, before, limit?, through?}` | `{events, more}`: older lines of any thread than its subscription opened with (`tape.page` on a DM); refused, as its subscription is, for a DM, side thread, run, job or call whose teammate the room no longer keeps |
| `aside.list` | `{personaId}` | `Aside[]`, newest first, heard or not: what an inbound source, or before the inbox a colleague, left the teammate without telling the person ([Asides](#asides)). The desk, owner and phone seats; a teammate the room does not keep is refused |
| `aside.seen` | `{personaId}` | none; the person has read the teammate's asides (its Threads list shown with its notes): each not yet `seen` is marked so, and the row's `asidesNew` goes. Whether a turn has heard them does not change. The desk, owner and phone seats |
| `inbox.list` | `{personaId}` | `InboxView` `{personaId, open, closed, sent, unread, newer?}`: the teammate's open items and its closed ones, newest first, the items it sent others, newest first, how many open ones it has not read, and the items a newer Hotline saved that this desk cannot read ([The inbox](#the-inbox)). The desk, owner and phone seats |
| `inbox.item` | `{id}` | `InboxItemDetail` `{item, replies}`: one item by id, wherever it is kept, with its receipts and the work thread it started, and the items that answer it. The desk, owner and phone seats |
| `loops.list` | `{personaId}` | `OpenLoop[]`: the teammate's open loops ([Open loops](#open-loops)), active first, then waiting, stale, done and archived, newest first within each. The desk, owner and phone seats |
| `loops.dismiss` | `{personaId, id}` | the `OpenLoop`, archived: the person's Dismiss takes it out of the teammate's working memory, still searchable; one already archived is answered as it is. The desk, owner and phone seats |
| `thread.loop_in` | `{thread, personaId}` | none; the person's Loop in… on a work thread that is open: an item from the thread's teammate, sent from the thread, marked `loopedIn` and carrying the thread's last lines, lands in the colleague's inbox with no card, the person's act its grant; its answer is an item in the thread's teammate's inbox, heard in the thread while it is live, and the thread gets a looped-in `aside` line to draw. Refused for the thread's own teammate, a teammate on a linked desk and a closed thread. The desk, owner and phone seats, on a work thread only |
| `inbound.list` | `{}` | `InboundSource[]`, oldest first: the desk's inbound sources ([Inbound sources](#inbound-sources)). The desk, owner and phone seats |
| `inbound.add` | `{draft}` | the new `InboundSource`; `draft` is an `InboundDraft` (`{type, name, teammates, maxLevel?, filesAllowed?, rate?, secret?}`). Refused for a teammate not on this desk, no teammates, a rate outside 1–120, or a `secret` that names no stored secret. The desk and owner seats |
| `inbound.update` | `{id, muted?, teammates?, maxLevel?, filesAllowed?, rate?}` | the `InboundSource`, each given field changed and checked as `inbound.add` checks it; unmuting releases its brake (`wakes` back to 0). The desk and owner seats; the phone seat with `muted` alone |
| `inbound.remove` | `{id}` | none; the source delivers nothing more, and what it delivered stays. The desk and owner seats |
| `tape.page` | `{personaId, before, limit?, through?}` | `{events, more}`: the `limit` lines of a tape before the line `before` (400 by default, at most 2,000), oldest first, or, with `through`, every line from 40 above `through` up to `before`, so a search hit or a quoted reply can be scrolled to. `more` is whether older lines are left. A `before` the tape does not hold is an empty page. A phone's page is cut as its snapshot is |
| `computer.capacity` | `{}` | `{runtime: "docker"\|"podman"\|"container"\|null, cpus, memoryBytes, source: "runtime"\|"host"\|"default"}`; read-only, for the desk, owner and phone seats |
| `mobile.persona_computer` | `{id, enabled?, memory?, cpus?: number\|null}` | updated `Persona`, once it is saved; turning the computer off stops its container before the answer, and turning it on or off restarts a live session as `persona.update` does, after the answer. Owner phone or desk only |
| `computer.runtimes` | `{}` | `RuntimeReport[]`: detection, rootless-available first; Apple's container only in a macOS build |
| `computer.releases` | `{}` | `ComputerReleases`: `floor`, `repository`, `newest?`, `releases` (floor up, newest first), `checkedAt?`, `error?` |
| `computer.releases.check` | `{}` | the same, after asking the releases endpoint now |
| `computer.status` | `{personaId}` | `{state, url?, viewer?}` — a peek, never a wake |
| `computer.stop` | `{personaId}` | none |
| `computer.remove` | `{personaId}` | none |
| `computer.restart` | `{personaId}` | none; makes the teammate's computer again with the memory and CPUs it has now, between turns if it is running, or stops it for the next start if not ([computer.md](computer.md)) |
| `computer.update` | `{personaId}` | none; recreates the teammate's computer on the release it would be created on now, keeping its volumes, and starts the teammate again if it was running ([computer.md](computer.md)) |
| `computer.cookies.lends` | `{personaId}` | `CookieLend[]` `{id, teammate, site, browserName, profileName, lentAt, keepFresh?, endsAt?, waiting?, fromLaptop?}` — the person's cookies shared with that teammate, a row a site, whether shared from its pane, on a card it raised, or brought over by the import the pane had before; metadata only. `waiting` is a copy not yet in the teammate's browser (its computer not up since the share moved there, or its source unreadable) |
| `computer.cookies.lendable` | `{}` | `{sites: [{site, sources: [{browserName, profileName}]}], unavailable: string[]}` — the sites the switched-on cookie sources are signed into; host names only, read when Add Cookies opens |
| `computer.cookies.lend` | `{personaId, site}` | `CookieLend` — shares the registrable site's cookies, and its subdomains', from the first switched-on source signed into it, into the teammate's browser: its desk browser's storage, or its computer's saved login (copied when the computer is next up if it is down). Refuses a site already shared |
| `computer.cookies.lend.set` | `{personaId, id, keepFresh?, ends?: "day"\|"never"}` | `CookieLend` — Keep fresh copies the site again whenever its cookies in the source change; `day` ends the share a day from now, `never` takes the end off |
| `computer.cookies.sources` | `{}` | `{sources: [{browserId, browserName, profileId, profileName, on}], blocked: string[]}` — each browser profile on the desk host, switched on or off as a cookie source; reads no cookie store. `blocked` says which installed browsers the host refuses the desk and what to allow |
| `computer.cookies.source.set` | `{browserId, profileId, on}` | the sources as they stand; a profile switched off is read for nothing at all |
| `computer.cookies.holders` | `{}` | `CookieHolder[]` `{teammate, name, sites}` — every teammate holding the person's cookies |
| `browser.local.list` | `{personaId}` | `string[]` — the local addresses (host:port) the teammate's desk browser may always open, the person's "Always allow" answers. Desk or owner only |
| `browser.local.remove` | `{personaId, origin}` | `string[]` — the list after taking one back; the teammate's next `navigate` there asks again. Desk or owner only |
| `browser.snapshot` | `{personaId, fresh?}` | `BrowserSnapshot` `{jpeg, at, url, title, size?: {width, height}}` — a base64 JPEG of the visible page, at most 960 wide, and the page's size in CSS pixels. Without `fresh`, the picture of the teammate's or the person's last move. With `fresh: true`, while the person has the browser taken over, the page is pictured again first, at most every 250 ms however many seats poll; an unchanged page keeps its `at`, and a changed one also moves the session's `browser.snapshotAt`. While the teammate drives, `fresh` answers the last move's picture and pictures nothing. Read on no teammate's lane, so a poll is answered while a `browser.go` waits on its load. Desk, owner and phone |
| `browser.take_over` | `{personaId}` | `BrowserView` — the person takes the teammate's desk browser over, as the pane's Take over does: `phase: "person"`, the pane's shield lifts, and the teammate's moves are refused until Hand back (it may still read the page). Desk or owner only (`browserDrive`) |
| `browser.hand_back` | `{personaId}` | `BrowserView` — the teammate has its browser back, as the pane's Hand back does. Desk or owner only |
| `browser.input` | `{personaId, input}` | `BrowserSnapshot \| null` — the page pictured after the person's input, where `input` is `{kind: "tap", x, y}` (a click at that point, in the visible page's CSS pixels, as the platform's own mouse event), `{kind: "scroll", dx, dy, x?, y?}` (by CSS pixels, down and right when positive, scrolling what scrolls under `x, y` when given, else the page), `{kind: "text", text}` (typed where the focus is, at most 10,000 characters) or `{kind: "key", key}` (`Enter`, `Backspace`, `Tab`, `Shift+Tab`, `Escape`, `Delete`, `Space`, the four arrows, `Home`, `End`, `PageUp`, `PageDown`, or one character). Refused with "Take over first: the teammate is driving." while the teammate has it. Desk or owner only |
| `browser.step` | `{personaId, step: "back"\|"forward"\|"reload"}` | `BrowserSnapshot \| null`, once the move has loaded or its wait ran out; only while the person has it. Desk or owner only |
| `browser.go` | `{personaId, url}` | `BrowserSnapshot \| null` — an address the person typed, read as the pane's bar reads one (`example.com` and `localhost:3000` as https), opened as the bar opens it: a local address with no card, the desk's own ports and every scheme but http and https never. Only while the person has it. Desk or owner only |
| `computer.cookies.push` | `{personaId, transfer: {sourceId, browserId, profileId, domains, cookies}}` | `[{domain, cookies}]`; the cookies a window read from its own computer's browser, for a desk on a server ([serve.md](serve.md)) |
| `computer.cookies.offers` | `{personaId}` | `CookieOffer[]` — the cookies shared with the teammate, metadata only, removable after restart; desk and phone |
| `computer.cookies.sites` | `{}` | `{sites: [{site, sources: [{browserName, profileName}]}], unavailable: string[]}` — on-demand host-name discovery; desk and owner only |
| `computer.cookies.answer` | `{personaId, id, answer: "use"\|"open_browser"\|"not_now", source?: {browserName, profileName}}` | none; answers a live `cookie_ask` card. Use Cookies copies the site's cookies from `source`, one the card lists, else its first, into the teammate's computer or desk browser, and only it reads values; Open Browser hands the person the teammate's browser (the window opens it); Not now is the card's close. Sign In is `secrets.capture.answer` with the card's `id` as `actionId`, and `save: false` for a login not saved to Secrets. Desk, owner and phone |
| `computer.cookies.remove` | `{personaId, id}` | none; takes a share back (any `CookieLend` id, an answered ask's included) out of the browser it is in; desk and phone |
| `secrets.use.set` | `{name, use: "auto"\|"ask"}` | `SharedSecret`; desk/owner only, changes metadata and delivers the new set to running computers |
| `secrets.use.answer` | `{personaId, useId, answer: "approve"\|"allow"\|"deny"}` | none; desk/owner/phone, answers one live `secret_use_ask` card. Allow covers one key/site/teammate for ten minutes on the computer |
| `secrets.list` | `{}` | `SharedSecret[]` `{name, updatedAt, kind, sites?, username?, totp?, rpId?, userName?}` — names, kinds and what each is for, never a value |
| `secrets.set` | `{name, value}` | the `SharedSecret` stored, a variable; the value is never answered back |
| `secrets.login.set` | `{name, sites, username, password, totp?}` | the `SharedSecret` stored, a login; the password and seed are never answered back |
| `secrets.delete` | `{name}` | none |
| `secrets.passkey.register` | `{name, personaId, rpId}` | `PasskeyRegistration` `{state: "armed", name, rpId, expiresAt}` — that teammate's computer is armed for ten minutes to make one passkey for `rpId`; a teammate with no computer has its desk browser armed instead, where the desk makes the passkey itself once the card is approved |
| `secrets.passkey.registration` | `{personaId}` | `PasskeyRegistration` `{state: "idle" \| "armed" \| "asked" \| "approved" \| "stored", name?, rpId?, expiresAt?, ask?, secret?}` — where the making stands; `asked` and `approved` carry the site's request `{id, rpId, origin, rpName?, userName?, userDisplayName?, askedAt}`, which waits for the card on the teammate's tape; the room watches the arming itself and stores the passkey the moment it is made, and this answers `stored` with the record, once |
| `secrets.passkey.answer` | `{personaId, askId, approved}` | `PasskeyRegistration` — the person's answer to the passkey card: approved, the browser makes it (`approved`, then `stored` once the room has it); denied, the arming ends (`idle`). Refused when no such request is waiting. The phone may send this one |
| `secrets.passkey.cancel` | `{personaId}` | none — ends the arming with nothing stored; a card nobody answered expires |
| `files.browse` | `{path}` | `{path, parent, entries}`: a directory on the desk's own machine, by absolute path; the owner's file browser ([serve.md](serve.md)) |
| `files.mkdir` | `{path}` | `{path}`, the directory made |
| `files.download` | `{path, offset}` | `{name, mimeType, size, offset, data, next}`: at most 512 KiB of the file, as base64, with `next` JSON `null` at the end |
| `files.upload_start` | `{path}` or `{name}` | `{uploadId, offset, path}`; a new file at `path`, or one staged under the data directory by its plain `name`. An upload belongs to the socket that started it, at most eight at once, and closing the socket removes what is unfinished |
| `files.upload_chunk` | `{uploadId, offset, data}` | `{offset}`, where the next chunk starts; at most 512 KiB decoded |
| `files.upload_finish` | `{uploadId}` | `{path, size}`; never replaces a file already there |
| `files.upload_cancel` | `{uploadId}` | none |

`computer.cookies.sources`, `computer.cookies.source.set`,
`computer.cookies.lendable`, `computer.cookies.lend`, `computer.cookies.lends`,
`computer.cookies.lend.set` and `computer.cookies.holders` are the person's
shared cookies (`session/cookie_lends.rs`). They require an owner or local
desk seat — the phone's allowlist does not name them and no agent tool
reaches them, so the agent can never pull cookies itself. Only `lendable`
reads the host's browsers before a share, and it reads host names; a value
crosses only on `lend`, host to desk to the teammate's browser, and never
enters the tape, the model, the room or a log. A share is recorded on the
room stream (`cookie_lend`) before any value leaves, so it can be taken
back. The rows also read a card answered Use and a site the old import
(`computer.cookies.push` from a laptop, and the retired pane import) brought
over, without rewriting them until something about them changes. When the
teammate's computer is turned on or off its shares move with it, read again
from their sources. A source switched off (`cookie_sources` on the room
stream) is not discovered and refuses every read, whoever asks: `lendable`,
`lend`, Keep fresh, a share's move, and the teammate's own cookie card.
The teammate hears the site names it holds at the start of its next turn.

`secrets.list`, `secrets.set`, `secrets.login.set` and `secrets.delete` are
the operator's store of secrets for teammates to use without seeing them,
kept in the OS credential store through the vault. A name is
`[A-Z][A-Z0-9_]*`, not `HOTLINE_*` and not the shell's own. A variable
(`set`) is a value of at least eight characters that becomes an environment
variable in a granted computer. A login (`login.set`) is one or more sites —
`https://` origins, or `http://` on localhost — a username, a password of at
least eight characters, and optionally a TOTP seed, which a granted computer
types into a form only on a page of those sites when the teammate asks for
`NAME.username`, `NAME.password` or `NAME.code` by name. A passkey is never
sent in: `secrets.passkey.register`, from the teammate's pane, arms that
teammate's computer for one site, `rpId` a lower-case host name, for ten
minutes, starting the computer if it is stopped, and the room then watches
that arming by itself, every two seconds until it ends. Under the arming,
the site's own request to make a passkey waits in the browser: the look
that finds it writes a `passkey_ask` card on the teammate's tape — the
site, the origin, the account the site named — and tells the phones, and
`secrets.passkey.answer` is the person's answer to that card, from the
desk or the phone. Approved, the browser makes it, and the look that finds
the credential minted stores it under `name`, ticks `name` on that
teammate's `persona.secrets`, hands the computer its set, ends
the arming and writes a notice on the teammate's tape, whatever pane is
open — the passkey is made from the teammate's screen, or by the teammate,
so no pane's poll is running at that moment. Denied, the site hears no and
the arming ends. A request that leaves with its page, an arming that runs
out or is cancelled, and a computer that stops each leave the card
expired. `secrets.passkey.registration` answers where it stands, `stored`
with the record once; `secrets.passkey.cancel` ends an arming with nothing
stored. The store is write-only from the window: `set` and `login.set`
answer the record, `list` answers names, kinds and what each is for,
`registration` answers the record once stored, and no command,
subscription or room event ever carries a value or a private key. All but
`answer` require an owner or local desk seat; `answer` is one answer to one request the
person armed for at the desk, so the phone may give it, as it may answer a
permission card. Which teammate may use which secret is
`persona.secrets` through `persona.update`, the teammate's own grant and
not its computer's (a patch still spelling it `computer.secrets`, as an
older client does, is read the same way); a change to a stored
secret also hands every running computer the set its teammate is granted
now, so a rotation or a revocation lands without a restart (see
[security.md](security.md)).

`backends.list` is every harness this machine can start, and the ones it
knows of but cannot, with the reason. Hotline Agent (`id` `"hotline"`) is always
first. `unavailable` is absent when the row can be started here and a
sentence naming what is missing when it cannot. Besides `id`, `name`,
`description` and `unavailable` it may carry `models` (what the agent last
offered here), `signIn` (its last look or session found it wanting sign-in: it refused the session, or said so in answer to ACP's `auth/status`)
and `checking` (installed, never looked at on this desk, and its first look is
under way: signed in or not is not known yet, so the switcher says "Checking"
and offers no press until a later read settles it). Nothing in it needs a
credential to read, so the phone seat may ask it too. A reason can still name the machine's accounts
and folders, so a companion is sent `"Not available on this desk. Its owner can
see why."` in its place, unless it is one that names nothing of the kind (`Not
installed`, `is not published for this computer`: `PLAIN_REASONS` in
`crates/hotline-core/src/wire/seat.rs`).

`mobile.persona_create` is the phone's own narrow `persona.create`: it names
a teammate and, optionally, a goal, a harness, a model and an effort, and
core fills in the rest with what the phone posture must never widen — the
workspace as reach, a fresh workspace under the data directory as `cwd`, no
computer, no background work. `requestId` is a uuid the phone mints; it
becomes the teammate's id, so a retry after a lost acknowledgement answers
the teammate already made rather than making a second one. `backendId`
defaults the way `persona.create`'s does and must otherwise name a row
`backends.list` reports with no `unavailable`; naming anything else, an
unparseable `requestId`, or a blank name are each refused with a sentence.
The full `persona.create` — reach, path and computer included — stays
desk-seat only.

`welcome` is what the window's welcome pane reads in place of an empty
room: the providers with a live credential, by name; the ACP harnesses this
machine can start; the room's default backend; `canRun`, true once a
teammate could run on a provider or on a harness that is the default; the
number of teammates; and `setUp`, true once a teammate has been made in the
room, whether or not one is left. It is derived from the credentials,
`backends.list` and the room stream every time it is asked, never stored, so
there is no "seen" flag to reset. `setUp` reads the stream's `persona`
events with their tombstones: a delete leaves one in the teammate's place, so
a room keeps having been set up through deletes and compactions, and a room
imported with teammates is set up from its first open. The pane is on screen
exactly while the room is not set up, and opens on the step that is still to
do; a room that is set up and empty keeps the window and offers New teammate
instead.

`session.answer_permission` is refused when nothing is waiting behind that
request any more — the turn ended, the session stopped, or somebody else
answered first — so a stale card cannot silently let an agent through.

The same command answers a room-owned `collab:<id>` card before any driver is
asked. It is raised only for a request up in access, a caller with its own
folders asking a recipient with the whole machine, or for a request to a
recipient on another agent from a caller without the whole machine; between
equals or down, there is none. Its title is the heading, `<caller> is asking
<recipient> for work`, a blank line, and `<recipient> has more access than
<caller> and works with its own access: your whole Mac.`, or for a recipient
on another agent `<recipient> runs on <agent> and works with its own
access.`; a caller on a linked desk has `From <desk>.` first, the desk by the
name this desk shows it by. The card also carries `teammateAsk`: `fromId`,
`fromName`, `toId`, `toName`, `desk` for a caller on a linked desk,
`asks`, how many requests its answer is for, and `titles`, the inbox
items' titles among them, oldest first, at most five, each one plain line
of at most 120 characters with no variation selector (`peers::ask_title`),
so a client says who asks whom from the desk's records and draws the
senders' titles as text alone, never parsing the heading. There is one card
per direction: a later request from the same caller to the same recipient
joins the card up, and the card is written again under its id, its `ts`
kept, each time one joins or leaves, so it never says less than its answer
covers; the decision carries the same. Its options are `allow` ("Allow",
every request waiting on the card), `allow_always` ("Always") and `deny`
("Deny"). An always choice
adds the recipient's footing (its agent, and for Hotline Agent whether
Whole machine is on) to the direction's `collaboration_informed` room record,
`{"kind": "collaboration_informed", "id": "collaboration:<from>:<to>",
"from", "to", "footings": [..]}`; it is in force while the recipient stands
on one of them, for a question or work alike, and is taken away only by
`collaboration.revoke`, deleting either teammate or unlinking the sender's
desk. The roster row lists each sender's as `always`. Every teammate a
client is served (a roster row, and the answers to `persona.create`,
`persona.update` and the `mobile.persona_*` commands) still carries
`allowedSenders: []`, always empty and never a list, because the phone
before 0.51 reads its length on every teammate; no stored record carries
it. An answer given on a
card whose recipient has moved since records nothing, and the card is raised
again in the new words as a new card: a held item's card is
`collab:<item>@<footing>`, the same across a Stop or a restart and new
exactly when its words are, so an answer to the old words finds nothing
waiting. A held inbox item's card waits for the person until the item expires at three days; a request that is no inbox item (a handoff or question, which a linked desk's teammate sends) waits ten minutes and is then refused, its card expired. ACP mode and Computer access do not imply Whole machine authority. `list_teammates` returns each other teammate's
`personaId` and `name`, plus what the roster already knows about it: `state`
(`idle`, `working`, `waiting` or `stopped`), the words beside its mark as
`activity` (the roster row's, below), and `workingOn` (`title` — the open chapter's or the goal's,
whichever there is — and `lastTurnAt`); and who it is and what it can do:
`goal`; `agent`, the backend by the name a person knows it (Hotline Agent, Claude Code, Codex…); `model` and `effort` when set; and `capabilities`: `computer` (`none`, `attached`, or `in use` by its session now), `webSearch`, `imageGeneration`, `backgroundWork`, `messageTeammates` (`directly` or `after approval`), `reach` (`workspace` or `whole machine`) and `mcpServers`, the granted servers' names. Never a message's text, a working path, a
server's address or login, or a tool inventory.

`teammates.exchange_resume {a,b}` and `teammates.exchange_stop {a,b}`
answer a pair's `exchange_paused` card from either seat. Keep going resets
the twelve-message count and releases queued asks, handoffs and replies;
Stop settles outstanding work without revoking collaboration, and
nothing is sent between the two until the person next writes to one of them,
in any of its threads (`thread.prompt` on its `dm`, a work thread, a call or a
job, `session.prompt`, `mobile.prompt`, or a line said on a call), which also
starts the count afresh, as such a line does for any pair that is not paused.
A line the person writes while the card is up does not answer it, and leaves
the count.

`teammate.quiet_resume {personaId}` and `teammate.quiet_stop {personaId}`
answer the same card for one teammate, `quiet_paused {id, ts, turns,
status}`, written to its tape when its main conversation has begun the room's
`quietTurnsPerHour` quiet turns in the last hour: no quiet turn begins while
it waits. Keep going counts afresh and wakes the teammate for what waited;
Stop holds it until the person next writes to it, as a pair's Stop does. Both
belong to the person, on desktop or phone; one for a card already answered
is refused with "That pause is no longer waiting for an answer."
The card's status becomes `resumed` or `stopped`. These are operator
commands, not teammate tools. There are no link commands or roster links.

`human.answer` is the same fact for a `request_human` card: `done` or
`declined`, with an optional `note` the agent receives word for word. A card
that `delivers` is answered off the tape at any time until it is settled,
across restarts, and the answer reaches the teammate as a `delivery`. No tool
waits on a card. One that expired, that somebody else answered first, or that
the teammate withdrew (`withdrawn`) is refused. A card marked `deskOnly`, a
teammate's `propose_inbound`, is answered from the desk or owner seat only:
the phone reads it and its answer, by `human.answer` or `thread.answer`,
either way, is refused with `"A new outside source is approved at your desk.
Answer this card there."`, and its push carries no `categoryId`, so the
notification has no keys. A card marked `typedAnswer` (a `request_human`
card's, set where it is made) is one the person's typed words answer in a
thread a teammate handed over; any card without it, including one written
before cards carried it, is answered only by its buttons. The
tape still writes `dismissed` for a decline, which is the previous edition's
word for that afterlife.

`PersonaDraft` is `{name, goal?, team?, backendId?, cwd?, reach?, folders?,
modelId?, effortId?, computer?, backgroundWork?}`. Create fills what the draft leaves blank: a fresh
uuid, name `"Untitled"` if blank, empty goal, `backendId` from the room's
`defaultBackendId` or `"hotline"`, a workspace under the data directory,
`mcpPolicy` `{mode: "none", serverIds: []}`, and no `reach` unless the
draft asked for `"machine"`. Background work is off unless the draft turned
it on. The whole teammate is written as one room
event; a patch is folded over the record and the whole record is written
again, because a stream folds by id and a partial line would leave half a
teammate. A patch that names `cwd`, `reach`, `folders`, `goal`, `mcpPolicy`,
`skillPolicy`, `backgroundWork`, `backendId` or
`harnessOverride`, turns `computer.enabled` on or off, or takes something
from a computer that is on (a mount or a computer secret), invalidates
current main and peer execution before writing the record, clears queued
turns, and then reattaches a live main session. The old driver cannot keep
using the previous grant while the new one is being installed.

A change is answered once it is saved. `persona.update`,
`mobile.persona_update`, `mobile.persona_access` and
`mobile.persona_computer` answer when the change is saved, not when the
teammate is back. By the answer, what the change took away is gone (the old
session's handles, its threads' and its peers' grants are revoked before the
record is written) and the record is durable. A change that takes something
from the teammate's computer — turns it off, takes a folder, a declared
mount or a secret from it, makes one read-only or protected, moves the
workspace, or has the teammate run as the person — also stops its
container before the answer (removes it, for a moved workspace or mount),
and restarts a live session. The answer waits for that stop twelve seconds
at most; a stop still going then goes on, and the change is answered as
saved. A stop that fails is an error, `Saved, but <name>'s computer did not
stop, …`, which comes after the change is saved, and is said on the
teammate's conversation too, as a failure after the answer is. Until a later
try stops it, any change that touches that teammate's `computer`, `folders`,
`secrets` or `secretGrants` answers the same error. `persona.delete` answers
once the deleted teammate's container is removed, with the same error. The restart is the desk's own
work after the answer: a computer turned on is made, started and checked in
it, and a harness answers its handshake in it, which can take far longer
than a phone waits for an answer (twenty seconds). The restart is told on the
teammate's `SessionInfo` as any start is: `stopped`, then `starting`, then
`ready`; or `stopped` with `error` saying why when it fails. The restart
takes its place behind the teammate's start gate before the answer, so a
prompt sent after the answer waits for it and lands on the session it brings
up. When that gate is free as the change is answered, which is the usual
case, the teammate's authority is opened again on the new record before the
answer too, and a `session.start` sent after it waits for the restart rather
than being refused; when another start holds the gate, the restart waits
behind it, and a `session.start` meanwhile is refused as revoked, as during
any policy change. A second change while a restart is under way starts the
teammate again on both; a stop during it leaves the teammate stopped. A room
preparing to restart for an update refuses the change's restart in the
answer (`Hotline is restarting`), after the change is saved, as before.
`session.set_mode` into or out of a mode its harness is launched in (Grok
Build's Always approve), also when `mobile.persona_access` names one, still answers
after that relaunch.

`folders` is the teammate's extra folders, `[{path, writable?}]`, on the
persona and the draft. Absent means none, and so does an empty list, which
is how a patch clears them. `writable` absent is `false`: read-only. Create
and a patch naming `folders` check every entry before anything is revoked
or written, and refuse the whole list with a sentence when one is not an
absolute path (`~` expands) to an existing directory, is `/`, the home
directory or a folder holding it, Hotline's data directory, a folder
holding it or a folder inside it (another teammate's workspace there too),
is this teammate's workspace or inside it, overlaps another entry, or when
there are more than 16. What is stored, and answered, is each path as the
directory it resolves to (`/tmp/x` is `/private/tmp/x` on macOS); the same
folder twice is one entry, writable if either said so. A teammate's
`SessionCapabilities.additionalDirectories` says whether its harness took
them when its session opened; Hotline Agent's is `false` and means nothing.

`pinnedTeammates` is the desk's pinned teammates: a list of up to three
persona ids, in the order they sit at the top of the team. `persona.pin` is
how it is written; a patch that names it is held to the same rules (a list of
ids, repeats dropped, more than three refused). Deleting a teammate takes its
pin with it, and a stored list that names someone no longer on the team reads
as if they were not in it. Companion phones cannot read settings, so the
roster carries each teammate's slot as `pin`.

`teamOrder` is the desk's own order of its team: a list of persona ids, first
to last, as the person arranged the list under the pins. `persona.arrange` is
how it is written, the whole list at a time; a patch that names it is held to
the same rules (a list of ids, repeats dropped). A teammate it does not name
has no place yet and is listed after those that have one, so a teammate made
after the list was arranged goes at its end, and a desk that has never been
arranged lists its team as it always did. Deleting a teammate takes its place
with it, and a stored list that names someone no longer on the team reads as
if they were not in it. The roster carries each teammate's place as `place`.

`teamLead` is the desk's lead: one persona id, or absent. `persona.lead` is
how a person writes it, and a `settings.update` patch that names it is
refused. The core writes it too, by one rule: a desk with exactly one
teammate and no lead makes that one lead, after `persona.create` and
`mobile.persona_create`, after the person approves a lead's `add_teammate`
card, after `persona.delete`, and when the desk opens. So
a desk's first teammate leads, and a desk from before the lead with one
teammate opens with that one leading. Deleting the lead clears it; with two
or more left nobody is picked. A stored id that names someone no longer on
the team reads as no lead. The roster carries it as `lead` on that
teammate's row.

The lead's own session is the one teammate offered `add_teammate`. It
raises an ordinary `human_action` card (`question: true`, action id
`new-teammate:<uuid>`) and nothing more; `human.answer` with `done` on that
card writes the teammate the card showed, the same record `persona.create`
writes for a draft naming only a name and goal, and `declined` writes
nothing. No command or field was added for it.

`settings.update` writes one event per key. JSON `null` is a tombstone
and puts that key's default back. The result is the room's settings after
the patch. On a desk in a Space's member list, the keys the Space keeps
(`SpaceSetting` but `name`: `personName`, `accent`, `chapterIdleHours`,
`inboxKeepDays`, `quietTurnsPerHour`, `archiveAfterDays`) are changed for
the whole Space: the desk signs one `setting` record of the member list a
key, sends it on with the list, and writes the Space's value into its room
before it answers, so the result and every reader of the room show it.
Every other key, `linkPreviews` among them, and every key on a desk in no
Space's list, is the room's own as before. Refusals, each for the whole
patch, nothing signed: on a server, a patch naming `inboxKeepDays`,
`quietTurnsPerHour` or `archiveAfterDays` (set or cleared) answers
"Change this on a desktop." (the keys a server may change are
`ServerSpaceSetting`); from a seat of another device that the Space does
not hold now as the person's own phone or one of its desktops (a
companion, a phone paired with that desk alone, a grant from before
kinds, a device the Space let go), "Change this from a desktop of the
Space or from your own phone."; faster than about one change a second
after a burst of ten, "Wait a moment, then try again." Each value is
checked first, as for a desk of its own: `chapterIdleHours` is a whole
number of hours from 1 to 336, and anything else is refused. A patch that names `mcpServers` invalidates all main and peer
sessions before persistence and reattaches live main sessions afterward.
Policy updates are serialized across client sockets. One failed restart
does not prevent the remaining teammates from applying the change.
`inboxKeepDays` is how many days a closed message between teammates is
kept before the desk removes it: a whole number from 1 to 3650, 30 by
default, and a patch with anything else is refused
([agent-inbox.md](design/agent-inbox.md#what-is-kept)).
`archiveAfterDays` is how many days a teammate may go with no activity
before the desk archives it: a whole number from 1 to 3650, and unset, the
default, is never. The desk never archives its lead, a pinned teammate, one
with a job that has not ended, one with a question waiting on the person,
or one at work.
`linkPreviews` is `true` unless the person turned link previews off;
`false` makes `link.preview` and `link.icon` answer `null` without the desk
contacting any site ([security.md](security.md#link-previews)).
`webSearch` is `{disabled, enabled?, urls?}`: `disabled` lists the hosted
providers switched off (absent is all on), `enabled` the self-hosted ones
switched on (absent is all off; only `searxng`), and `urls` SearXNG's
instance as `{searxng: url}`. A self-hosted provider switched on with no URL
is written off, and a URL that `websearch.set_url` would refuse is refused
here too ([security.md](security.md#web-search-over-a-searxng-instance)).
`computerRuntime` is the user's pick of `"docker"`, `"podman"` or
`"container"`; absent means the first available runtime. `computerImage`
is the room's default image, under a teammate's own. Neither reattaches
anything: both are read when a computer wakes, as are the teammate's own
`persona.computer.memory`, `cpus`, `pids` and `mounts` through `persona.update`.
Only changing whether a computer is enabled reattaches the teammate; limit,
image and mount edits apply on the next container creation, not a restart of
an existing container. Secret-grant edits are handed to a running computer.

`capabilities.options` feeds Settings > Providers > Use for and Calls, and
Settings > Budgets, and reads the same connections `images.status` and `voice.status`
resolve from. Its `spending` is `CapabilitySpending`
`{budgets: SpendingBudget[], unavailable?}`: always the `chat`, `voice` and
`images` budgets in that order, each
`{kind, dayUsd: number|null, monthUsd: number|null, spentDayUsd, spentMonthUsd, lines}`.
A `null` limit is no limit. `lines` say what the spend went on:
`teammates` (Hotline Agent turns on per-token keys; ACP teammates bill their
own accounts and are not counted) and `callAssistant` for chat,
`transcription` and `speech` for voice, none for images. Teammates come from
`chat-ledger.json`, the call assistant and voice from `voice-ledger.json`,
images from the image tally (`spending.json`);
`unavailable` is set when either cannot be read. The `stt` and `tts` options are every speech model each
connected provider offers, as the provider lists them (cached for a day; the
provider's default when it cannot be asked), with voices on each speaking
model and the default model first, and each provider says whether it runs on
the desk's own machine (`onDevice`) and what it costs as the voice ledger
counts it (`cost`: `free`, or a price). `live` is the live models calls can
run on, `{front, credential, modelId, name, providerName, voices}`, one per
connected login or key that runs each, absent when none is; `deviceName` is
what Settings calls the desk's machine, `this Mac` on macOS, else `this
computer`; see `docs/voice.md`. The command may wait on
those lists for up to five seconds; starting a call does not. Voice reads
`settings.spending` when the owner has set it. A room that never set it but
kept an early version's `settings.voice.dayUsd` and `monthUsd` has those as
its Voice limits, and no others.

`images` is an `ImageSettings` object `{provider?: string, model?: string}`,
defaulting to `{}`. An omitted provider selects the first connected provider
that can make images, on its default model; a model is used only with an
explicit provider. An unavailable explicit provider is reported rather than
silently switched. The provider `off` (Settings › Providers › Use for ›
Images › Off, never the default) turns image generation off: `images.status`
is unavailable with "Image generation is off in Settings", `generate_image`
is left out of every teammate's tools (Hotline Agent's list, the MCP listing
and the tool ledger) and refuses with those words if called, and
`capabilities.options` reports the pick as `off` named "Off". A new
teammate's picture is then not offered. An older desk reads `off` as an
explicit provider that is not connected, so it reports images unavailable
too. `spending` is a `SpendingSettings` object with a budget
each for `chat` (teammates and the call assistant), `voice` (transcription
and speech) and `images`, each `{dayUsd?: number, monthUsd?: number}`:

```json
{"chat": {"dayUsd": 5, "monthUsd": 50}, "voice": {"dayUsd": 10}, "images": {}}
```

An absent or `null` limit is no limit, and the default is no limits at all.
Each limit must be finite and non-negative; zero turns that budget's paid use
off. The shared `{dayUsd, monthUsd}` earlier versions wrote is still
accepted, as the voice and images limits with chat unlimited, and is stored
in the new shape; mixing it with budget keys is refused. Each object replaces
the whole setting rather than merging its fields. Top-level `null` restores
the whole object's defaults. Image selections must be non-blank strings when
present. Both objects are typed and validated before any key in an update is
written; unknown settings keys retain their existing map semantics. Malformed
stored image or spending overrides remain visible so consumers refuse them
rather than automatically selecting a provider or restoring paid budgets.

`images.status` describes the current selection using the desk's existing
vault connections. It makes no image or provider request and changes no
settings. `available: true` carries the resolved provider and model ids;
`available: false` carries an `unavailable` reason and omits those ids.
`spending`, when readable, is `SpendingSummary` `{dayUsd, monthUsd}`: recorded
usage including reservations for the current UTC day and month, not the caps.
It comes from the same room ledger image generation uses. Invalid saved
spending settings or an unreadable ledger omit that summary and carry a
`spendingUnavailable` reason; image-provider availability is independent of
this spending readiness. A status read never creates a spending file.
Status and image generation read settings strictly: a malformed room JSONL
line or an `images`/`spending` event whose kind is not `setting` refuses the
operation rather than restoring defaults. Status reports `available: false`
with safe `unavailable` and `spendingUnavailable` reasons and omits the
provider, model and usage summary; no raw room content is included.
Credentials and keys are never returned. Owners and the local desk may ask;
companions receive `forbidden`. Test room handles default to unavailable.

Codex subscription images use an existing Hotline ChatGPT sign-in
(`openai-codex`); the only supported model is `gpt-image-2` (also the
default). Grok images use an xAI key or a Grok sign-in (`xai`, offered as
`Grok` or `Grok (subscription)`), with `grok-imagine-image-2.0` by default.
Automatic selection takes a subscription before a paid key, and a
subscription falls back only to another subscription, never to a paid
provider. `available` means configured, not verified image entitlement:
status neither refreshes a login nor calls the provider.

The existing `generate_image` tool uses the Codex backend's internal image
endpoints, with automatic size and quality; aspect is a prompt instruction,
not a guaranteed pixel ratio. It supports up to five PNG, JPEG or WebP
references. It refreshes only Hotline's saved login, never starts a login or
reads Codex CLI credentials. Subscription results return `costUsd: null` and
`billing: "subscription"`; paid-provider results retain their existing numeric
cost. Subscription calls do not reserve or charge the dollar ledger, including
when dollar spending is disabled or exhausted. Malformed settings still refuse.
Upstream subscription limits still apply, and a refusal is retried only
through another subscription. This internal endpoint may change; live compatibility and
account entitlement must be verified separately before relying on it.
The capability lease is checked after login refresh and immediately before
dispatch. A refresh that exceeds 30 seconds asks the caller to try again;
it does not claim the login is invalid or send an image request.

`computer.capacity` reports totals, not free resources, cached for about a
minute per runtime preference. Docker/Podman totals take precedence, then
host totals, then four CPUs and 8 GiB. A stopped installed runtime keeps its
name; `runtime: null` means none installed. `source` identifies the fallback.
`mobile.persona_computer` is advertised by the owner-only `personaComputer`
hello capability. It preserves omitted fields and all image, process-limit,
mount and secret choices; `cpus: null` removes the cap. CPU caps must be
positive multiples of 0.5 no greater than capacity; memory must be whole
MiB/GiB (`4608m` or `4g`), at least 512 MiB, in 512 MiB increments, within
capacity. An empty change is refused. Apple rounds CPU caps upward to whole
CPUs; Docker and Podman retain fractions.

`computer.runtimes` is detection for the window: every CLI Hotline knows,
whether it is on PATH, why not, and whether it is rootless. `computer.status`
is a peek at one teammate's container (`running`, `stopped`, `absent`).
`url` is the MCP endpoint and `viewer` is `http://127.0.0.1:<host port for
8787>/#<token>` when it is running and this process woke it, so the window
can open the desktop later. The token rides in the fragment, which the page
reads and the server never sees in a request line.
`computer.stop` and `computer.remove` do not wake anything.

`enabledModels` is an object from provider id to an array of model ids
(bare catalogue keys, so OpenRouter keeps its own slash). A provider
absent from the object shows every model; a present one shows only the
listed ids. A value that is not an object, or an entry that is not an
array of strings, reads as absent — a bad setting costs its own filter,
never the picker.

`defaultModelId` is the person's standing model for Hotline Agent, set in
Settings, a `provider/model` string. `lastModelId` is the model a Hotline
Agent teammate most recently ran on or was set to, written by the wire.
Both are absent until someone writes them. JSON `null` on
`defaultModelId` puts the last-used fallback back.

`session.set_model` writes the teammate's `modelId` first and switches a
live session second. It works on an idle teammate: the persona is the
truth, and the live switch is a courtesy to the turn already running. A
Hotline Agent id the desk's `models.list` does not name is refused; an ACP
teammate accepts any non-empty id, and the harness validates when live.

The effort moves with the model, chosen by the core so every client lands
the same way. For a new model with levels, in order: the teammate's own
last effort for it (`effortByModel` on the persona); else the desk's last
for it from any teammate (the `effortByModel` setting); else the current
effort, when the new model offers it; else the highest level the new model
offers that is not above the current one, placed by the current model's own
order of levels or, failing that, by low < medium < high < xhigh < max <
ultra, never a step up; else the new model's default. Auto (an agent's
level named `default`) carries over only to a model that offers it and is
never ranked, so a model without it lands on its default. The landed level
is written as `effortId` with the model; on a live session the model is set
and then the effort, unless the session already reports it. A harness model
whose levels the desk does not know is placed once its session reports
them; at rest it keeps the teammate's `effortId`. A model without levels
changes nothing. Both memories are keyed `backend/model` (`claude-acp/opus`),
and each level chosen, by `session.set_config` or by a switch, is written to
both.

`session.set_config` is the same shape for a setting that is not the
model or the mode. For a Hotline Agent teammate with `configId` `"effort"`,
it writes `effortId` (or `null` when `value` is empty) first and
switches a live session second. A value the teammate's effective model
does not list is refused; when no model is known yet, the value is
accepted. An ACP teammate goes only to the live session — idle is "That
teammate is not running." A companion phone may set a config only when the
live session reports it in the effort category, whatever the harness named
it, because a harness may serve anything as a config, a permission posture
included. `models.efforts` is the idle picker's list for
one catalogue id, each choice labelled (`low` → "Low", `xhigh` →
"Extra high"), with `defaultId` naming the level a teammate with no
stored effort runs at. That is `high` whenever the model lists it, so a
fresh Hotline Agent teammate thinks properly instead of at whatever the
provider picks when nothing is sent; a model with no such level runs with
nothing sent. The stored `effortId` always wins over the default, and a
model switch to one that does not list the stored level falls back to the
new model's default.

`effortId` on the persona is the stored effort, optional like `modeId`,
for Hotline Agent and for a harness's effort picker alike; a harness's other
settings are `configChoices`, by its own config ids. `effortByModel` on the
persona and the room setting of the same name map `backend/model` to the
last level chosen for that model, the teammate's own and the desk's.

`models.catalog` lists a provider's discovered models when available, with
manual additions and bundled metadata matched by exact provider/model ID.
Without a discovered list, the bundled catalogue supplies the fallback.
Models absent from models.dev remain visible; `metadataKnown` distinguishes
exact catalogue matches and `manual` identifies user-added IDs. Live names
and limits take precedence over bundled values; the bundle fills missing
metadata. Unknown optional limits and capabilities are omitted. Each row's `enabled` flag reflects the
saved filter. An unwired provider is an error.

`credential.refresh_models` uses the active connection and Rig's native
listing client (Hotline's own reader for OpenRouter, Ollama, xAI and
ChatGPT), keeps only the models whose kind is chat, then answers with
`models.catalog`. An absent connection or
unsupported discovery method is an error. Failed discovery preserves the
last successful list; manual IDs remain separate. Refresh never updates
selected models or enabled-model filters. `providers.list` exposes
`modelDiscovery` so the window offers Refresh only for supported providers.

`models.manual_set {providerId, modelIds}` replaces the manual IDs for an
active non-custom connection and returns its updated `models.catalog`.
The input is a list of exact model IDs, not display labels or URLs. It never
changes credentials, endpoints, filters, or the current model. Copilot manual
IDs must also occur in its successfully fetched account list. Custom
connections continue to edit their IDs through `credential.custom_save`.

`providers.list` also exposes `credentialKinds`, the methods each provider
offers (`api_key`, `oauth`, or `local`). `credential.create` accepts only
providers offering `api_key` and refuses blank keys, and a key the provider's
own model listing answers 400, 401 or 403 to. A listing that cannot be reached
does not hold a key back.
`credential.connect_local {baseUrl}` validates an Ollama HTTP/HTTPS URL,
discovers its models, and then records a `local` credential with that
`baseUrl`. It writes no secret. The chosen server may have a reverse-proxy
path, but the URL cannot contain credentials, a query or a fragment.

`credential.custom_save {id?, draft: {name, baseUrl, api, models, secret?}}`
creates a custom connection or edits the given active custom credential.
`api` is `responses` or `chat_completions`; `models` holds raw model IDs.
Omitting `secret` preserves the existing key; an empty string removes it.
A saved key cannot be reused at a changed URL without explicitly re-entering
it. The result is credential metadata with `custom: {api, models}` and a stable
`providerId` of `custom-<credential-id>`. Its kind is `api_key` or `local`.
The generic `openai-compatible` provider row uses these commands, not
`credential.create`.

`credential.custom_models {id?, baseUrl, secret?}` discovers model IDs through
Rig's OpenAI client, using the same key semantics. It returns a sorted list
without saving anything. Errors leave manual models usable. Custom model
catalogues and enabled-model filters are keyed by the unique provider id.
Custom keys live privately beside their credential, bound to the normalized
base URL, and are never returned in credential metadata.

`credential.login` starts sign-in for a provider offering `oauth`, and
answers with a login id and browser URL. ChatGPT, Copilot and xAI also provide
a `userCode`; OpenRouter leaves it empty and uses a loopback PKCE callback.
It is start-then-poll so a sign-in does not hold the ordered mutation worker.
`credential.login_status` reports `pending`, `done`, or `failed`; an unknown
id is an error, and a finished login stays queryable until process exit.
The login id is the credential id. `credential.login_cancel {loginId}`
stops a pending attempt, closes its callback listener or polling future,
and discards its unfinished vault files. A completed attempt stays completed.
OpenRouter expires after five minutes waiting for the browser; all login
attempts are bounded by ten minutes overall. Only credential metadata is
returned through the wire; acquired keys remain in the private vault.

`mcp.auth_start` and `mcp.auth_reconnect` discover an HTTP MCP server's
protected-resource and authorization-server metadata, register a native
client only when the advertised DCR endpoint exists, and return an
authorization URL. The browser returns to the native loopback listener;
`mcp.auth_callback` is for a browser that is not on the desk's machine. The
window on a laptop uses it for a desk on a server: the redirect lands on the
laptop's own `127.0.0.1`. The desktop app listens there for that one return
just before the browser opens (`crates/hotline-app/src/signin_return.rs`)
and the window sends what it caught, the redirect with only `code`, `state`,
`iss` and `error`; when the port is in use on the laptop, or the app stops
listening, the page fails to load and the person pastes the address it ends
on. The desk cannot tell the two apart, and checks the state in constant
time. An agent's own sign-in on such a desk comes back the same way, through
`backend.auth.return`. Only that login's own callback finishes it: the
redirect's scheme, host, port and path, no userinfo or fragment, and the
login's `state`. A wrong address leaves the sign-in waiting for the right one,
and no answer repeats the address, which carries the code. `mcp.auth_status` reports `signed_out`, `pending`, `signed_in` or
`failed`; its result never includes an access token, refresh token or client
secret. `mcp.auth_sign_out` revokes the live gateway capability before it
deletes the registration and tokens from the protected vault. Signing in
does not change a teammate's MCP policy: once it completes, each running
main session is rebuilt to connect with it when its turn is over, and
nothing a teammate holds or was given ends
([sessions.md](sessions.md#reattaching)).

`mcp.secret_set` is the other credential: the token a server in `bearer` or
`header` auth mode sends on every request. The window saves it before it
writes the server into settings, so the reattach that write causes finds
the token in the vault; the settings entry carries only the mode and, for
`header`, the header name. A server can be saved before it exists in
settings, which is how a new one is added in one go. `mcp.auth_status`
answers `signed_in` when the vault holds the token and `signed_out` when
it does not, and `mcp.auth_sign_out` forgets it.

`session.prompt`'s `replyTo` is the id of the message this one answers, and
`aboutItem` the inbox item it follows up on (the person's Ask a follow-up):
the line is written with it as `aboutItem`, and the teammate is told which
of its topics with a colleague the line is about
([agent-inbox.md](design/agent-inbox.md#topics)); an item the teammate
neither sent nor received is refused.
`attachments` are `{kind: "image"|"file", name, path, mimeType?, size?}`.
The command returns as soon as the turn is started; what the turn
produces reaches the client as tape events and ephemeral deltas.

A teammate sends the person a file with its `send_file` tool, and the file
arrives as the teammate's message: an `agent` event whose `text` is the
caption, possibly empty, and whose `attachments` holds the one file,
`{kind, name, path, mimeType, size, width?, height?, origin}`. `kind` is
`image` for a picture, which the desk has already made into a JPEG of at
most 2000 px, and `file` for anything else, kept as it came, up to 25 MB.
`width` and `height` are a picture's pixels, so a client can hold its
place before it loads. `origin` says where it came from in words. `path` is
the desk's own copy, under `files/` in the data directory, and means
nothing off this machine: a client reads the file with `file.read`, which
names a message and never a path, and serves only the one file the desk
kept for that message. A message with no such file is `"That message has
no file."`; an offset past the end is refused in a sentence. A phone needs
no capability to ask: only a desk that serves `file.read` sends a
teammate's file.

An `agent` event the teammate posted from somewhere other than the
conversation itself carries where it came from: `from`, `{thread, kind}` as
on a delivery, for a call, a work thread or a job's thread, and
`scheduled`, the job's stamp as on a user event, for anything a job or a
reminder posted. A client says
"From the call", "From a scheduled job" from them; the text does not. Both
are optional, and absent from everything the conversation's own turns say.

A teammate's `avatar` is `{hash, by: "self"|"person", updatedAt}`, and is
absent when the teammate shows its initial. The picture is kept under
`avatars/<teammate>/<hash>.png` and never rewritten, so a client may cache it
by hash for good. A picture with no transparent pixel is kept with no alpha
channel, so a client can tell from the file that it fills its circle and
draw nothing behind it. A teammate sets its own with the `set_avatar` tool, from a
file, or draws its face with `make_face`; `persona.update` accepts
`avatar: null` to clear it and nothing else for that field. None of them
restarts the session. A face carries its `recipe`: `{style, parts, colors,
seed, madeBy: "desk"|"teammate"}`, each of the style's parts by name with
the variant drawn or `null`, each colour drawn by slot as `#rrggbb`. The
PNG is its rendering. A picture from a file, and a record older than faces,
has no `recipe`. A face in a style the desk no longer draws keeps its
picture and recipe; `make_face` asked for a change in that style says the
style is gone and names the styles there are.

A face in a style that blinks (`pixelbot`, `moods`, `sprouts`) also carries
`poses: {shut}`: the hash of the same face with its eyes shut, at the same
size, framing and ground, kept beside the picture the same way (no alpha
channel exactly when the picture has none) and read with `avatar.read` like
it. It is DiceBear's own blink held at one moment: moods' and sprouts' eyes
squashed flattest, pixelbot's eyes down to their bottom row. A face that does
not blink (pixelbot's one-row `soft` eyes, a picture from a file, a face in
a style the desk no longer draws) has no `poses`. The pose is written and
removed with its picture. A face kept before poses gets its pose when the
desk opens, before any client connects. The window shows the shut picture for a moment, again and again,
while the teammate is working, so its face blinks.

`search.thread` defaults `limit` to 20 and clamps it to 1–40.
`search.all` defaults `limit` to 30 and clamps it to 1–60. A query is cut at 200 UTF-16 code
units. Hits are chapters first, then messages; a thread hit has no
`personaId`, a global hit does. `truncated` is true when more messages
matched than the limit. A missing index or an empty query is
`{hits: [], truncated: false}`.

`chapter.list` is the tape's chapter markers: `{id, startedAt, endedAt?,
title?, note?, status?, closedBy?, messages}`.

`peers.list` is every thread this teammate has with another teammate:
`{threadKey, withPersonaId, withName, exchanges, lastAt, waiting,
workingPersonaId?, preview}`, newest first. `preview` is JSON `null` when
nothing has been said, rather than omitted, so a thread that exists is
still a row. The events of one of them are a `{"thread": key}`
subscription, which is a stream like any other, so there is no command
that loads a thread. `peers.mark_read` says that
those messages have been read and answers how many actually moved: an id
naming nothing, an event that is not a message, and a message that is
already read all move nothing, which is what makes a repeated receipt
harmless. A pair has no agent of its own, so no card is raised in it: a
question is answered, and its cards raised, in a conversation of the
recipient's. (`peers.answer_permission`, which answered a card in an older
version's peer turn, is gone.) A message's `receipt` is `sent` when it enters the thread and
`read` once the recipient's session has proved a turn on it; nothing ever
un-reads a message.

`backup.create`, `backup.inspect` and `backup.status` answer only the desk's
own seat: an owner's device, a companion and a linked desk are refused,
because each names a file on the desk's disk. `backup.create`'s `path`
ends in `.hotlinebackup` and is replaced if it exists; `backup.inspect`
reads the whole file and checks it before it answers, writing nothing.
There is no restore command: the app's window restores through its shell,
which restarts the desk, and a server restores with `hotline restore`
while the desk is stopped ([backup.md](backup.md)).

`teammate.tools` is what tools this teammate was given the last time it
started, where they came from, and — for anything absent — why. JSON `null`
when it has never started under a Hotline that keeps a ledger, sent as
`result: null` rather than by omitting the field. The ledger itself is
[sessions.md](sessions.md).

`schedule.create`'s `kind` is `"schedule"` (once) or `"loop"` (every
interval, or at a time of day on chosen days, until cancelled). Times are
milliseconds: `when` is a one-shot's fire, milliseconds since epoch; `every`
is a loop's interval. A loop at a time of day gives `at` instead of `every`,
a 24-hour `HH:MM` on the desk's clock, and `days`, the days it runs (`mon`
to `sun`, or `weekdays` or `daily`; daily when left out). `at` and `days`
are read by the same function as the teammate's `loop` tool, so the wire
refuses what the tool refuses, in the same words. `quiet` defaults to false;
`reminder` makes the job a plain reminder, its prompt posted to the chat
when it fires and no work done. A one-shot carries only `when`; a loop
cannot carry `when`, and carries `every` or `at`, never both. A client that
sends no `at` or `days` is read as before. The job is an event on the room stream;
each firing is a turn on the job's own thread, `{"kind": "job", "key": id}`,
which `thread.prompt` speaks in, `thread.cancel` stops and `thread.close`
cancels. A stopped turn posts no report and its thread says it was stopped;
the job fires again at its next time. The clock that fires it is
[sessions.md](sessions.md#jobs).

The desk's `schedule.create` is an operator instruction and writes
`operatorCreated: true`; callers do not supply that field. These jobs may
run with the teammate's `backgroundWork` off. Agent-created jobs and older
jobs without provenance require that grant. `schedule.list` retains the
operator's room-wide view; the agent tool `list_schedules` can only return
its own jobs.

A command the desk cannot read is `"This desk cannot read that command:
…"`. A seat that may not run one is `"That seat may not run this
command."`, except a phone's answer to a card only the desk answers (a
`human_action` with `deskOnly`), which is `"A new outside source is approved
at your desk. Answer this card there."` A seat that may not subscribe to a
target is `"That seat may not subscribe to that."` Every seat refusal
carries `"code": "forbidden"`.

## Subscriptions

`sub` is a `Target`: `"room"`, `{"tape": "<personaId>"}`,
`{"thread": "<key>"}`, `{"threadId": {"kind", "key"}}`, `{"run": "<runId>"}`,
`{"side": "<sideId>"}`, `{"call": "<callId>"}`, `{"view": "roster"}`,
`{"schedules": "<personaId>"}`, `{"inbox": "<personaId>"}`, or
`{"loops": "<personaId>"}`.

| target | snapshot | then |
| --- | --- | --- |
| `"room"` | the room stream's fold | each room event as it lands |
| `{"tape": id}` | that tape's last 400 lines, or further back to the last thing said when those are all steps | each tape event; `ephemeral` for streaming deltas |
| `{"thread": key}` | that pair's fold | each thread event |
| `{"threadId": {kind, key}}` | that thread's fold, whatever its kind: the teammate's tape for a `dm`, and the stream of that name for a `side`, `pair`, `run`, `call` or `job` | each event; `ephemeral` for streaming deltas |
| `{"side": id}` | that side thread's fold, headed by its `side` marker | each event; `ephemeral` for its streaming deltas |
| `{"call": id}` | the call's `state` event, alone | each call event ([Voice calls](#voice-calls)) |
| `{"view": "roster"}` | every living teammate's row; an archived teammate has none | `event` for a changed row, and for a restored teammate's; `removed` for a tombstone, and for a teammate archived |
| `{"schedules": id}` | that teammate's jobs as `ScheduleEntry`s: name, next run, last post, and `endedAt` for one that has ended | the whole list again as a `snapshot` whenever it changes; `removed` when the teammate is deleted |
| `{"inbox": id}` | that teammate's `InboxView` ([The inbox](#the-inbox)) | the whole view again as a `snapshot` whenever an item it holds or sent changes; `removed` when the teammate is deleted. The phone seat may subscribe |
| `{"loops": id}` | that teammate's `OpenLoop`s, as `loops.list` answers them ([Open loops](#open-loops)) | the whole list again as a `snapshot` whenever it changes, never one loop as an `event`; `removed` when the teammate is deleted. The phone seat may subscribe |

A teammate's conversation is read while the room keeps the teammate, on the
team or archived, as `file.read` is. A tape, a DM's `threadId`, and a side
thread, run, job or call whose link names a teammate the room does not keep
— deleted, moved to another desk, or never there — are refused, on every
seat, and so is a `tape.page` or `thread.page` of any of them, by the same
check; a subscription is refused with `{"id": n, "ok": false, "error": "There is
no teammate <id>.", "code": "unknown_teammate"}`; the lines stay on disk and
in backups. One open when its teammate is deleted ends with `{"sub": n,
"removed": "<personaId>"}`, as the views below do, and frees its id; one
that falls behind is not sent its lines again once the teammate is gone,
nor the window it read again if the delete lands while it reads, and ends
the same way. A line or a streaming word waiting behind the delete is never
sent ahead of `removed`, and nothing follows it. A pair is two teammates' and is not held to either.
A run written before links named its teammate has nobody to check and opens
as before. The voice dispatcher's tape is the desk's and no teammate's, and
the desk and owner seats still open it by that exact name.

An `agent` event on a tape may carry `spoken`, what was said on a call for
it ([Voice calls](#voice-calls)).

A tape opens on its last lines because a busy teammate's runs to thousands
of lines and megabytes; the rest is `tape.page`, a page at a time. A phone is
sent less: every stream's snapshot is its last 200 lines (a tape's reaching
back to the last thing said, as above), then cut to 512 KiB of JSON, newest
kept, with long text shortened, a computer frame made phone-sized or dropped,
a tool's output left out and `mobileTruncated: true` on what was cut. The
room is the exception: its snapshot always carries every live `setting`,
whatever its age, uncut and outside the window and the budget, because the
phone folds its settings from it and a setting left out would read as its
default ([Phone contract](contract/phone.md), R2). A room's `exchange_pair`
records, which the phone never reads, are left out of it. A phone's events are cut the same way as its snapshot, and
so is a page. The same is sent to any
remote socket that declared `lean` ([the phone seat](#the-phone-seat)). Such
a socket may name a smaller window with the subscription,
`{"id": n, "sub": {"tape": "<personaId>"}, "window": 50}`, from 1 to 200; the
desk ignores `window` on any other socket. After stream lag the phone gets
the full 200-line window again, within the same byte budget, rather than its
smaller opening window. Events resume from a fresh broadcast subscription so
older revisions cannot overwrite the recovered state. A companion phone may hold at most
eight subscriptions open at once: a ninth is refused with `"A phone can open
at most eight subscriptions."`

A tape subscription also forwards `StreamDelta`s for that teammate, never
written down:

```json
{"sub": 1, "ephemeral": {"type": "agent_delta", "personaId": "ada", "messageId": "m2", "text": "hel"}}
```

`type` is `agent_delta` or `thought_delta`. A delta for another teammate
is ignored. A tape also carries `computer_pull`
`{type, personaId, layersDone, layersTotal, status: "pulling"|"done"|"failed"}`, how far the teammate's
computer image has downloaded, which the window draws as a ring on the
computer's button; it goes to the desk and owner seats only, never to a phone
or a `lean` socket. A side subscription forwards `side_agent_delta` /
`side_thought_delta` carrying `sideId` instead of `personaId`, for that side
alone; a tape never receives them. A closed delta channel is not recovered: the durable line
carries the characters anyway. A socket that declared `threads2` is sent
`thread_delta` instead of all four ([Threads](#threads)).

A view row that goes away, or the teammate whose conversation a stream is,
deleted:

```json
{"sub": 3, "removed": "<personaId>"}
```

Opening the same subscription id twice is `"Subscription n is already
open."` A subscription whose task has ended — the stream closed, with no
unsubscribe — frees the id, so a client that reuses the number is not
told it is already open for a subscription that will never deliver.
Unsubscribing an id that is not open is `"Subscription n is not
open."`

## Threads

A thread is any conversation the room keeps: the main conversation (`dm`), a
work thread (`side`, the name it is stored and sent under), a thread between
two teammates (`pair`), a voice call (`call`) and a subagent's run (`run`). One
`ThreadId` names any of them, `{kind, key}`: a teammate's id for a `dm`, the
side, run or call id, and the pair key. One on a linked desk also has `desk`,
that desk's id ([Linked desks](#linked-desks)); a thread of this desk's never
does, so it is written as it always was. [threads.md](threads.md) is the
design.

**The subscription's name.** `{"thread": "<key>"}` already meant a pair, and a
phone on an older build still sends it, so it keeps meaning that. A thread of
any kind is a new target, `{"threadId": {"kind": "side", "key": "<id>"}}`: the
contract gains a variant and no existing one changes. `thread` in a command's
params is always a `ThreadId` object, since no old command used the name.

**Negotiation, per connection.** A desk lists `threads2` in its hello
([the phone seat](#the-phone-seat)), and a client that reads the newer shapes
says so with `client.hello {capabilities: ["threads2"]}`. The window's socket
has no hello to read, so `client.hello` answers `{capabilities}` for its seat as
well. The declaration is the socket's, and it is read as each frame is made, so
it reaches subscriptions already open: declare it before subscribing. A socket
that never says it is sent exactly what it was before, and the contract's older
shapes are all still there. The window needs it: a core that rejects the hello or
leaves `threads2` out of its answer is not subscribed to, and the window says it
needs a newer core.

| | without `threads2` | with `threads2` |
| --- | --- | --- |
| a thread's link on its parent's stream and its own | the marker its kind always had: `side`, `subagent`, and `call` | `link`, for every kind, an old marker on disk included (it keeps its id, so it replaces itself) |
| live words | `agent_delta` / `thought_delta` on a tape, `side_agent_delta` / `side_thought_delta` on a side thread, nothing for a run | `thread_delta` on every subscription that has live words: a tape, a side thread, a run |
| pages and snapshots | links as markers | links as `link` |

A `link` is `{kind: "link", id, ts, thread, threadKind, personaId?, title,
state: "live"|"parked"|"closed", end?, outcome?, at?, note?, sessionId?,
backendId?, elapsedMs?, openerId?, openerName?, handoffEnded?, askedIn?,
request?, runKind?}`; `end`
is how a closed thread ended (`person`, `agent`, `idle`, `stopped`, `done`,
`failed`, `cancelled`). `handoffEnded` is `true` on a thread a teammate handed
over once the handoff it serves no longer stands (Stop exchange, a revocation
or an unlink ended it; see [sessions.md](sessions.md)), and absent while it
stands. `askedIn` is the pair key of the question that opened a work thread
while its teammate's main conversation was busy; such a link is on the pair's
stream too, under its id with `@pair` added. `request` is the words a
colleague's handoff or question opened a work thread with, as sent, trimmed and
cut to 4,000 characters (an ellipsis ending one that was cut), for a client
to say what was asked without opening the thread; it is set when such a thread
is opened, kept as the thread goes, and absent on every other thread and on a
link written before it was kept, where `title` is what there is. A `user` or
`agent` line on a pair's stream that is a handoff, or that handoff's result
(id `result:<request>`), carries `handoffThread`, the key of the work thread it
runs in; every other line, an ask's and its answer's among them, has none.
`runKind` is `shell` on a run
that is a command a harness left running, and absent for a subagent.
It is rewritten under the same id as the thread goes. A `thread_delta` is
`{type: "thread_delta", thread, messageId, kind: "text"|"thought", text}`, never
written down. The room broadcasts only that; the older four are what the door
turns it into for a socket that did not declare.

**`ThreadSummary`**, one shape for every kind: `{thread, personaId,
withPersonaId?, withName?, title?, state, end?, opener?, handoffEnded?,
startedAt, updatedAt, working, waiting, preview?, outcome?, runKind?, posted?}`;
`handoffEnded` is what the thread's link records, and so is `runKind`,
`shell` for a run that is a command a harness left running, so a list still
says Command once the roster has let it go. `posted` is a job's thread's
alone, once it has fired: whether its latest firing posted to the chat (its
`lastPost` came at or after the firing's line), so a list can fold a run
that found nothing away as routine. `personaId` is the teammate whose thread it is
(a pair is listed with the first of its two, and `withPersonaId` is the other;
`withName` is what to call the other when it is on a linked desk, in no roster
here, [Linked desks](#linked-desks));
`updatedAt` is the newest line, which is what a client counts unread against;
`working` is a turn running now; `waiting` is a card in it unanswered;
`preview` is the teammate's last words, else the person's last line. A work
thread whose record says live and that the room holds no agent for is listed
`parked`, as the next start would make it.

**Which verb applies to which kind.** A verb a kind has no meaning for is
refused in a sentence, never silently:

| | `dm` | `side` | `pair` | `call` | `run` |
| --- | --- | --- | --- | --- | --- |
| `prompt` | yes | yes | | | |
| `cancel` | the turn | the turn | stops the exchange | | |
| `park`, `close` | | yes | | | |
| `continue` | | yes | resumes the exchange | | |
| `answer` | yes | yes (a permission, or a request) | a permission | | |
| `page`, subscription | yes | yes | yes | yes | yes |

**Seats.** The local desk and an owner may run all of it. A companion phone
may run each verb exactly as it could under the old name, so the rule is by
kind: `thread.prompt` only in a work thread (it speaks to a teammate with
`mobile.prompt`, as before) and, like `side.prompt`, without `attachments`,
since the desk opens an attachment's path itself (a phone's files go by
`mobile.prompt`, from its own uploads), `thread.answer` in anything but a pair (which
raises no card), neither
`thread.cancel` nor `thread.close` on a job (`schedule.cancel` is the desk's), `thread.loop_in` on a work thread only, `thread.page` and `{"threadId": …}`
on anything but a call or the voice dispatcher's tape, and `thread.list` without
calls (a call's preview is what was said). `client.hello` is the desk's, an owner's and a phone's. A refusal is
`forbidden`, as ever. [security.md](security.md) has the table and its tests.

A call is `voice.*`'s, a run's lifetime is its teammate's, and nobody answers a
card in either (the kind's `answer` policy is `Nobody`; the card expires). The
main conversation is never parked or closed: its chapters are its lifecycle.

**The older commands are these handlers under their old names.**
`session.prompt`, `session.cancel`, `session.answer_permission`,
`human.answer` (a DM's `thread.answer`, which also finds a card raised in one of
its work threads), `side.prompt`, `side.cancel`, `side.archive`,
`side.answer_permission` and `tape.page` run
`thread.prompt`, `cancel`, `answer`, `close` and `page` on the matching
`ThreadId`, and answer what they always did. `side.start`, `side.continue`,
`side.list` and `peers.list` answer their own summaries (`SideThreadSummary`,
`PeerThreadSummary`) and are left as they were; `peers.mark_read` is a pair's
read receipts and stays one too. `voice.*` is still the call's control surface.

## The inbox

Teammates reach each other through an inbox each
([design/agent-inbox.md](design/agent-inbox.md); [sessions.md](sessions.md#the-inbox)).
Each item is an `InboxItem`, kept on the receiver's own stream and written
again under its id as it moves:

```json
{"id": "…", "ts": 5, "from": "ada", "fromThread": {"kind": "dm", "key": "ada"},
 "to": "bob", "title": "Q3 numbers", "body": "Are they in?", "wants": "answer",
 "waiting": true, "state": "later", "reason": "after the release",
 "receipts": [{"state": "new", "at": 5}, {"state": "noticed", "at": 9},
              {"state": "later", "at": 12, "reason": "after the release"}],
 "offered": 9, "senderTold": 1}
```

`wants` is `answer`, `work` or `nothing`; `waiting` is present when the
sender has stopped until it is answered. `alsoTo` names, by id, the other
teammates the same `send` made an item for; it is absent on an item sent to
one, and on one kept before it was recorded. `state` is `new`, `noticed` (its
title was put in front of the receiver), `seen` (its words were read),
`taken`, `later` (with `reason`) or `closed` (with `outcome`: `done`,
`noted`, `dropped`, `combined` with `combinedInto`, or `expired`, which only
the desk sets, three days after an item arrived and was left open). `receipts` is every
state it has been in with its time. `replyTo` names the item it answers,
`about` the receiver's thread it is heard in, `work` the work thread taking it
started and `request` the exchange request that work runs as. `held: true`
marks one the person's first-contact card has yet to allow, which its
receiver cannot read (it is not in `open` and not counted), with `files` the
names it carries meanwhile; a no closes it `dropped`. `loopedIn: true` marks
the person's Loop in…. `notice: "expired"` marks Hotline's own notice to a
sender that its item expired (a reply to it; its `from` is the receiver it is
about, and a window names it as from Hotline); only the desk sets it.
`offered`, `senderTold` and `offerAgain` (when a pick-up offers it next) are
the core's own marks of what turns have been told.

`inbox.list` and the `{"inbox": "<personaId>"}` subscription answer the
teammate's `InboxView`: the subscription sends it as its snapshot and again,
whole, whenever an item the teammate holds or sent changes, and `removed`
when the teammate is deleted. Closed and sent are the newest 200 each, and
`newer`, absent when empty, lists the items a newer Hotline saved that this
desk cannot read, held for the teammate or sent by it, as `InboxNewerItem
{id, ts, from, to, title, state}` with the state as written: a client lists
each as a row it cannot open. `inbox.item` reads one item with its replies.
From 0.51 both may carry `names`, absent when empty: what to call each
teammate on a linked desk the items name, by its `deskId/personaId`, as
"Lou on grizzly". An item sent to a teammate on a linked desk is among
`sent`, its `to` that qualified id, with `crossing` while it is open:
`waiting` (kept on this desk, that desk away or not answered yet), `held`
(waiting for the person's card on that desk) or `in`. An item from a
teammate on a linked desk has that qualified id as its `from`. A client that
does not know `names` or `crossing` shows the id, and the item as sent.
The roster row counts the unread (`inbox`). On a thread, an item sent is an
`{kind: "inbox_sent", id, ts, item, to, title}` line on the thread it was
sent from, whose live state is the receiver's; each `update_inbox` is an
`{kind: "inbox_sorted", id, ts, entries, open, unread}` line on the
receiver's main conversation, `entries` being `InboxSortedEntry {item, title,
from, state, reason?, outcome?, into?, answered?}` in the order given. A
client that does not know either kind skips it. A turn of the main
conversation that nobody started is quiet: one the inbox woke while the
teammate was idle, one work coming back began, and the rest of a turn after
it replied and parked for its helpers
([sessions.md](sessions.md#a-quiet-return)). What the agent says in it is
written as `thought` lines with `said: true`, the turn's path, and streams as
`thought` deltas, so it moves no preview and pushes nothing; its one
`post_to_chat` is an ordinary `agent` line, and its `turn` line carries
`quiet: true`. `said` is optional and additive: a client that does not know
it draws those lines as thinking. Once the person's line joins the turn, the
rest of it is a reply as any is.

## Open loops

A teammate's open loops are the unfinished work it carries from one chapter
to the next ([sessions.md](sessions.md#open-loops)), kept on its own stream
([log.md](log.md#open-loops)). Each is an `OpenLoop`:

```json
{"id": "…", "key": "ca-filing", "summary": "File the California annual report",
 "state": "waiting", "source": "chapter", "createdAt": 5, "updatedAt": 9,
 "reviewBy": 1790000000000, "lastChapterId": "…"}
```

`state` is `active`, `waiting`, `stale` (untouched for 14 days, or past its
`reviewBy`), `done` or `archived`; the first three are open. `source` is
`chapter` (a closing note named it) or `outcome` (the teammate's open
`outcome`). `key` is what the thread index names it by. `jobId` names the
scheduled job it tracks, `closedAt` when it became done or archived, and
`updatedAt` when it was last changed by the teammate or the person: aging to
stale leaves it. A field a newer Hotline wrote is kept on round-trip.

`loops.list` and the `{"loops": "<personaId>"}` subscription answer the list
in display order; the subscription sends it again, whole, as a `snapshot`
whenever it changes. `loops.dismiss` archives one.

## Asides

An aside is a short line left in a teammate's context: heard at the start of
its next turn, never a message in the person's chat
([sessions.md](sessions.md#asides)). An inbound source leaves them now; a
colleague left them before the inbox. Each is an `Aside`:

```json
{"id": "…", "ts": 5, "to": "bob", "from": {"inbound": "github"},
 "sourceName": "hotline repo", "text": "PR 12 merged", "level": "note", "heard": 9}
```

`from` is `{"inbound": "<source id>"}` for an inbound source, with
`sourceName`, the source's name when it delivered it, or `{"thread":
ThreadId}`, the thread a colleague said it in before the inbox. `by` is the
teammate whose words it is, absent for an inbound source. `about` is the
recipient's thread it is heard in, absent for its main conversation. `level`
is `note`, `nudge` (it woke the teammate if it was idle) or `person` (a card
was raised for the person too). `heard` is when a turn took it in, absent
until then; `seen` is when the person last read the teammate's notes with it
there (`aside.seen`), absent until then. `loopedIn: true` marks the line a
Loop in… writes on its work thread (`by` is then the thread's teammate, and
the words are Hotline's); it is on that thread only, not the colleague's
asides. `aside.list` reads them, and the roster row counts the unheard
(`asides`) and the unseen (`asidesNew`). The window draws the recipient's
asides into its main conversation from `aside.list`, as quiet lines; they are
never written there.

## Inbound sources

An `InboundSource` is a standing grant the person gives a place outside
Hotline to leave teammates asides (`hotline_room::inbound`; the design is
[thread-awareness.md](design/thread-awareness.md), "Inbound sources"):
`{id, type, name, teammates, maxLevel, filesAllowed?, muted?, rate, secret?,
wakes?, createdAt}`. `type` is `webhook`, `mail`, `github` or `other`, a label
only: no transport delivers through any yet. `teammates` are the ids it may
aside, `maxLevel` the highest level it may use (`note` unless the person
allows more), `rate` how many asides an hour across them, `secret` the name of
a stored secret a transport will use, never a value, and `wakes` the count on
its brake. It is an `inbound` event on the room stream, folded by id, which
only the `inbound.*` commands and a teammate's `propose_inbound` card, on the
person's yes at the desk, write. Its asides carry `{"inbound": "<id>"}` as `from`
([Asides](#asides)).

## The roster view

Nothing logs this. It is a join of the room stream, each teammate's tape,
and the live sessions. Each row is a `RosterEntry`:

```json
{
  "persona": { … },
  "preview": {"from": "me", "text": "morning", "at": 5},
  "latest": 5,
  "activity": "read note.txt",
  "waiting": false,
  "drawing": false,
  "pin": 0,
  "place": 2,
  "session": { "personaId": "…", "state": "thinking", … }
}
```

`preview` is absent for a teammate that has never spoken. `from` is `"me"`
for a user line and `"them"` for an agent line; only those two kinds
count. `latest` is that line's `at`, kept beside it so the window can count
unread without opening every tape. `activity` is the words beside the
teammate's mark: while it works (`starting`, or `thinking` and not
`awaitingSubagents`), the words it last gave `activity` since it read the line
it is answering, else "Getting started" until the agent has given anything
back, "Working on it" while a step is in flight, and "Thinking" otherwise;
while it is not working and helpers of its own are running, the words it last
gave `activity` in the turn, else "1 helper working" or "N helpers working".
Absent, not null, otherwise. It never names a tool or a command. `waiting` is true while a card on the tape waits on the
person — a permission with no decision, or a `request_human` or passkey card
still pending — so a phone can say who needs the person from one roster; it is
always written, so `false` is told apart from a desk that predates it.
`drawing` is true while `avatar.generate` draws the teammate's picture. `pin` is the teammate's 0-based slot among the desk's pinned
teammates, absent when it is not pinned; the affected rows are sent again when
the `pinnedTeammates` setting changes. `place` is the teammate's 0-based place
in the desk's order (`teamOrder`), absent when the desk has not placed it; the
rows whose place moved are sent again when that setting changes. `lead` is `true` on the desk's lead and
absent on every other row, so a client that predates it reads the row as
before; the rows that lost and gained it are sent again when `teamLead`
changes. `session` is a `SessionInfo` (`state` is `idle`, `starting`,
`ready`, `thinking`, `error`, or `stopped`; `backendId`, the agent a live
session runs on, absent while none is up). A session still up on the agent
a teammate is moving from is drawn at rest on the agent its record names:
that agent's models, modes and settings, its `state` kept. While a turn is `thinking`,
`awaitingSubagents: true` says it is open only for subagents it started and
reads as done: the reply is in the conversation and the composer takes a line
as it does between turns, with the mark at rest beside what the teammate last
said it is on (see [sessions.md](sessions.md#a-turn-left-open-for-its-subagents)).
`subagents` lists the runs still going, oldest first, `{runId, title,
startedAt, kind?, lastStep?, steps?, command?, model?, stoppable?}`: `kind` is `shell` for a
command a harness left running (with its `command`) and absent for a
subagent; `lastStep` is what the run did last, its latest step as a glance
says it ("Read Dock.tsx") or the first clause of its latest words in quotes,
and `steps` how many steps it has taken, each absent until there is one;
`model` is the model a run of Hotline's own works on, and `stoppable` says
`thread.cancel` can stop it, both absent for a harness's subagent. The
row is sent again as each of them changes, so a client never asks. `sides` lists the work
threads live, `{sideId, title, startedAt, working}`, oldest first, and
`workingJobs` the ids of the jobs with a turn running, which is when a job
can be stopped; each is absent when there are none. A pair, a conversation
two teammates had before the inbox, is kept to read and never live, so no
row carries one. `asides` is how many
asides the teammate has been left that no turn of its has heard yet, absent
when none, and `asidesNew` how many of them the person has not seen among its
notes; the row is sent again when one is left, heard or seen. `inbox` is how
many open items in its inbox the teammate has not read, absent when none,
sent again whenever an item it holds or sent moves. A phone that declared `lean` is sent each row
without a Hotline Agent session's model list (it has `models.list`), slash
commands or checkpoints, and with the preview cut to 280 characters. A persona tombstone on the
room stream emits `removed` rather than a row. A session that reports
itself after its teammate was deleted is not put back. If the view falls
behind on the room stream it reloads every row; lagged session-info refreshes
every row from current session state. Tape projections consume the tape
broadcast, reseeding from disk only on opening or after tape lag.

A client declaring `rosterOptions` in `client.hello` receives complete
catalogs in each snapshot and the first row for a new teammate. Subsequent
rows omit `session.models` and/or `session.slashCommands` when unchanged.
Omission means retain that list from this subscription's previous row; an
empty array means clear it. All other fields still replace the previous row.
Reset the retained lists on a snapshot, and discard them on `removed` or
unsubscribe. A client without this declaration receives full rows as before.
The window folds these two fields in its wire layer, separately per
subscription and desk, before delivering a `RosterEntry`.

## The schedules view

A teammate's scheduled jobs and loops, for a client that may read them but
not the room stream they are kept on, which also carries every setting and
grant. It is how a paired phone reads schedules; the desk may open it too.

`{"id": n, "sub": {"schedules": "<personaId>"}}` is answered `{"id": n,
"ok": true}` and then `{"sub": n, "snapshot": [ScheduleEntry…]}`, soonest
first. Every later frame is the whole list again, as another `snapshot`,
sent only when the list changed. A client replaces what it holds with each
one; there are no deltas to apply, so a new job, a cancellation, a one-shot
that fired and a loop whose next run moved cannot leave a stale or doubled
entry behind. Another teammate's jobs never appear and never cause a frame.

A `ScheduleEntry`:

```json
{"id": "…", "personaId": "…", "kind": "loop", "prompt": "Sweep the inbox",
 "every": 3600000, "nextAt": 1790000000000, "quiet": true}
```

`kind` is `schedule` (once) or `loop`. `when` is a one-shot's original time
and `every` a loop's interval; `nextAt` is when the desk next means to wake
the teammate for the job. Times are milliseconds since the Unix epoch and
intervals are milliseconds. `nextAt` is a plan, not a promise: a desk that
is closed or asleep fires a missed job once when it can, a fire that could
not start tries again a minute later, and a loop counts its next interval
from when a run ends. `quiet` is present and true when the job was asked to
say nothing in the chat unless it finds something worth saying. `awaiting`
is present while the job's last run waits on a colleague's reply to what it
sent, naming them as a list says it (`["Huck"]`). `fromItem` is the inbox
item whose quiet turn made the job, on one a teammate made in a turn one
item woke. There is no paused or
failed state: a job is listed until its last run is over or it is
cancelled. Who made a job is not part of the entry.

The view is read before the subscription is acknowledged, so a list that
cannot be told is a refusal and never `ok` followed by `[]`:

- a teammate the room does not hold: `{"id": n, "ok": false, "error":
  "There is no teammate <id>.", "code": "unknown_teammate"}`;
- a room stream that cannot be read: `"code": "unreadable"`;
- a seat that may not open it: `"code": "forbidden"`.

After it opens, a teammate deleted ends the view with `{"sub": n,
"removed": "<personaId>"}`, and a room that can no longer be read ends it
with `{"sub": n, "error": "…", "code": "unreadable"}`. Either way the id is
free again. A view that falls behind on the room stream reads the list
again. Reconnecting is the refresh: a new subscription's snapshot is the
list as it is now, including what changed while the client was away.

What a client can tell apart, and where each comes from:

| state | comes from |
| --- | --- |
| a list, possibly empty | the response: `ok`, then a `snapshot` (`[]` is "nothing scheduled") |
| loading, not yet known | the client: the subscription is sent and no snapshot has arrived |
| offline, or stale | the transport: the socket closed, or the view ended with `unreadable`; what the client holds is the last list it was sent, and a new subscription replaces it |
| an older desktop | the hello: `capabilities` does not list `schedules` (see [the phone seat](#the-phone-seat)) |
| not allowed | the response: `forbidden`; or the transport, for a phone whose pairing was revoked, whose socket is closed and whose handshake is refused |
| no such teammate | the response: `unknown_teammate`, or `removed` on an open view |
| the desk could not read it | the response: `unreadable` |

## The seat

A seat is what a socket may do: a set, not a routing table. A remote socket's
seat comes from the device grant authenticated by Noise. The local desk and paired owner seats
may run every command but the `federation.*` ones, which only a linked desk
sends, and subscribe to every target. This includes existing phone owners;
companion grants retain the smaller set below. There are four seats in all:
the desk, an owner, a companion phone, and a linked desk's link seat, which is
never seated on this wire and may run only `ping` and `federation.*`
([Linked desks](#linked-desks)). "The desk, owner and phone seats" is every
seat a socket here can hold.

### The phone seat

A paired companion's socket is the phone seat: a smaller fixed set of commands
(`Seat::permits` in `crates/hotline-core/src/wire/seat.rs` lists them) and
these subscriptions: a tape, a pair's `{"thread": key}`, a subagent's
`{"run": id}`, a work thread's `{"side": id}`, any thread but a call by
`{"threadId": …}`, the roster, a teammate's schedules, inbox and open loops.
It never opens the
room stream, a call or the voice dispatcher's tape (under any spelling: a tape
it opens is named as a teammate's id could be, and the dispatcher's is
checked without case), it holds at most eight
subscriptions at once, and it can neither make, cancel nor quiet a job. It reads a file a teammate sent with
`file.read` and a teammate's picture with `avatar.read`, because the file is part of the conversation it already
reads. It may add a teammate through `mobile.persona_create`, a narrow
create confined in core rather than by what the phone's form leaves out,
and read `backends.list` to know which harness to offer; the full
`persona.create` — reach, path and computer included — is still refused.
It may rename a teammate or change its goal through `mobile.persona_update`,
and remove one with `persona.delete` or archive one with `persona.archive`
(`persona.restore` is refused: an owner's phone lists and restores the
archived with `desks.archive`, a companion lists none); `persona.update`, which can reach a
teammate's grants, is refused. It may set a teammate's model, and its effort
but no other config (`session.set_config`); moving a teammate to another
agent (`session.set_backend`) is refused, with "Change which agent a teammate
runs on at your desk or on the owner phone." It reads `backends.list` with each
private reason replaced ([Commands](#commands)), and `computer.status` without
the `viewer` address, which carries the computer's bearer and is left out for
every paired device.
Anything else is refused with `"code": "forbidden"`.

The phone's socket opens with a hello before any answer:

```json
{"type": "hello", "protocolVersion": 2, "desktopId": "…", "mode": "team",
 "capabilities": ["personaCreate", "personaEdit", "schedules", "threads", "runs", "threads2",
                  "lean", "thumbnails", "turnRetry", "asides", "personaArchive"]}
```

`capabilities` names the optional features this desk supports, so a phone
asks only for what the desk it reached understands. `personaCreate` is
`mobile.persona_create`; `personaEdit` is `mobile.persona_update` and
`persona.delete`; `personaArchive` is `persona.archive`; `turnRetry` is `session.retry`, so a phone offers Try
again on a failed turn only where the desk can run it; `asides` is
`aside.list` and the roster's `asides` ([Asides](#asides)); `schedules` is the schedules view; `threads` is
reading a thread between two teammates the way a tape is read; `threads2` is
the `thread.*` commands, `{"threadId": …}`, and, once the phone says it reads
them with `client.hello`, `link` events and `thread_delta` ([Threads](#threads));
`rosterOptions` is omission of unchanged roster catalogs for a client that
declares it ([The roster view](#the-roster-view));
`lean` is phone-sized frames for a phone that names it in `client.hello`,
whatever its role: snapshots, events, pages and roster rows cut as a
companion's are, a subscription `window` ([Subscriptions](#subscriptions)),
and a link taken as dead after 90 seconds in which the phone said nothing, so
a lean phone pings; `thumbnails` is `size` on `file.read` and `avatar.read`.
An owner's hello adds `agentSwitch` (`session.set_backend`, and the agents
in the picker), `personaAccess` (`mobile.persona_access`),
`personaComputer` (`mobile.persona_computer`) and `browserDrive`
(`browser.take_over`, `browser.hand_back`, `browser.input`, `browser.step`
and `browser.go`), and, when the desk can take
calls, the voice capabilities ([Voice calls](#voice-calls)). The person's
phone gets `agentSignIn` (`backend.auth.*`) from a desk that takes a sign-in
from elsewhere, which one on Windows does not. The desk's own
window, the person's phone and a desktop of the Space opening the desk as
owner get `deskAsks` and, from this version, `deskWork`: the setting
"Teammates on other desks can work here", the cards of teammates on other
desks asking to work on this one, and its Recent activity, all in
[Teammates on other desks](#teammates-on-other-desks). An owner's and a
companion's hello add `browserStream` where the desk's browser is a live
screen (a server whose helper streams its pages): a teammate's browser opens
at `/v2/browser/{personaId}/ws` in the computer viewer's protocol, which only
the owner may drive ([Browser screens](#browser-screens)); without it a seat
watches and drives by `browser.snapshot` and `browser.input`, which every
desk still answers. `client.hello`
answers the same list for its seat. A desk from
before one of these sends it absent, and a phone reads that as "not on this
desk", never as "nothing there"; asked anyway, such a desk refuses the
command as forbidden or the subscription as one it cannot read.

`endpoints` lists every address the desk answers on, this computer's own
first. When one of them is public — the person's tunnel or proxy, or a served
desk's only address — `publicEndpoint` names it, for any seat, so a phone can
tell it from a VPN or LAN address; it is absent when there is none. The owner
phone's hello also carries `deskKind` (`"desktop"` or `"server"`),
`version`, the Hotline version, and `serves`, what the desk runs
(`["agents"]` on a desktop, `["agents","relay"]` or `["agents"]` on a server;
ADR 0006); a companion's does not. All are absent from an older desk. A
relay-only server has no hello: it has no wire.

Every seat's hello from 0.53 on carries `generation`, `54`, the desk's wire
generation (task-606, version floor; 53 was the first 0.53 betas, before a
Space kept its settings, and is under the floor now). A desk or window on 0.53 opens no
desk-to-desk connection with a desk whose hello says none or less: it closes
the socket, lists the desk as `outdated`, answers its commands "Update that
desk first." and dials it again only on the slow schedule. A window or phone
older than 0.53 reads past the field. The desk seat's and an owner's hello
add `deskLinks` (the `desks.*` link controls), and the desk seat's and a
desktop owner's add `deskInvitations` (desktop and desk invitations,
`remote.confirm`, `desks.link_with`); an owner grant from before kinds keeps
every command it had in 0.52 and says no `deskInvitations`, as it is refused
those ("Desk only, or pair again."), unless the desk's Space lists its key as
a phone's: then it is seated as a phone owner. Where the desk keeps a member list for
its Space, a desktop owner's and a phone owner's hello add `spaceMembers`
(`spaces.members`) and `spaceMembersPush` (the `ViewName::SpaceMembers`
subscription, also advertised to `Seat::Desk`); a phone owner's adds
`spaceLeave` (`spaces.leave_phone`) at a desktop of that list; and the same
seats add
`spaceSettings` while the desk is in a Space's member list:
`settings.update` and `spaces.rename` there change the settings the Space
keeps (`SpaceSetting`) for every desk of the Space. A seat from another
device has it only while the Space holds its device as the person's own
phone or one of its desktops, checked at the hello and at `client.hello`,
the rule `deskWork`, `deskTags` and `deskAsks` follow. A desk that does
not say it keeps them as its own. A companion's never does,
and a desk with no list says
none and answers `null`. The desk's own seat asks without it. The desk seat's hello on a desktop app adds
`deskDiscovery` (`desks.discover`, `desks.link_found`, `desks.link_settle`);
no other seat's, and no served desk's, says it.

### Pushes

A phone that registered a token with `mobile.push_register` hears each
turn's reply and every card that waits on the person as an Expo push
(`crates/hotline-core/src/push.rs`). A turn is one push however many
bubbles it took: its last reply, sent once the turn is over, so a turn held
open for its helpers is heard once, at its end, and not at each wait (see
[sessions.md](sessions.md#a-turn-left-open-for-its-subagents)). A card goes
the moment it is asked. Nothing goes while the desk's
window says the person is at it (`desk.looking`, below). Every push is `mutableContent`, so the
phone's notification service may rewrite it as the teammate's own message.
`data` always names `desktopId` and `personaId`. A card raised in one of the
teammate's other threads (a work thread, a pair, a job) also names it as
`data.thread`, `{kind, key}`, so a tap opens that thread rather than the
conversation; one in a side thread names it as `data.sideId` too, and is
answered with `side.answer_permission`, not the teammate's. A card that waits on the
person also names its kind as `categoryId` and its request as
`data.requestId`, which is the id the answer names:

| `categoryId` | `data.requestId` is | Answered with |
|---|---|---|
| `permission` | the request's `requestId` | `session.answer_permission`, or `side.answer_permission` when `data.sideId` is present, with an `optionId` from `data.options` (`[{optionId, kind}]`) |
| `human_action` | the card's `actionId` | `human.answer` |
| `passkey_ask` | the ask's `askId` | `secrets.passkey.answer` |
| `cookie_ask` | the card's `id` | `computer.cookies.answer`, or `secrets.capture.answer` for Sign In |

The answer goes over the phone seat like any other, so an answer from the
notification lands on the tape exactly as one from the conversation.

The window sends `desk.looking {looking: true}` while it has the focus,
is showing and has been used lately, again every thirty seconds at most
while that lasts, and `{looking: false}` on a blur or when it is hidden.
The room holds one `true` for two minutes, so a window left focused on an
empty desk lets the phone hear again. An owner or local desk may send it;
a companion cannot. An open phone already has every tape live, and its own handler
hides the banner for the conversation on its screen.

## The token gate

The handshake is `GET /ws?token=<token>`. Any other path is 404 (`"This
door serves the room's wire only."`). A token that does not match is 401
(`"unauthorized"`). Comparison is constant-time on the bytes; a
different-length token is refused without leaking how much matched.

The shell generates a 32-byte hex token per launch and injects it as
`window.__hotlineDesk.token`. The harness in `crates/hotline-core/tests/desk.rs`
uses a token of its own. There is no other way through the door.

The streams these subscriptions read are [log.md](log.md). What a session
does with a command is [sessions.md](sessions.md). How to run the room is
[development.md](development.md).

## Sealed channel v2

BRO-114's desk/phone interoperability contract. The Rust responder and
fixed-key vectors implement this protocol; Swift uses the same vectors.

- Pattern: `Noise_IK_25519_ChaChaPoly_SHA256`; prologue is the ASCII bytes
  `hotline/2`. The desk static X25519 private key lives in its SecretStore,
  independently of TLS certificates. Each phone holds its own device key.
- Session path: `<public-url>/v2`. Pairing path: `<public-url>/v2/pair`.
  Both are WebSockets over TLS. The pairing path returns 404 unless an
  explicit two-minute pairing window is open. Neither desktop nor served
  listeners expose a PAKE or legacy bearer route.
- Each handshake message is one binary WebSocket message. Message 1 is the
  initiator's `(e, es, s, ss)`; message 2 the responder's `(e, ee, se)`.
  Successful room session payloads are empty. Viewer payloads bind the target as
  described below. For pairing, message 1 carries UTF-8 JSON
  `{"secret":"<b64url>","name":"<device name>"}` and message 2 carries
  `{"role":"owner"|"companion"|"relay","deskName":"…","deskId":"…","serves":[…]}`,
  where `serves` names what the desk runs (`agents`, `relay`). The desk closes after
  message 2. Grant creation and single-use secret consumption are atomic;
  scanning one QR with two devices yields only one grant. A desktop pairing
  only to use a served desk's relay adds `"purpose":"relay"` to the claim, and
  only for a relay invitation (`r=relay`, ADR 0006). A relay invitation answers
  any other claim `{"refused":"relay"}`, and an owner or companion invitation
  answers a relay claim `{"refused":"device"}`; either makes no grant and
  leaves the invitation open.
- No wire hello or banner precedes authentication. After successfully reading
  Noise message 1 and validating the room/viewer binding, an unknown or revoked
  session key receives message 2 with `{"error":"device_not_authorized"}` and
  the socket closes. The client may report revoked only after verifying that
  message under the pinned desk identity. A known key whose role does not open
  the path (a relay grant at `/v2`, `/v2/computer/…` or `/v2/link`) receives
  `{"error":"role_not_permitted"}` instead, which is not a revocation. Invalid first messages close silently.
  Pending connection limits apply per TCP peer IP, with a separate global
  pending cap, absolute authentication deadline and byte cap. Authenticated
  sessions have independent limits keyed by the proven device identity.
- Each transport message is one binary WebSocket message, at most 65535
  bytes including the Noise authentication tag. Plaintext is `[flag u8]
  [chunk]`; flag 0 continues the current frame and flag 1 ends it. Chunks
  concatenate to exactly one existing UTF-8 JSON wire frame. Reassembly is
  bounded independently of the per-message cap. Text WebSocket messages
  are forbidden. The authenticated hello has `protocolVersion: 2`.
- QR: `hotline://pair?v=2&k=<desk static public key>&u=<desk URL>&s=<secret>`.
  `k` and `s` are 32-byte values encoded base64url without padding; `u` is
  URL-encoded. The QR also carries `r` (role), `e` (expiry in Unix milliseconds)
  and `n` (desk name), and, when set, `x` (the Public address) and `a` (the
  desk's relay address). `u` is always this computer's first own address, so
  a phone pairs on the network it stands in; it tries `x`, then `a`, only
  when `u` does not answer, and a phone that knows neither ignores them.
  `x` is the address the hello later names `publicEndpoint`; both read the one
  Public address, and `x` is left out only when it is `u` itself, as on a
  served desk. Desktop links use `hotline://pair?p=<base64url JSON>`;
  [serve.md](serve.md) defines the versioned JSON fields and CLI outputs.
  No bearer token travels in v2 requests or transport.
- The phone validates publicly trusted certificates normally and allows
  self-signed TLS for this pinned Noise desk identity. Identity trust is
  the Noise key, not the certificate. A wrong key fails even with a valid
  certificate; rotating certificates does not revoke v2 grants. Old
  pinned-certificate grants cannot authenticate; the phone must re-pair
  through the sealed QR or link.
- Grants record the device public key and explicit `owner`, `companion` or
  `relay` role. Missing legacy roles migrate to owner; an empty grant set never
  bootstraps an owner. Companion retains the existing phone allowlist;
  owner has the same command and subscription set as the local desk. A relay
  grant has no seat: it may only stand in on the desk's relay and accept its
  visits. `remote.devices` lists every role.
- Fixed-key interoperability vectors are at
  `crates/hotline-core/tests/fixtures/noise_v2.json`: desk/device static keys,
  both ephemerals, and expected handshake and first transport bytes.

### A relay, as the phone reads it

A phone never pairs with a server that runs only a relay (`hotline serve
--capabilities relay`, ADR 0006); it only dials a desk through one. The
server already says so wherever a phone looks, and hotline-mobile shows it:

- **The QR.** A relay invitation carries `r=relay`, and on a relay-only
  server `hotline pair` makes no other. A phone that reads `r=relay` claims
  nothing; before dialing it says *"This is a relay. Pair your desk with it,
  then link the desk."* and stops there. A desktop link says the same as
  `"role":"relay"` in its JSON.
- **The claim.** A phone that does not read `r` claims as it always has,
  with no `purpose`. The server answers message 2 with `{"refused":"relay"}`:
  no grant is made and the window stays open for the desktop it was for. The
  phone shows the same sentence as for the QR and keeps no desk.
  `{"refused":"device"}` is the opposite case and never reaches a phone,
  which never sends `purpose`. Both are proved through `hotline pair` in
  `crates/hotline-cli/tests/pair.rs`.
- **`serves`.** The pair answer and the owner's hello name what the desk
  runs (`agents`, `relay`). A phone acts on `agents` and only reads
  `relay`; a desk without `serves` is an older one and runs agents.
- **`role_not_permitted`.** A key whose grant on this server is a relay
  grant is answered
  `{"error":"role_not_permitted"}` at `/v2`. It is not a revocation: the
  phone does not forget the desk's other pairings or report the key revoked.
- **`remote.devices`.** A server that runs agents and a relay lists its
  relay grants beside the phones, as `"role":"relay"`. The phone decodes a
  role it does not know, and this one, as a row it can show and revoke but
  not act on; an unknown role never fails the list.

A desk reached through a relay sends exactly what it sends on its own
address: the same hello, `publicEndpoint` and `serves`, so the phone shows
it as reachable anywhere as before.

Computer-viewer transport uses `<public-url>/v2/computer/{personaId}/ws`.
Noise message 1 carries UTF-8 JSON
`{"purpose":"computer","personaId":"<id>"}`; the desk requires an exact match
with the HTTP target before opening the upstream viewer. Missing, extra or
mismatched fields are refused. A TLS proxy cannot redirect authenticated
controls to a different computer by changing the path. A successful message 2
is empty; rejected device keys receive the authenticated refusal above.
There is no viewer hello. Transport plaintexts are JSON envelopes:
`{"type":"text","data":"…"}` or
`{"type":"binary","data":"<standard padded base64>"}`. Inputs accept text
only. The desk resolves the upstream from its own running computer status;
the viewer address and bearer never leave the desk.

### Browser screens

A teammate's desk browser on a desk whose hello says `browserStream` opens at
`<public-url>/v2/browser/{personaId}/ws`, as a computer's viewer does: Noise
message 1 carries `{"purpose":"browser","personaId":"<id>"}`, bound to the
path exactly as the computer's is (a computer's binding never opens the
browser, nor the reverse), and the plaintexts are the same envelopes. The
door admits the owner and a companion; through a relay the visitor path is
`/relay/{deskId}/v2/browser/{personaId}/ws`.

It speaks the computer viewer's protocol, so a viewer that draws a
computer draws the browser. Down: binary frames, a 12-byte header of
little-endian u16s (x, y, width, height, screen width, screen height) and a
PNG of that rectangle, only for what changed, the whole page first and again
whenever the page's size changes; and JSON text: `state` (below), `pointer`
`{x, y}` (where the person's pointer went, which frames never draw),
`paste` `{ok}`, `error` `{error, driving}` and `pong` `{id}`. Up, JSON text:
`ping` `{id}`; `control` `{take}`; `move` `{x, y}`; `button` `{b, down}`
(1 left, 2 middle, 3 right); `wheel` `{dx?, dy?}` (one notch, -1 or 1);
`key` `{key, down}` (`KeyboardEvent.key`: a character, any, or a named key;
a modifier is a key of its own); `paste` `{text}` (at most 1 MiB, no NUL).
Nothing is answered with a picture, so input never waits on one. A message
outside these is answered `error` and goes nowhere.

`control` `{take: true}` is the browser's Take control (`browser.take_over`),
for the owner only: a companion is answered `error` and watches. The seat
that took it drives: its input reaches the page while the session's
`browser.phase` is `person`; handed back from anywhere else, it watches
again within a second. `{take: false}` is Give it back. A seat that
drove and closed hands the browser back ten seconds later unless a seat of
the person's took control again meanwhile (a viewer that reconnects sends
`control` again). `state` is said at once and whenever it changes:
`{holder, driving, running, completed, failed, browser}`, where `holder` is
`you` (this seat drives), `person` (the person has it elsewhere), `agent`
(the teammate drives) or `none`, the job counts are 0, and `browser` is
`{phase, url, title, needs}` or null. The address, Back, Forward, Reload and
Visit anyway stay the wire's `browser.go`, `browser.step` and
`browser.visit_anyway`. A teammate with no page is answered `error` and the
socket closes.

The frames come no faster than the viewer takes them: each is read and
encoded when the viewer's link has taken the one before, and covers
everything that changed since, so a slow link is sent fewer, larger
pictures rather than a queue of old ones.

Remote controls require an owner or local desk seat, used by the window and CLI:

| cmd | params | result |
| --- | --- | --- |
| `remote.status` | `{}` | `RemoteStatus`. |
| `remote.configure` | `{enabled, host}` | `RemoteStatus`; a served address cannot change |
| `remote.devices` | `{}` | `RemoteDevice[]` with roles and public keys, never secrets; asked by a phone, its own grant has `current: true` |
| `remote.revoke` | `{deviceId}` | `RemoteStatus` after immediate revocation |
| `remote.public_url` | `{url?}` | `RemoteStatus`; keeps an https origin for a tunnel or proxy, or clears it with none or blank; a served desk refuses |
| `remote.pairing` | `{role?, kind?}` | `SealedPairing` with id, QR, URI and expiry; owner by default. Opened with no `kind` by any seat but the desk's own, an owner's or companion's invitation is a phone's (`kind: "phone"`, on its link and its grant); only the desk's own seat makes one with no kind, the one a window from before 0.53 claims |
| `remote.pairing` | `{id}` | paired device, or explicit JSON `null` while waiting |
| `remote.pairing` | `{id, cancel: true}` | ends only the matching invitation; `null` unless a Space phone already claimed it, then the paired device |
| `spaces.pair_phone` | `{id, deskId, members: [{deskId, url}]}` | `SealedPairing` for an owner phone in this Space (see Spaces below) |
| `remote.confirm` | `{id, yes, code?, joinSpace?}` | Only the local desktop may request `joinSpace` on a found claim. The default is false.  none; the person's answer to who claimed the desktop or desk invitation `id`, whose poll answers `PairingClaim` (`name`, `kind`, and `code` for a pasted claim). A claim from a desk that found this one on the network says `found: true` and never its `code`: yes needs `code`, the six digits that desk shows, typed here and compared without spaces; without it nothing is spent, and a wrong one deletes the claim at the one try ("That code doesn't match") |
| `remote.relays` | `{}` | `PairedRelay[]`: the servers this desktop is paired with only as a relay, each with the `serves` it last said; `remote.relay` chooses one as it does a desk |
| `remote.relay` | `{deskId?, linksRelayOnly?}` | `RemoteStatus`; stands in on the named paired relay so visitors reach this desk through it, kept and used whenever Remote is on. `linksRelayOnly: true` requires a relay and only accepts teammate links through it, disabling outbound link dials. Omit to preserve policy, false for automatic. Only the desk or a paired desktop owner can send `linksRelayOnly` or change the relay while forced. Return to automatic before clearing `deskId` |

The socket creating a sealed invitation owns its disconnect cleanup. A new
invitation replaces the previous one; disconnecting an old socket cannot
cancel the replacement. The CLI keeps its socket open until success,
cancellation or expiry. An owner may invoke these controls; a companion may not.
Both listeners mount only v2 pairing, room and computer routes. A stored
device without a public key stays listed and revocable, but cannot
authenticate or receive push notifications. The window labels it as needing
a re-pair. These inactive records do not consume the 16 sealed-device slots.
There is no typed short-code flow.

Pending connections have their own budget: 16 total and 4 per TCP peer IP.
When that budget fills, the oldest pending connection in the exhausted budget
is cancelled and fully released before its replacement starts TLS. Each new
pending connection gets a one-second grace period before it can be evicted,
so incoming bursts cannot immediately cancel every handshake. A single
five-second deadline runs from TCP acceptance through TLS, HTTP, the WebSocket
upgrade and Noise authentication; HTTP keepalive requests cannot reset it.
IPv4-mapped IPv6 addresses share the IPv4 budget. Forwarding headers do not
change admission: the listener does not trust `X-Forwarded-For` or
`CF-Connecting-IP`.

After authentication, room and viewer connections share a separate budget of
16 total and 4 per device, independent of its IP address. An authenticated
connection is never evicted to admit anonymous traffic. The listener allocates
at most 32 connection states plus one accepted socket waiting for an evicted
connection to finish; the OS listen backlog is separate. A device at its limit,
or a full authenticated budget, closes a new upgrade without an application
hello. Clients use their normal reconnect backoff.

The first Noise message is limited to 4096 bytes and WebSocket records to
65535. Reassembly is capped at 32 MiB; the owner wire permits 32 MiB frames,
while companions retain the 1 MiB output frame limit. Both use a bounded
256-frame outbox. Pending roster rows for the same subscription and teammate
coalesce, preserving omitted catalogs without crossing a required frame.
A full queue evicts older tool updates or live deltas to admit newer frames;
if none can be evicted, incoming tool updates and deltas are dropped, while
a required frame closes the socket. Tool history remains in the log; chat,
cards, snapshots and command replies are never silently dropped.
A frame the peer has not taken within 60 seconds
also closes the socket, on every seat, so a phone that left the network
without closing is dropped even when it is quiet and never named `lean`.
Only a seat that exceeds the write deadline selects zero TCP linger before
dropping its transport, discarding pending writes and resetting the connection.
Ordinary WebSocket and HTTP closes retain normal drain-on-close behavior. A complete WebSocket close handshake still closes
at the application layer; unfinished replies are not guaranteed delivery.
These limits never widen a seat or fall back to plaintext.
Rotation prevents a fixed set of anonymous connections from holding all
reconnect slots, but cannot guarantee availability under sustained connection
floods or a proxy that refuses traffic. Public deployments still need edge
traffic controls.

## Spaces

`spaces.move {action}` requires the `teammateMove` capability. An owner
asks the source for `review` with a destination desk ID, explicit teammate
IDs and a schedule decision. Verify the destination and both admissions
before sending the plan to the destination for `approve`. Give the source
that exact plan and the returned permit in `start`. Read `status` on both
desks after a disconnect. Before retirement, `cancel` the staged transfer
and review again. After retirement, `resume` only the original transfer,
renewing approval on the destination if it still has a staged copy.
A receipt conveys no authority to connect to a new address or resend work.

`spaces.status {}` returns `null` for an ungrouped desk, otherwise
`{id, name}`; on a desk in a Space's member list, `name` is the Space's,
as its list holds it. A phone can read it. `spaces.rename {name}` creates or
renames the desk's Space and returns it; the desk-only gate applies. On a
desk in a member list the new name is a change to the setting `name`
(`SpaceSetting`), signed, sent on and taken by every desk of the Space,
with `settings.update`'s refusals for a seat the Space does not hold. Neither
command takes a caller-specified ID. Treat a missing or unsupported answer
as an independent desk, not evidence of common membership.

`spaces.leave {id}` is desk-only. It requires the current Space ID and no
remaining desk links (even pending ones). It returns `null` and leaves the
desk ungrouped. Local teammates, history and owner pairings stay intact.
Unlinking alone does not leave the Space.

For one phone scan, the local window calls `spaces.pair_phone` with the
Space ID, `deskId: "local"`, and `members: []`. Any `members` sent by older
windows are accepted and ignored. The QR remains a single v2 phone invitation.
Only the sealed claim response adds `spacePhone: {id, members: [], root: true}`
(plus `enrollment` when the desk holds a member list). The phone learns the
other desks from the signed member list. Older apps ignore the extra field and
pair only the scanned desk. Use `remote.pairing` for a single desk.

The Beta 3 `spaces.sync_phone` / `spaces.admit_phone` fan-out commands and
`spacePhoneSync` / `spacePhoneAdmission` capabilities have been removed.

A link must agree on a Space inside the sealed connection before the first
roster. The dialler sends `{space: Space | null}` and the listener replies
in kind. If both are null the lower desk ID chooses and sends `{created:
Space}`. Otherwise the established ID wins; different IDs fail. Both send
`{joined: id}` and check the other's answer. Only then can a link bind the
Space and peer key locally. For owner links, `expected` is the pair of
Space IDs the person approved (`local` and `peer`, each explicitly null
for an ungrouped desk). Each end checks its own membership. A stale
approval cannot authorize switching into another Space. A key-authenticated
unlink may still end a paused link before agreement.

### The member list

A Space of more than one desk keeps a member list (0.53.0-beta.4): signed
records every desk of the Space holds. `docs/security.md` (A Space's member
list) says what it grants and how it is enforced; this is its wire.

A record (`SpaceMemberRecord`) is `{v: 1, space, type, subject, signer,
seq, ts, ext, sig}`. `type` is `desk`, `device`, `remove` or `setting`.
`subject` is `{id, key, signKey?, name?, reach?, kind?}`: `key` is the
member's Noise static key in canonical base64url, `signKey` a desk's
Ed25519 key, `kind` one of `desktop`, `server`, `phone`. `signer` is the
signing desk's id, `ts` milliseconds and shown only. `ext` holds the rest
that is signed: `signerKey`, `nonce`, and on every record but the root
itself `root` and `signerAdmission` (the id of the signer's own admission); on an admission `after`, the ids of every
removal of that key; on a removal `keeps`, the ids of the removed desk's
records that still hold; on a setting `on`. A setting's `subject.id` is
`comms` and nothing else. `sig` is the signer's Ed25519 signature over the
record's canonical JSON without `sig`, under the tag
`hotline-space-record-v1`: sorted keys, no whitespace, integers only,
nothing null. A record's id is the SHA-256 of those bytes; it is not a
field of the record as stored or sent between desks. A record is at most
8,192 signed bytes.

| cmd | params | result |
| --- | --- | --- |
| `spaces.members` | `{}` | `SpaceMembersAnswer` `{space, desks, joining?, devices, log, comms, records, retired?, snapshot?}`, or `null` on a desk with no member list. `snapshot` is the compact signed `SpaceSnapshot` v2 (`v: 2`, `space`, `root`, `epoch`, `members`, `relay?`, `relaySeq`, `comms`, `commsSeq`, `signer`, `signerKey`, `sig`) alongside the v1 `records` compatibility projection for Beta 5–8 phones. Clients advertising `spaceMembersPush` may subscribe to `{"sub":{"view":"spaceMembers"}}` for live updates whenever membership changes. `desks` rows are `{deskId, name, key, state, self, kind?}` with `state` one of `inSpace`, `offline`, `needsUpdate`, and `self` true on exactly one row, the desk that answered. They come in the order the desks came into the Space, by the time in each signed admission, so every desk of the Space gives the same list and the desk window and the phone draw it as given. `joining` rows are `{deskId, key}`: the computers from before Spaces this desk is bringing in, none of them a member yet; one that was refused or is in another Space is not among them. `devices` rows are `{id, name, kind, key}`. `log` is at most 50 entries `{id, ts, signer, type, subject, on?, left?}`, a record without its proof. `comms` is the Space's switch. At most 64 desks and 1,024 v1 records are served in the compatibility projection; `snapshot` is not blocked by `RECORDS_MAX`. Up to 1,024 `retired` rows of `{id, key, kind}` cover former members whose removal history is incomplete. These rows only withdraw access. The desk's own seat, a desktop owner or a phone owner (the two owners' hello says `spaceMembers`) |
| `spaces.remove` | `{id, key?, compromised?, dryRun?}` | Removes the member matching both id and key. An id alone must be unique. Returns `null`. `compromised` keeps nothing it added: those leave with it. With `dryRun` nothing changes and the answer is `SpaceRemoval` `{falls, keeps}`, rows of `{id, name, kind}`: who else would leave, and who of those it added would stay. Refused for this desk's own id ("To take this desk out of the Space, leave the Space here."). The desk's own seat or a desktop owner, on a desktop of the Space |
| `spaces.leave_phone` | `{id}` | `null`. The phone that asks leaves the Space `id` names, signed for by this desk: a `remove` record of the key its channel proved, with `ext.left: true` and empty `ext.keeps`. No key is taken as a parameter. Its grants here end, saved, before the answer; its open sessions end half a second after it, and then the record goes to the other desks. A desk that stored the leave but could not save that end answers an error starting `Left the Space`. Only a phone the Space holds, on a desktop of the Space (its hello says `spaceLeave`) |
| `spaces.set_comms` | `{on}` | `null`; updates the Space-wide `comms` setting in `SpaceSnapshot` v2 (and best-effort appends the legacy v1 setting record for older phones). Same seats as `spaces.remove` |
| `spaces.shareTool` | `{server, shared}` | Exposes or hides one local MCP server for the entire Space (`SpaceTools`); each teammate's local `mcpPolicy` (`None`, `Selected`, `All`) decides access. (`spaces.grantTool` and `spaces.revokeTool` were removed in the Spaces simplification.) |

`spaces.leave {id}` in a Space with a member list signs this desk's own
removal, hands it to every member desk it reaches, and ends its links and
every grant the Space gave, whether or not it has links.

Between member desks the list travels on the link channel (Linked desks,
below). A key refused at `/v2` or `/v2/link` that the desk's list holds
removed is answered `{"error":"device_not_authorized","removed":[…]}` in
the authenticated message 2: the removal records of that key and nothing
else, at most 32 KiB. A desk takes them only from a desk its own list holds
as a member, only as removals of its own key, and only when their signer
still stands in its own list. A window or phone reads the answer as any
other refusal.

## Linked desks

Two desks the person links (ADR 0003) let their teammates see each other
and, from 0.51, reach each other's inboxes (`docs/design/agent-inbox.md`,
Across a link). A linked desk's requests and asides are still refused at
`federation.deliver`. Links are managed from an owner or local desk seat:

| cmd | params | result |
| --- | --- | --- |
| `desks.links` | `{}` | `DeskLink[]`: each linked desk's `deskId`, `name` (the person's name for it, else its own cut to a host name's first label, or whole when another link's would read the same), `ownName` when `name` is not its own, whether this desk `dials` it, its `state` (`connected`, `offline`, or `outdated` for a desk under the version floor), the `error` it last gave, its `teammates` as `LinkedTeammate` rows, live while connected and by name, `offline`, while not (`off` while either side of the switch is), `takesMessages`, this desk's side of "Allow cross-desk communications", `thisDeskId`, this desk's own id, which the other desk files the link under, `theirSide` (`on`, `off`, `asked`, `declined`) as the other desk last said it, absent for an older desk or one not heard from, `asking` while this desk's ask for the other side waits to go or be answered, and `asked` while the other desk's ask waits on the person here |
| `desks.link` | `{deskId, key, expected}` | `DeskLink`; links with a desk this computer is paired with as an owner (its `desks.json`), asking that desk's `desks.link_accept` over the owner seat, then dials it from then on. A desk already linked answers as it is |
| `desks.link_accept` | `{deskId, name, key, generation?, expected}` | `{deskId, name}` of this desk; records that `key`, the other desk's own Noise identity, may open `/v2/link` for that desk. Refused for this desk's own id, a key that is not 32 bytes, or a key another link here holds ("Unlink that desk first."), and on 0.53 for an asking desk that says no `generation` of 53 or more ("Update this desk first."). Asked for a desk this one made a link with already, it is folded into that link (its key taken if it had none; refused under another key), never stored twice |
| `desks.discover` | `{}` | `DeskDiscovery` (`id`, `desks: []`, `listening: true`); starts a look for desk invitations advertised on this computer's network, replacing any other. Two queries in its first two seconds, then it only listens, for two minutes at most, or until this socket closes, `stop`, a row is claimed, another look starts, it holds eight rows or it has heard too much (more than 256 records kept). Only on the default route's interface, its private addresses. No retry; whatever the network refuses (no permission, the port held, no default route or no private address on it) is an empty look, never an error. The local desk's own seat only, on a desktop app's own Remote (the hello's `deskDiscovery`); every other seat is told "Do this on that computer." |
| `desks.discover` | `{id, stop?}` | `DeskDiscovery`: the `FoundDesk` rows heard so far (`name`, `key`, `commit`, `at`, `generation`; eight distinct keys at most, desks linked here already left out) and whether it still `listening`; with `stop`, ends it. An id that is not the current look answers empty, not listening |
| `desks.link_found` | `{desk}` | `FoundInvitation` (`deskId`, `key`, `claimId`, `name`, `code`); claims a link with the found desk, the row checked again here, at its addresses only, once. The answer must open the row's commitment, and a desk that ends the claim unanswered (as it does any found claim it will not take) is not verified either ("Couldn't verify that desk"). The record is kept unconfirmed and marked found: nothing opens until `desks.link_settle`. The code is for the person to type on that desk. Local desk seat only |
| `desks.link_settle` | `{deskId, key, claimId, yes?, joinSpace?}` | Both local windows must explicitly request `joinSpace: true` on their respective confirmations to request member admission. Without that, the ordinary teammate link rules apply. The request must match the pending claim returned by `desks.link_found`, including after goodbye. With no `yes`, `FoundLink` (`taken`: that desk took the code); yes, once it has, opens the link (before, "That desk hasn't taken the code."); no deletes it, telling that desk if it took the code. "That link ended." once it is gone. Local desk seat only |
| `desks.unlink` | `{deskId, key}` | none; tells the other desk if it can, then ends the link here whatever it says |
| `desks.rename` | `{deskId, key, name}` | the `DeskLink`; the person's name for a linked desk here, plain and at most 40 characters, which the rail, the cards and every sentence on this desk say for it; an empty name gives it back its own, a host name cut to its first label. Refused with a sentence when another link goes by or is called that name, when it is this computer's desk name (whatever the case), and when it has the word "on" in it, which "Name on Desk" splits at. Owner or local desk seat only; the phone seat and a linked desk are refused |

(Per-link `desks.take_messages`, `desks.answer_comms`, and `federation.ask_comms` were removed in the Spaces simplification in favor of Space-wide `spaces.set_comms`.)

These five link controls require the public key displayed when the person
chose the desk. Each desk checks the key against its own record. On the
opposite side of a communications switch, send `thisDeskId` and
`thisDeskKey` as `deskId` and `key`. Only `desks.unlink` accepts an empty
key, to remove a local legacy record with no pin. No goodbye goes out.
A new server checks its own key in `spaces.releaseStarter` (`{id, key}`)
before releasing its empty Space.

`desks.link` and `desks.unlink` wait on the other desk, so they are answered
when they finish and hold up none of the socket's other commands.

The channel is sealed IK at `<public-url>/v2/link` (also reached as
`/relay/<deskId>/v2/link` through the desk's relay), with message 1
carrying `{"purpose":"link","deskId":"<the dialing desk's id>"}` under that
desk's own static key. The desk answers an empty message 2 only when its
`desk_link` record for that id names that key; any other key, or no
record, gets the authenticated `{"error":"device_not_authorized"}`, which
the desk that made the link takes as the link having ended (the desk that
was linked with, dialling back, only stops dialling back). The channel then
takes an authenticated admission seat named `link:<deskId>`.

From 0.53 (task-606, version floor) the desk answers an admitted key
`{"generation":53}` instead of the empty message 2, and the dialling desk's
first frame is `{"generation":<its own>}`, before any roster. A 0.53 desk
that gets an empty message 2, or no such first frame, has met a desk under
the floor: it closes the channel and keeps the link, shown `outdated` ("Update
that desk first."), dialling it again only on the slow schedule. A 0.52 desk
reads the non-empty answer as "The desk refused this session.", keeps its
link and backs off, so the two never open a channel until both are on 0.53.

After the generation frame each desk says `{"space": <its Space or null>,
"members": true}`; `members` says it speaks member lists, and a desk that
does not is linked with as before. Two desks that said the same Space then
each send `{"members": {root?, member, kind, pairing, window?}}`: the root
it pinned, whether its own list admits it, `desktop` or `server`,
`pairing` when its person just made this link and it is not bound yet, and
`window`, the key its own window operates the other desk under. Only a
desktop adds a desk, and only when both said `pairing`: one already in the
list, or, where neither has a list, the one that founds it (the lower desk
id of two desktops). The desk being added sends `{"join": {subject, proof:
{signKey, sig}}}`, its proof signed over the Space's id and both Noise
keys, and is answered `{"admitted": {records, more?, root?}}` in as many
frames as the list needs, `root` on the last, or `{"admitted": null}` when
it cannot be added, which leaves the link as two desks had it before
lists. Two different roots for one Space id refuse a new link ("different
Spaces") and are never merged. Once both are members under one root, each
ties the other's `window` key, where it holds an owner grant for it, to
that member. Members reach each other with no route chosen: a member's own
listener, then its public address, then its relay.

Either desk dials (0.53, task-607): the desk that made the link at the
address it is paired with the other at, and the other desk back at the
addresses the first said in its roster (`reach`), under the key its record
holds; each desk's record holds the other's key, and its `/v2/link` admits
only that key, whoever made the link. Neither dials while a channel is
open, whoever dialled it. Two channels open at once between a pair settle
on the same one on both desks, the one the desk with the lower id dialled:
the other is refused, or closed when the kept one comes after it. A desk
that cannot be dialled says nowhere (`reach: {}`), and the other only waits
for it.

After the handshake the channel is symmetric. Its hello is the roster each
side sends before anything else, whose `features` say what that desk takes:
`inbox` (0.51) for items and receipts, and `comms` (0.51) for its side of
"Allow cross-desk communications" in every roster (the Space-wide `comms`
setting), and `dialback` (0.53) that it dials the desk that made the link back.
A desk sends items only to one that said `inbox`, `reach` only to one that
said `dialback`, and nothing but its
roster (naming nobody) and the ask to one whose side is off. Either side
sends `{id, cmd, params}` and answers the other's with `{id, ok, result?,
error?, code?}`; a frame with `ok` is an answer. Each side's commands are
answered under the link seat, for the desk the handshake proved:

| cmd | params | result |
| --- | --- | --- |
| `ping` | `{}` | none; sent every 25 s, and a channel that has heard nothing for three is closed |
| `federation.roster` | `{teammates: LinkedTeammate[], features?: string[], comms?: "on" \| "off" \| "asked" \| "declined", reach?: {url?, public?, relay?}}` | none; `reach`, sent only by the desk that made the link and only once the other's hello said `dialback`, is where it can be dialled back: a pairing code's addresses as far as the other desk can use them (its own listener only when the address it is paired with that desk at is in the same private range, its public address and relay always; `{}` while its Remote is off). The receiver keeps each only as an address it may dial back (`client::dial_back_at`, see security.md, "Linked desks"): HTTPS without credentials, query or fragment, never loopback, link-local, unspecified, multicast, broadcast or `localhost`, `relay` that desk's own `/relay/<deskId>`, `url` a bare IP address; it dials them at once, and writes them on the link's record at most every 30 s; they are hints, never identity. `comms` is the sender's side of the link's switch, read only under the `comms` feature word, sent again at once when it moves, and absent while the sender is held after a restore; while either side is off the sender names no teammate, and while the receiver's side is off it reads none, only `features` and `comms`. The sender's teammates, sent first on every channel and then when they change (looked at every 2 s), with `features`, what of the link's traffic it takes beyond requests and their answers: `asides` for now. A desk older than features sends none and is sent no aside; words the receiver does not know are dropped. Each row is `{personaId, name, state, activity, workingOn: {title, lastTurnAt}, goal, agent, model, effort, capabilities}`, the `list_teammates` row, and nothing more; rows are cut to plausible ids, known states and capability words, and bounded text, and a row from a desk older than the profile reads as the narrowest one |
| `federation.deliver` | `{delivery}` | By `delivery.kind`: `item` (0.51), `{kind:"item", id, fromPersonaId, to, title, body, wants, waiting?, replyTo?, files?}` and nothing else (a field beyond these refuses the frame; `files` is `[{name, size, sha256}]`, at most ten coming to 25 MB, never bytes), answered `LinkedAnswer` `{delivery: "in" \| "held" \| "fetching" \| "refused" \| "later", why?}` (`fetching`: let in by an Always, its files to be fetched before it is in) (`later`: that desk is restarting and kept nothing; the sender keeps it waiting and sends it again), `why` one of `paused`, `sender`, `receiver`, `full`, `brake`, `invalid`, `refused` (an unknown code reads as `refused`); the same `id` again from the same desk is the same item, answered as it stands. `receipt` (0.51), `{kind:"receipt", id, fate}`, `fate` one of `in`, `held`, `fetching`, `declined`, `dropped`, `closed`, `expired`, `combined`, `stopped`, for an item this desk sent there, by this desk's id: refused for any other id, and moving the item forward once. `fetch` (0.51), `{kind:"fetch", id, file, at, len}`, asks for `len` bytes (at most 512 KiB) from `at` of the `file`th file an item this desk sent there names, by this desk's id, and is answered `{data}`, exactly those bytes as standard base64; refused for an item not sent to that desk, closed or already `in` there, or a piece outside the file. Only the desk the item went to asks, and only once its person let it in (`docs/design/agent-inbox.md`, Files across a link). `result`, `{kind:"result", requestId, reply, failed, stoppedByPerson?}`, answers a request this desk forwarded before the inbox: `stoppedByPerson` on a handoff says the person on the other desk stopped it and `reply` is what its sender is told of that. A request (`{kind:"request", …}`) or an aside (`{kind:"aside", …}`) is refused, "This desk's teammates are reached through their inbox, by an item: nothing was delivered." A 0.50 desk cannot read `item` or `receipt` and refuses the frame, and is never sent one, as its roster names no `inbox` |
| `federation.unlink` | `{}` | none; the sender ended the link |
| `federation.members` | `{records: SpaceMemberRecord[], reach?: {<member key>: string[]}, snapshot?: SpaceSnapshot}` | none; the sender's member list, whole, in frames of at most 256 KiB, each record after the admission its signer signed it under. Sent when the channel opens and whenever the list grows, only between two desks that each hold the other as a member under the same root; from any other desk it is dropped. What arrives is added to what is held, never put in its place, and a record that does not verify is neither stored nor passed on. At most 12 frames are merged a minute. On a link with snapshot support, the last frame includes the current signed snapshot when available. An established link also sends an Off snapshot before a multi-frame list, with empty records. Both copies use the same checks and count toward the same limit. `reach`, on the last frame, is where the sender reaches other members: at most four addresses each, hints held to the dial-back rule, never identity |

While the receiving desk's side of the switch is off, every `federation.deliver`
is refused with "Cross-desk communications with this desk are off." (an
`item` with `why: "paused"`), word for word, so the sending desk knows a pause
from a failure: a receipt so refused stays owed, and a piece of a file so
refused pauses the fetch.

Everything else, a subscription included, is answered `forbidden`. The desk
and owner seats are refused the `federation.*` commands.

On the desk that holds them, a linked desk's teammates are named
`<deskId>/<personaId>`, in `list_teammates`, in deliveries' `cause.personaId`
and in pair thread keys (`ada~<deskId>/lou`). A thread on a linked desk is a
`ThreadId` with `desk` set, `{desk, kind, key}`, written `<deskId>/side:<id>`:
an aside that came from there has it as `from.thread`, and only that desk can
open or resolve it. A `ThreadSummary` for such a
pair is listed with this desk's teammate as `personaId` and names the other
in `withName` ("Lou on grizzly").

## Teammates on other desks

Every desk, desktop or server, keeps one setting, "Teammates on other desks
can work here", and raises a card for each teammate on another desk that asks
while it says Ask every time. The person's clients show the cards and answer
them on the desk that is worked on, over their own seat there; the asking
desk never carries a card or an answer. Decided 2026-12-15: a server hosts
this work as a desktop does, and the person sets every desk's setting from
any desktop of the Space or a phone.

Seats. The desk's own window (`Seat::Desk`), the person's phone
(`PhoneOwner`) and a desktop of the Space opening the desk as owner
(`DesktopOwner`) may send every command and read every view here.
Remote owners must still hold the signed Space admission pinned when
they connected. A pairing alone is insufficient. On removal or readmission
the old socket cannot receive another work snapshot or exercise a choice.
A companion phone, a pre-kinds owner grant and any link are refused:
`desks.answer` and `desks.activity` with "Answer this from a desktop of the
Space or from your own phone.", `desks.work` with "Change this from a
desktop of the Space or from your own phone.", a view as forbidden.

Hello capabilities, for those seats only:

- `deskAsks` (since 0.53.0-beta.5): the `deskAsks` view, `desks.answer`
  and `desks.work`. Unchanged.
- `deskWork` (new): `desks.work` answers `DeskWork` with `by` and `at`,
  and any of the three seats may set it; `desks.answer` takes `always`
  from any of them; the first answer wins; the `deskAnswers` view and
  `desks.activity`. A desk without `deskWork` is older: read `desks.work`
  only where supported as `{mode}` alone. Keep the Devices row read-only
  and omit activity and answer subscriptions. A Beta 5 desk refuses `desks.work`
  and `always` from a desktop's seat.

| cmd | params | result |
| --- | --- | --- |
| `desks.tags` | `{}` reads. Supply `change` with `{tag: "teammates" or "computers", enabled}` or `{tag: "relay", deskId, key}` | `DeskTags` with teammates, computers, relayId and relayCapable. Requires `deskTags` and the same authenticated owner checks as work. The existing relay choice belongs to the calling desk and needs an already paired target. |
| `desks.archive` | `{}` lists; `{restore, archivedAt}`, both from a row, puts that one back on the team | `{id, name, archivedAt, avatar?}[]`: the teammates archived on this desk, `avatar` the hash `avatar.read` takes. Requires `deskArchive` and an owner's own connection. A client with several desks of a Space shows them as one list. A restore is refused if the teammate was archived again since, or the desk does not host teammates; its schedules come back paused. |
| `desks.work` | `{}` reads; `{mode}`, `mode` one of `always`, `ask`, `never`, sets; `{end}`, an `allowed` row's `id`, ends that time and stops what its teammate runs | `DeskWork` `{mode, by?, at?, scope?, allowed?}`: the setting now, with the name of the window, phone or desktop that last chose it and when (ms), as this desk recorded it. `by` and `at` are absent until someone has chosen, and from an older desk. `allowed` lists the teammates allowed for a time, the first to end first, absent when there are none: `{id, deskId, personaId, name, deskName, reach, until, by}`, `until` in ms. A `mode` that changes the setting ends them all. Setting it to `always` answers every waiting card `always`, `never` answers them `deny`, and either is recorded in `deskAnswers` |
| `desks.answer` | `{ask, answer}`, `ask` a `DeskAsk.id`, `answer` one of `deny`, `once`, `minutes15`, `hour1`, `hours8`, `day1`, `always` | `null`. `deny` refuses what waits behind the card; `once` runs the one operation shown; the four times run what waits and let that teammate work with no card, at the reach the card names, until they are over; `always` sets the setting to Always allow, which runs everything waiting. The first answer wins: an answer to a card already answered is refused with "<by> answered this already: <Deny \| Allow once \| Allow for 15 minutes \| … \| Always allow>.", one to a card that is gone with "This request is no longer waiting." `always` while the setting is not Ask every time is refused with the second |
| `desks.activity` | `{}`, or `{before: {at, id}}` from the last row of the page before | `DeskActivity` `{rows: DeskOutcome[], more}`: Recent activity, newest first, at most 20 rows; `more` says an older page follows. Each row is `{id, name, deskName, text?, directory?, action, state, at, reach}` as in `desks.access`; only the 20 newest keep what ran (`text`); older rows keep their tool, outcome and time. `before` takes exactly `at` and `id`; anything else in it is refused |

| view | items |
| --- | --- |
| `deskAsks` | `DeskAsk[]`, one per teammate with operations waiting, oldest first: `{id, deskId, personaId, name, deskName, action, text, directory?, pattern?, removed?, added?, more, at, reach, overwrite?, replaceAll?, scope?}`. The optional scope on both this and `DeskWork` gives `{space, account, server}` for the Always allow confirmation. Omit that choice if scope is absent. Snapshots only. A card leaves the list when it is answered, expires, or its teammate leaves |
| `deskAnswers` | `DeskAnswered[]`, the last 16 answers, oldest first: `{id, deskId, personaId, answer, by, at}`, `id` the card's. Snapshots only. A client still showing a card whose id appears here says who answered it and how, and offers no keys |

Who could answer. A seat holding a `deskAsks` subscription counts as
connected to answer; with none, a desk that has phones to notify counts as
`push`; otherwise `nobody`. A desk on Ask every time with nobody connected
still raises the card and waits its five minutes; a phone that gets the
desk's notifications is sent one. A client needs nothing new for this.

Across a link (`federation.mcp`, JSON-RPC inside the desks' link):

- Link feature `desk-host-v1`, in `federation.roster`'s `features`: this
  desk hosts work from another desk whatever kind it is, and names who
  could answer. An asking desk sends nothing to a server without it and
  lists it "It is a Hotline Server too old to host teammates' work. It
  needs a Hotline update."
- `tools/list`, to an asker whose roster says `desk-host-v1`, answers
  `result._meta.work.ask` (`connected`, `push` or `nobody`) beside
  `result._meta.work.tools` while the setting is Ask every time. It is
  absent under Always allow, and for an older asker.
- A `tools/call` whose card waited five minutes with nobody connected the
  whole time is refused, to an asker with `desk-host-v1`, with "Nobody who
  could answer was connected to that desk, so nothing ran. Tell the
  person: they answer on a desktop of the Space or on their phone." An
  older asker hears "Nobody answered on that desk, so nothing ran. Tell
  the person, then try again when they ask." as before.
- Never allow is still refused with the sentence it always had, "That
  desk does not let teammates on other desks work there. The person can
  change that in Settings, under Devices, on that desk."; an asking desk
  of this version tells its teammate "... in Settings › Space, on that
  desk's row (Teammates on other desks can work here), from any desktop of
  the Space or from their phone." instead.

Nothing a link sends reads or changes the setting, answers a card or reads
Recent activity.

## Voice calls

Voice commands and `{"call":"<callId>"}` subscriptions are available to the
local desk and paired owners. Companions receive `code: "forbidden"`.
An owner hello advertises `voice`, `voiceDirectCalls` and
`voiceListenWhileThinking` when speech and the budget permit an audio or text
direct call, `voiceTextInput` when text is ready, and `voiceFront` when a
realtime provider can put a voice front on a call ([voice-calls.md](voice-calls.md)); `client.hello`
answers the same for the desk's own socket. `VoiceStatus.available` reports desk readiness for the requested mode,
including the dispatcher; additive `directAvailable` reports readiness without
that dispatcher. A direct call can work while desk routing is misconfigured:
it has no dispatcher, since the teammate's own session answers it.
Speech comes from connected providers. By default the dispatcher uses the room's
default provider and prefers its lightweight chat models, excluding speech,
embedding, image and audio model IDs. `settings.voice.dispatcher` can select a
provider and model explicitly; catalogues supply no measured latency ranking.
`settings.voice` also selects speech models and voices; what voice may spend
is the Voice and Chat budgets of `settings.spending`. See
[Voice providers and settings](voice.md).
No extra speech credential is created.

| Command | Params | Result |
| --- | --- | --- |
| `voice.status` | `{inputMode?:"audio"\|"text"}` | `VoiceStatus`: desk/direct availability for the mode, provider/model selections and `budget`, the Voice budget's limits (`dayUsd`, `monthUsd`, absent when none) and what transcription and speech spent; optional `replies`, how teammates' replies on calls were said, by model |
| `voice.call_start` | `{callId,personaId?,streamAudio?,inputMode?:"audio"\|"text",mode?:"pipeline"\|"front",inputRate?}` | `VoiceCall`: call id, accepted input formats, primary output format, echoed `inputMode`, optional echoed `personaId`, and `front: {inputRate, outputRate}` when `mode: "front"` was asked for and the call has one. `inputRate` is the front call's microphone rate, 16000 or 24000 |
| `voice.text` | `{callId,seq,text,silenceMs?}` | void; one finalized device transcript on a negotiated text call |
| `voice.audio` | `{callId,seq,index,data,final,silenceMs?}` | void; negotiated mono PCM16 at 16 kHz |
| `voice.utterance` | `{callId,seq,mimeType,data,durationMs,silenceMs?}` | void |
| `voice.interrupt` | `{callId}` | void |
| `voice.input_state` | `{callId, speaking}`; Turn by turn capture onset/drop, before a finalized utterance | void |
| `voice.listen` | `{callId,index,data}` | void; a call the desk ends turns on (`endpoint`), hearing audio: the microphone while the call listens, PCM16 mono at 16 kHz |
| `voice.partial` | `{callId,seq,text,speaking,at,voiceAt,locale?}` | void; a call the desk ends turns on, with the client's own recognizer: the draft so far and the meter; the final words follow a commit as `voice.text` |
| `voice.front_audio` | `{callId,seq,data}` | void; front calls only, PCM16 mono at the negotiated `inputRate`; see [voice-calls.md](voice-calls.md) |
| `voice.front_barge` | `{callId,playedMs}` | void; front calls only |
| `voice.hold` | `{callId,hold}` | void |
| `voice.call_end` | `{callId}` | void |
| `voice.models` | `{}` | `SpeechModel[]`: each of the desk's own speech models, its sizes, credit and licence, and `state`: `available`, `downloading` (with `receivedBytes`), `unpacking` or `installed`, with `error` after a failed download |
| `voice.model_install` | `{modelId}` | `SpeechModel[]`; starts the download in the background |
| `voice.model_cancel` | `{modelId}` | `SpeechModel[]` |
| `voice.model_remove` | `{modelId}` | `SpeechModel[]`; also stops a download under way |
| `voice.transcribe` | `{mimeType,data}` | `VoiceTranscript`: `{text}` |

The `voice.model_*` commands and `voice.transcribe` are the desk's own
hearing ([Hearing on the desk](voice.md#hearing-on-the-desk)). Nothing is
installed until an owner or the desk asks; a download is checked against the
size and SHA-256 Hotline pins for it before anything is unpacked, and a client
follows it by asking `voice.models` again (the window does every half second).
`voice.transcribe` hears one clip outside any call with an installed model:
standard base64 of a mono PCM16 WAV or AAC in MP4, at most a minute. It needs
no provider and no budget, and is refused with a sentence when nothing is
installed. Like every `voice.*` command these are refused to a companion.

`callId` is a client-generated UUID. Omitting `personaId` calls the desk;
including it calls that teammate's existing session, chapter and harness:
each utterance is a turn of its conversation, said into a turn still running
as a steer, with the reply's spoken version said on the call and its written
version shown in the chat ([One brain, two outputs](voice.md#one-brain-two-outputs)).
Clients require `voiceDirectCalls` before sending a target and check its echo
in the descriptor. The core validates the target before replacing an active
call. A direct turn has the same operator origin and standing grants as typed
input, and its replies must carry that call and turn's internal origin.

A reply to a turn said on a direct call is an `agent` event like any other,
whose `text` is the written version, and whose first bubble also carries
`spoken`: the version written to be heard, as the agent wrote it (a line it
wrote before the version included), before it was cleaned for speech. A reply
that wrote no spoken version gets `spoken` when the call assistant says it
again to be heard: the event is written first without it, then written again
under the same id with it once that has been said. It is
on the tape and on the wire as an optional field, absent on every other
message, so a client that does not know it shows `text`, which stands alone.
The window draws it as a transcript line above the reply. What was actually
said, cut short or not, is the call's own thread.

```json
{"kind": "agent", "id": "m2", "ts": 1760000000000, "text": "The build fails for two reasons: ...", "spoken": "Two things are wrong. I've put both fixes in the chat."}
```

`voice.status` may carry `replies`, read-only counts of how teammates' replies
on calls to them were said, one `VoiceReplies` per model that has written
any, sorted by `model`: `hotline/<provider>/<model>` for Hotline Agent, or
`acp/<adapter>` for an ACP agent, followed by `/<model>` when its session
reports one. Each reply the call said is counted once under `both` (a closed
spoken version and a written one), `spokenOnly`, `unclosed` (a `<spoken>`
never closed), `untagged` (no spoken version, its opening said) or
`rewritten` (no spoken version, the call assistant's rewrite said). The field is additive and
absent until a reply has been counted; the desk keeps the counts across
restarts ([voice.md](voice.md#how-each-reply-was-said)).

```json
{"replies": [{"model": "acp/claude-code", "both": 47, "spokenOnly": 1, "unclosed": 0, "untagged": 0, "rewritten": 2}]}
```

Repeating a retained id with the same target and input mode returns the same
call descriptor, including an ended call; changing either is refused. The desk retains the latest 32 call
ids for the life of this process. A different id ends the previous call with
`replaced`. A disconnected or revoked opening connection ends its call. An
ended call needs a new UUID to start again.

`inputMode` defaults to `"audio"`. A client requires `voiceTextInput` before
requesting `"text"`, verifies the echoed mode and `text/plain` input format,
and submits only finalized recognition through `voice.text`. Text is nonblank,
at most 8,000 characters and 32,000 UTF-8 bytes. It uses the same increasing
sequence, pending-turn gate, opening connection and cancellation as audio;
duplicate commits and input from the wrong mode are refused. Text resolves
output only, makes no remote STT request or reservation, and retains TTS,
dispatcher (for desk calls), budget and owner-seat enforcement.

`streamAudio: true` opts into progressive speech output and, on audio calls
when the selected STT adapter supports it, adds `audio/pcm` to the existing
WAV/MP4 input list.
Without that input format, a client retains its whole-clip microphone path.
`voice.audio` chunks contain base64 PCM16 little endian, mono at 16 kHz, at
most 32 KiB decoded per chunk and 20 seconds per turn. Sequence and chunk
indices increase within the call; an empty final chunk commits the turn.
Partial recognition never dispatches work. Hold, interrupt, disconnect and
revocation cancel unfinished microphone input. See [the call contract ledger](voice-calls.md).

`endpoint: true` on a Turn by turn `voice.call_start` asks the desk to end
the person's turns, and the answer's `endpoint: true` says it will; an older
desk omits it and the client ends turns itself as above. On such a call the
client never sends a finished turn. An audio call sends the microphone with
`voice.listen` while the call listens (`index` rises by one per piece from
0; a repeated index is ignored, a gap is lost audio); the desk runs Silero
on it, keeps the audio from just before the onset, and gives the turn to its
listener. A text call sends `voice.partial` whenever the draft or the meter
changes: the whole draft of turn `seq` (the next after the last `heard`),
whether the voice is on, and on one monotonic clock of the client's, in
milliseconds, `at` (now) and `voiceAt` (when the voice began, if on, or was
last heard, if not; never later than `at`, both under 2^53), with the
recognizer's `locale`. The desk maps that clock onto its own; a report
that seems to come more than a second sooner than any before is not used
to move it. On a commit the client finishes its recognizer and sends its
final words as `voice.text` with the committed `seq`; the desk takes the
turn with them, or with the last draft after 1.5 s. A report for a turn
already taken is ignored. `locale` on `voice.call_start` names the
person's language for either kind of call. Either way the desk sends `endpoint`
events: `start` when a turn begins, `commit` with `silenceMs` when it is
taken (then `heard` follows as for any turn), and `dropped` when what began
was only noise. When it commits and why is in the
[call contract ledger](voice-calls.md#where-a-turn-ends).

`silenceMs`, on `voice.text`, `voice.utterance` or the final `voice.audio`
chunk, is the pause the client waited for after the person stopped speaking
before it ended the turn. The desk only logs it, in the turn's timing line
([voice.md](voice.md#timing)); an older client omits it and the line says
`silence=-`.

Utterances carry standard base64, at most 2 MiB decoded audio and 20 seconds.
WAV must be 16 kHz mono PCM16. MP4 must carry a duration in its media header.
The server checks the WAV sample duration or MP4 header against `durationMs`
(250 ms tolerance). An MP4 STT reservation also uses its byte count at 32 kbit/s,
capped at 20 seconds, when that exceeds the header duration. This is a
conservative estimate, not verification of the encoded audio's duration.
`seq` increases per call. A held call refuses microphone audio. A call still
processing its previous utterance refuses another until it can accept work;
the caller may retry a refused sequence. Calls end after ten minutes without
operator activity. An interrupt discards speech without cancelling a teammate's
turn or the dispatcher's pending text answer; on a direct call it also stops
the reply being said and puts the call back to `listening` while the turn goes
on. A hold also suppresses clips;
teammate replies received while held use their ordinary push. Resuming or
interrupting an unfinished utterance leaves the state `thinking` and refuses
new utterances until that work finishes. The answer is still recorded and sent
as `said`, even when its speech was interrupted.

The call subscription starts with a one-element `snapshot` containing its
`state` event. Updates use the normal `event` envelope:

| Event | Fields |
| --- | --- |
| `state` | `state`: `listening`, `thinking`, `speaking`, `held`, `ended`; optional `reason`; optional `listening: true` on `thinking` |
| `heard` | `seq`, `text` |
| `said` | `id`, `text` |
| `clip` | matching `id`, `index`, `final`, `mimeType`, base64 `data` |
| `delivery` | `personaId`, `eventId`, narrated `text` |
| `card` | `personaId`, `requestId`, `kind` |
| `endpoint` | `seq`, `kind`: `start`, `commit` or `dropped`; `silenceMs` on a commit |

An end reason is `client`, `goodbye`, `budget`, `replaced`, `error` or `idle`.
Each clip is independently playable, limited to 2 MiB decoded audio. Progressive
chunks retain one `said.id`, increasing indices, and `final: true` on the last
chunk. A subscriber that misses events
must reconnect; the desk closes that socket rather than silently dropping audio.
Provider selections in `VoiceStatus` are optional when unavailable; `unavailable`
is a sentence explaining what the owner needs to change.


After a nonempty, non-goodbye `heard`, the desk says nothing until there is
an answer: the call is `thinking`, and a client covers the wait with its own
sound (the desktop plays a short blip-blip, repeated while it lasts) rather
than speech. On a desk call the answer is the dispatcher's; on a direct call it
is the teammate's own reply, and the call stays `thinking` between what it says
until the teammate's turn is over, sending `thinking` again every 15 seconds
while it waits. Once the person's words are with the teammate, that
`thinking` carries `listening: true`: the call takes an utterance now, which
steers into the open turn and stops what the call is saying, so a client keeps
its microphone open as on `listening` while nothing plays, and holds what
begins to play while the person is talking. Absent (and from an older desk),
`thinking` has the floor: an utterance is refused until it changes. A
`thinking` with `listening` that a client receives with an utterance of its
own still on the way is from before the desk took it, so it waits for the
desk's next state. An answer streams at sentence boundaries, and one answer keeps
one `said.id`: each sentence sends `said` again under that id with the answer
so far, which a client shows in place of the line it had. Its clips carry on
that id's indices, one whole clip per sentence or, with negotiated progressive
output, several, and the answer ends with an empty `final: true` clip
(`data: ""`) once it is done. A whole line said at once (a narrated reply, a
goodbye) marks its own last clip `final` instead. Clients must queue clips
across successive `said` IDs instead of replacing playback. A direct call's
`said` and `clip` carry only the reply's spoken part; the marker never reaches
them.

A completed teammate reply on a desk call, active and unheld, is narrated and
sent as `delivery`, then `said`, then sentence `clip` events. A direct call
sends no `delivery`: the teammate is the voice. Failed or empty narration
falls back to the reply's first sentence, except a budget refusal, which ends
the call without another paid request. Outside a call, only a reply to a
handoff made by the voice dispatcher may have a summarized push. Every other
push retains the teammate's own text without a narration request. If voice is
unavailable or narration is busy, the original reply remains the push body.
Each `clip.mimeType` describes that clip, including bundled and fallback clips;
`call_start.output` describes only the primary speech adapter.

One failed utterance speaks a bundled “Sorry, say that again.” and returns to
`listening` (or stays held). Three consecutive failed work items end with a
bundled explanation and reason `error`; success resets that count. Budget
failure ends immediately with its bundled line. Only a budget the call pays
into can end it: transcription and speech on a provider that charges spend
the Voice budget, and a call assistant billed per token the Chat budget. A
call heard, spoken and answered for free runs whatever the budgets say. At
`voice.call_start` a call whose paid part's budget is spent or zero is
refused with a sentence naming it ("The Voice budget for today is spent.
Raise it in Settings › Budgets."); during a call it ends with reason `budget`
when a reservation is refused. Failed goodbye synthesis uses
a bundled “Goodbye.” and still ends with reason `goodbye`. The whole-utterance
farewell bypass requires at least 400 ms of audio and one byte per millisecond;
shorter or sparser clips follow the dispatcher path. This size/duration check
does not classify noise in a sufficiently long clip. Clients must drain
final queued audio for `goodbye`, `budget`, and `error`; `ended` means the desk
will produce no further clips.

The dispatcher can read roster/state and a conversation tail, send text through
`session.start`/`session.prompt`, and list/create/cancel schedules. A separate
command allowlist refuses approval, credential, file and administration commands.
Action tools are offered only on turns driven by a new utterance, never on
narration. Conversation tails and narrated text are bounded, escaped untrusted
blocks. Each utterance can queue at most three text handoffs. A queued result
means startup is pending, not that the task has landed; startup failures produce
a spoken notice or normal push. Handoffs queue behind ongoing teammate work.
Their user event IDs carry the opaque `voice:` prefix for reply provenance.

Voice schedules require the target teammate's live background-work grant,
including at firing time. They must be one-shot `schedule` jobs, with no `every`
or `quiet` field, and are recorded with `operatorCreated: false`. A call retains at most 32 created job IDs and can cancel only jobs it created.
Ordinary operator-created schedules retain their existing behavior.
Approval requests arrive as `card` and must be answered in the existing UI.
The dispatcher has no persona: its `voice-dispatcher` tape is hidden from the
roster and rail, but indexed by `search.all` and `search.thread`.

A direct call has no dispatcher in front of it and pays for none up front:
its turns are the teammate's, metered by the session against Chat on a
per-token key, as typed turns are. Its one use of the call assistant is to say
again, to be heard, a reply the teammate wrote with no spoken version; that
request reserves on Chat as any call-assistant request does, and a refusal,
a failure, no call assistant or more than six seconds only means the call
says the reply's opening instead ([voice.md](voice.md#a-reply-written-only-to-be-read)).

Speech attempts and conservative dispatcher estimates are reserved before a
request so cancellation or a lost response cannot erase their cost. Reservations
serialize across calls and push narration, and cannot exceed the remaining cap.
Dispatcher estimates count a third of the request's bytes (prompt, history,
preamble and tools) as input tokens plus the request's output limit; reported
usage then settles the reservation to the actual cost, up or down, and a call
without usage keeps it (see [voice.md](voice.md#the-ledger)).
These are spending guards, not provider invoices. Each fallback attempt is charged separately.
An unavailable or exhausted ledger stops work; a bundled spoken system
line can be played without a further paid request. A whole-utterance
farewell such as “goodbye” bypasses the dispatcher model.
