# Hotline, from the ground up — the design record

Written 2026-09-01, the day George chose a fresh tree over the strangler-fig
migration of `../hotline`. This is the decision record: what is kept from Hotline
as it exists, what is built differently, and why. It is the document every
phase is checked against. The product story is the README; the contract for
agents changing this tree is `AGENTS.md`; the method for changing what a
teammate can reach, and the index of the tests that prove each boundary, is
[security.md](security.md).

Single decisions too large for a section here are recorded as ADRs in
`docs/adr/`:

- [ADR 0001](adr/0001-threads-are-a-primitive.md): threads are a primitive.
- [ADR 0002](adr/0002-a-served-desk-relays-sealed-records.md): a served desk
  relays sealed records.
- [ADR 0003](adr/0003-linked-desks.md): linked desks trust each other's
  keys, not each other's owners.
- [ADR 0004](adr/0004-live-calls-get-a-voice-front.md): live calls get a
  voice front.
- [ADR 0005](adr/0005-front-is-a-full-agent.md): the live voice is a full
  agent on the call.
- [ADR 0006](adr/0006-relay-only-servers.md): a server can just relay, and a
  desktop can pair with it only to relay.
- [ADR 0007](adr/0007-split-hotline-core.md): split hotline-core into
  crates, leaves first.
- [ADR 0008](adr/0008-one-agent-thread-layer.md): one agent thread layer;
  modalities attach to it, and the chat is the log of truth (proposed).

George's reasons, in his words: the proof that the thing works is in the
core of the Bun edition; Rust is for sheer speed and far more control, with
Rig and our own custom tools; and Tauri is much more actively maintained
than Electrobun. The Bun edition's specs are carried onto this tree's board
as plans tagged `carried`, each headed by what the new design changes.

## What is kept, because it is right

These come over as ideas and, where the code was already Rust, as code.

- **The room.** A named roster of teammates that belongs to a person, not to
  a machine and not to a cloud. Local-first, no accounts, no telemetry.
- **A teammate is four axes**: identity (`goal`, materialised as `AGENTS.md`
  in its workspace), workspace (`cwd`), capability (which tools), disposition
  (model and mode). Its transcript is one long conversation, forever.
- **The tape is the record and SQLite is an index.** Append-only JSONL,
  folded by event id on load, so a tool call moving from pending to
  completed is one line superseding another. An index is rebuilt from the
  tape whenever they disagree and can always be deleted.
- **Chapters** are markers in the tape, not a second thread: one working
  context each, closed on long idle, on request or by the agent, leaving a
  handoff note. Restore in three tiers: the note, reopening the previous
  chapter, full-text search.
- **Honesty about memory.** *Restored* means the agent recalls the
  conversation; *Fresh* means it is reading saved history. Never pretend.
- **Reach, not approval cards, for the built-in agent.** A teammate's one
  policy is binary: its working directory is a wall, or the whole machine is
  open. An agent is there to go and do things. On Linux and macOS the built-in shell
  exposes selected host toolchains read-only, without exposing other host data;
  its persistent home lives inside the workspace. Network access and granted
  integrations remain separate capabilities (see [sessions](sessions.md)).
  macOS uses default-deny Seatbelt with an enforcement probe and private TMPDIR,
  without claiming Linux mount/PID namespace parity. Its deprecated launcher
  and undocumented policy language require platform regression testing.
  Reach, the gateway, collaboration, background work and the computer are
  independent standing grants, revoked through one capability lease; the
  method and the regression matrix are [security.md](security.md).
- **Extra folders widen the wall without removing it.** A teammate keeps one
  working directory and may be given a short list of other folders, each
  read-only unless the person said it may be changed. Under workspace reach
  they are holes in the wall cut by the person, enforced by the same cap-std
  handles and shell sandbox as the workspace; they are not a second policy
  axis to tune per tool, and there is no per-path ACL beyond read or change.
  Whole-machine reach makes them moot. A harness is handed them as ACP
  `additionalDirectories` when it says it takes them and enforces its own
  reach; Hotline's callbacks for it honour them. A computer mounts them.
  Old records carry none; nothing older is translated into one.
- **Collaboration crosses a capability boundary by explicit direction.** A
  Whole machine Hotline Agent may ask a colleague without another card. A
  workspace caller first asks the operator for a recipient-specific session
  grant or a standing sender grant; the latter is stored on the recipient by
  stable sender id. ACP mode and Computer access do not widen reach. Grants
  expire or revoke with their sessions and never imply reverse or transitive
  authority.
- **The tool ledger.** Every tool a teammate was given, where it came from,
  and for anything absent, why. A tool that vanishes silently is the worst
  failure the old app shipped.
- **Jobs are subagents on a schedule** ([ADR 0008](adr/0008-one-agent-thread-layer.md)
  §7). One schema, `session::Brief` (the task, now / at / every / a time of
  day on chosen days, the report policy, an optional end), is written by the `subagent`, `schedule` and
  `loop` tools. Each job is an arm with a thread of its own
  (`ThreadKind::Job`, `jobs/<id>.jsonl`), every firing is a turn on it and
  never on the home thread, and its agent is parked between firings and
  starts from a running note of its last turns rather than the thread. A
  quiet job is quiet by construction, not by asking the model: its words stay
  on its thread, and only `post_to_chat` reaches the chat. A plain reminder
  is one post and no arm. A subagent and a job are clones of the home agent
  (§0): the teammate on the home session's model, with the home thread's
  permission set and computer under a lease derived from the home thread's,
  narrowed only by what the home agent leaves out (`without`), starting from
  the brief and reaching back with `search_thread` and `list_chapters`.
  `schedule.create` on the wire takes no `without`: a job the person makes
  runs as their teammate, with the reach they already granted it, so the
  person narrows a teammate by changing its grants, or asks it to make the
  job narrower, and the job's pane shows "Runs without …" either way. A
  wire field with no window or phone to send it would be a second door to
  the same rule with nothing behind it. What came back to a job (a card's
  answer, a colleague's reply) is written on its thread before it is
  queued, so a restart hands it over again, or to the DM once the job has
  ended.
- **One conversation, no machinery in it.** The tape holds what the person
  and the teammate said and did. The room does not narrate its own work: a
  computer downloading, joining or updating, a provider switch, a retry, a
  context rotation or a restart leaves no line. A download shows as a ring
  on the computer's button; the rest goes to the desk's log. What stays is
  a failure the person has to know about (a reply that could not be made)
  and the outcome of something they did themselves.
- **Persistent work is a grant.** Background work defaults off for teammates.
  It authorizes their own schedules and loops; jobs the person creates in the
  desk carry explicit operator provenance. Revocation pauses agent-created
  jobs without deleting them. Own conversation memory stays available, while
  the built-in schedule listing cannot reveal another teammate's prompts.
- **External harnesses own their permissions.** Choosing ACP is explicit
  trust in that harness. Its runtime mode lives in the Reach card, while
  model and effort stay in the chat header. Hotline-mediated file callbacks
  remain confined to the workspace and the teammate's granted folders; a
  harness mode does not widen them.
- **The house discipline.** Headless harnesses drive the real thing end to
  end; commits are one line stating an invariant; delete, don't disable;
  fewer moving parts beats fewer lines; write for the next reader.

## What is built differently, and why

### 1. One log, not three stores

Hotline today keeps the roster in `store.sqlite` with an oplog beside it,
tapes as JSONL, settings as JSON, peer threads as more JSONL, and replicates
records and tapes by two different mechanisms. Here everything the room
remembers is an event on a **stream**, and a stream is an append-only JSONL
file folded by id, exactly the tape's model:

| Stream | Holds | One per |
| --- | --- | --- |
| `room` | teammates, settings, schedules, credential *metadata*, devices | room |
| `tape/<teammate>` | the conversation: messages, tools, chapters, notices | teammate |
| `thread/<a~b>` | a conversation between two teammates | pair |

The roster is a fold over `room`. Settings are a fold over `room`. A delete
is a tombstone event. Secrets are never events: Hotline-owned provider and MCP values live in the
operating system credential store; the vault files hold opaque references.
ChatGPT and Copilot sign-ins use that same vault through Hotline's token
store for Rig. Their login directories hold references; existing plaintext
records migrate on first use, preserving the original on a failed store write.
The log holds only credential metadata. Replication, when it returns, is shipping a stream's
bytes, which the tape's segment model already does.

What breaks without it: every stored thing needs its own writer, its own
reader, its own change notification and its own replication story. With it,
there is one writer per stream, one fold, one subscription and one shipping
mechanism.

Tapes keep today's event shape and file layout (`transcripts/<id>/<epoch>.jsonl`),
so a tape the previous edition wrote reads here unchanged. Its importer, which
read that edition's data directory, was removed in 0.51 with its Settings page;
moving a desk is a backup and a restore ([backup.md](backup.md)), which copy
tapes byte for byte and never carry a secret, a pairing, a link or the desk's
identity.

The log owns a shared in-memory fold under its writer lock. The room stays
resident; other streams share a least-recently-read cache of at most 64 streams
and 64 MiB of estimated retained memory, including JSON and id-index overhead.
An oversized stream is not folded in memory. A tape also keeps a small
activity record whether or not its fold fits: each id's fold position (by a
64-bit hash), its chapter markers with where each starts on disk, the last
message, and the cards still live, about 20 bytes an event (1 MB for a 52 MB
tape). Appends replace an id in its original slot and update the latest
chapter and message positions, in the fold and in the activity, before
publishing. Prompt and idle checks, a stop's settling of cards, and a chapter's
close read that state without parsing or copying the tape; a close and a fresh
start's wake block read the tape from the marker they need on, placed by those
positions, rather than the whole file. A tail that does not match the
positions (a file changed behind the log) is read whole instead. Compaction
and migrations invalidate affected folds; restart rebuilds them from disk.
Unterminated files and partial reads are not retained. Failure-sensitive and
strict reads still inspect disk, so caching cannot turn a storage error into
an authoritative answer. Only the log writes streams during its lifetime;
imports finish before it opens. Event shapes and segment layout are unchanged. Model listing
resolves vault connections and their discovery/manual records once per request,
using one room snapshot for credentials and enabled models. No secret survives
in a listing cache. Thread listing scans the side and pair directories once,
reads each selected tape once, and asks the shared fold for thread links without
copying unrelated side histories. A pair's thread has no agent of its own: its
summary names the teammate answering one of its questions, from the room's
record of its requests, and the list reads it as live from that record.

### 2. A wire of commands and subscriptions

Hotline's contract is 135 request methods and 14 pushes, gated per method per
seat. Here the wire is one WebSocket carrying three things:

- **Commands**: `{id, cmd, params}` answered by `{id, ok, result|error}`.
  Commands change something or ask a question the log cannot answer
  (search, a model list from a provider).
- **Stream subscriptions**: `{id, sub}` naming a stream, answered by that
  stream's whole fold as one snapshot and then every event that lands after
  it, live. The transcript view is a subscription to a tape. Ephemeral frames
  that are not events, such as streaming deltas, ride the same subscription
  marked as such and are never written.
- **View subscriptions**: a few materialised views the core maintains and
  nobody logs, because they are derived: `roster` (each teammate with its
  last line, that line's ts, the live tool title while thinking, and live
  session state). Unread is the window's: it remembers the latest ts it
  has shown per teammate. A view is a snapshot followed by updates.

The live roster keeps a small projection per watched tape: the last visible
message, the current tool title and pending card ids. Live work and peer
sessions likewise keep their pending-card projection for their own lifetime.
Log seeds these from the folded stream and hands over a broadcast under the
same writer lock; a lagged receiver replaces both together. This is derived
state, not another folded-history cache: ordinary tool and session updates
read no tape tails or peer/side files. The cold tape seed also reads its raw
tail for tool activity, whose append order differs from folded id order;
this prevents an overlapping completed tool from resurrecting an older title
on restart. Message and card recovery is not limited by the old tail windows.

Clients declaring `rosterOptions` keep `session.models` and
`session.slashCommands` when a row omits them. Every snapshot and new row
includes both; later rows send each only when it changes, including an empty
array to clear it. Other fields still replace the previous row. Older clients
continue receiving complete rows, and the window restores the two lists in
its wire layer before delivering rows to its callers.

The socket reader dispatches independent reads concurrently with global
mutations. Global writes, `ping` and subscription controls keep their arrival
order in a worker; commands naming a teammate keep that teammate's lane.
Reads observe committed state when they run, so a client needing a prior
write waits for its reply first. Negotiation stays on the reader, and neither
command work nor ordering waits suspend cancellation or the silence timer.
Remote work is cancelled with its seat; accepted desktop writes finish.
A seat whose frame waits past the write deadline resets its TCP transport,
discarding queued bytes before releasing admission. The seat owns its writer
future, so cancelling the seat cannot detach a writer that keeps the socket
alive; abortive close consumes the reunited transport synchronously.
Only that timeout selects zero linger: ordinary
WebSocket closes must drain final pairing and authentication replies, including
on Windows.

A remote socket's 256-frame queue sheds tool updates and live deltas before
disconnecting. Pending roster rows coalesce per subscription and teammate,
carrying forward any omitted catalogs; required frames are ordering barriers.
Chat, cards, snapshots and replies can evict tool chatter, but an outbox full
of required frames still disconnects. The log keeps every tool event. After
stream lag, a phone receives its full 200-line window within the existing byte
budget, even if it opened with a smaller background window. The fold and a
new broadcast receiver are captured under the log's writer lock, so older
queued revisions cannot undo that snapshot.

A **seat** is what a socket may do: the desk seat (the window) may do
everything; a paired owner has the same command and subscription set. A
companion keeps the limited phone seat. A linked desk's channel has the link
seat, which is its roster, its messages and nothing else ([Linked
desks](#linked-desks)). The stored grant determines authority, not whether
the client is a phone or desktop. There is no per-method routing table; a seat is a set.

Settings → Remote owns an opt-in TLS listener, separate from the desk's loopback
door. Its default is all host IPs, with a live option to restrict it to one local
IPv4 or IPv6 address. Loopback, wildcard address literals, and scoped link-local
addresses are not choices; old loopback settings migrate to all host IPs. The
all-address listener accepts IPv4 and IPv6, falling back to IPv4 on hosts without
IPv6 support. The active route is preferred for the pairing QR.

Settings → Remote has one **Link a phone** action, showing a two-minute,
single-use sealed QR and a copyable pairing link. It grants the phone's public
key, never a bearer credential. The TLS key lives in the OS credential store;
device public keys, roles and metadata live on disk. A new certificate covers
all advertised host IPs. The certificate, port, and grants are reused when the
selected addresses are already covered, including toggling Remote off and on.
Enabling an address absent from that certificate replaces it, and so does a
certificate the desk can no longer read: corrupt, gone from the OS store, or
written by an earlier edition into a store this build cannot name. A store
that is merely locked or unavailable is reported, not replaced. A phone using
an address excluded by a new restriction needs a reachable address from a
fresh pairing QR. TLS rotation retains grants and phones keep trusting the
independent desk identity. Disable and revoke close the affected sockets
immediately.

A served desk instead requires one explicit fixed listen address and public
HTTPS URL. It retries that exact socket if the address is late, never widening
or falling back to an ephemeral port. Its only phone routes use Noise IK inside
TLS WebSockets, authenticated by a persistent X25519 desk identity in the
selected SecretStore and the phone's granted public key. TLS certificates can
rotate without changing this trust. Desktop and served desks use the same
sealed pairing and session protocol.

`hotline pair` opens a two-minute, atomic single-use QR invitation and keeps
it open only while its local desk-seat connection lives. No empty grant list
bootstraps an owner. Owner grants carry full desk authority; companion grants
retain the limited phone allowlist. `--json` and `--link` expose the same
invitation for desktop clients. Remote administration uses owner and local
desk wire commands, shared by the window and CLI, not Tauri wrappers.
Neither listener mounts manual or legacy bearer routes. Stored grants with
only a token hash and no device public key cannot authenticate or receive
push notifications. They stay listed as needing a re-pair, so the operator can
revoke them. Phones paired with the six-digit code before 0.33 scan the new QR
once; existing sealed grants keep working.

All sealed application frames, including computer traffic, travel inside
Noise. A viewer's authenticated handshake binds both its purpose and persona,
so an untrusted TLS proxy cannot redirect controls by rewriting the HTTP path.
The desk alone resolves the viewer address and supplies its bearer. The proxy
still sees paths, timing and sizes and can deny service. Protocol and limits
are in `docs/wire.md`; listener setup is in `docs/serve.md`.

A desktop may also keep a Public address: the https origin of a tunnel,
proxy or forwarded port that reaches its listener. It is one saved value,
read by both the pairing QR (as `x`, tried after the network address `u`)
and the hello (as `publicEndpoint`), so a phone away from home pairs through
it and then knows which of the desk's endpoints it is. The Remote settings
hint points the tunnel at `localhost` on all host IPs, and at the one
address and port when Remote listens on a single address.

A phone that cannot scan opens the pairing link instead. There is no typed
short code. A fresh desktop install listens on 8788; a busy port falls back to
an ephemeral one that is saved and reused.

The first phone seat reads the roster and a bounded recent tape window, sends
text and uploaded attachments through `mobile.prompt`, and cancels a response.
It cannot administer the room or answer approvals. A mobile prompt starts the teammate's session
when needed and uses the same core prompt path as the window. Its device-scoped
operation UUID has a durable receipt before execution: an identical retry returns
the recorded result, and an interrupted acceptance returns unknown rather than
executing twice. The companion is a separate Expo repository, `../hotline-mobile`.
It reconnects by subscribing to fresh snapshots; commands never replay
automatically. Attachments upload in repeatable 32 KiB chunks over the same socket,
with at most four 10 MiB files per prompt. Only completed device-scoped upload IDs
resolve to paths in the core; a phone never supplies a desktop path. Declared sizes
reserve space within a 256 MiB / 1,024-file limit per device, including abandoned
uploads. Files remain because tape attachments refer to their paths; retention
cleanup, push, offline history, and mobile approval actions are later work.

`file.read {personaId, eventId, index?, offset?}` reads a teammate's kept file
or a user's retained image, never a caller-supplied path. `index` defaults to
zero and names the original position in `attachments`, including non-images;
a user non-image or out-of-range position is refused, and a teammate file only
accepts zero. Chunks contain at most 512 KiB of original bytes as base64, with
`name`, byte-sniffed `mimeType`, the whole `size`, `offset`, and `next` only
when more bytes remain. Files over 25 MiB are refused before any chunk is sent.

At prompt time the core keeps byte-for-byte copies of user PNG, JPEG, GIF and
WebP attachments under `files/<teammate>/<message>/user/<index>`. This is a
readback copy, not model image preparation: nothing is transcoded and the
original attachment fields and driver input remain unchanged. Completed copies
are published without overwriting, before the user event; source changes or
deletion afterwards cannot change what the phone reads. A source unavailable,
unsupported, changing during capture or over the cap is not retained, but the
prompt still goes through. Readback then says it has no retained copy. Legacy
user events also fail closed: their recorded path, size and MIME cannot prove
which bytes were sent, so the core never retroactively snapshots or reopens
those paths. Resending makes a new readback copy. No tape shape or importer
changes are needed. Copies share the existing kept-file retention policy (no
automatic cleanup); they are additional storage, including for phone uploads.

A computer capture is kept the same way, from 0.53: byte for byte as
`files/<teammate>/<line id>/capture.<ext>`, written before its
`computer_frame` line, whose `dataUrl` is then a JPEG of at most 330 px on its
longer side (a few kilobytes, three times the 110 px the row draws) and whose
optional `whole` says the capture's type, bytes and pixels. A capture was
0.5 to 2 MB of base64 in its line, and a busy tape of them outgrew the 32 MB a
frame between desks carries. The viewer reads the capture with `file.read`
by the teammate and the line's id. Every reader of `dataUrl` (an older window,
the phone) still draws a picture, a reader that does not know `whole` ignores
it, and a line without it (every one before 0.53, the reference tree's, and
one whose capture was no picture, was taken on a call's or a pair's thread, or
could not be written) carries the whole capture and is drawn as it always was.
No tape is rewritten and the importer needs no change.

Types are defined once in Rust with serde and the TypeScript is generated
(ts-rs), so the window and the core cannot drift. They are all in the
`hotline-contract` crate, which depends on no other Hotline crate and which
`hotline-core` re-exports as `contract`;
[development.md](development.md#the-generated-contract) says why none may
live anywhere else.

### 3. One session kind, two drivers

Today Hotline Agent and ACP backends are two implementations of a hundred-line
seam, and every feature is decided twice. Here there is one `Session` with
the supervisor's rules in it once — reply stamping, reaction notes, hop
notices, chapters' gate, receipts, the ledger — and a
`Driver` beneath it that speaks ACP semantics:

- `Driver::InProcess`: Hotline Agent on Rig, in this process, owning its tools
  and its loop. A shared loop makes ordinary Rig model requests and admits
  operator steering between them, independently of the selected provider.
  Owned shell jobs outlive individual model requests; waits yield to operator
  input, and cancellation observes exit before reporting completion. On Unix,
  cancellation, deadlines and dropped tasks stop the owned process group
  before killing it: a group signal visits members individually, so killing
  a waited child first must not let its shell run the next statement. A
  command still running when the model replies without calling `wait_jobs`
  is handed to the DM session as a running process and the turn ends: there
  is no flag and no timer, because the model's choice not to wait is the
  signal. A process lives as long as the session's driver, counts toward the
  teammate's four commands, is inspected or cancelled from any later turn,
  and when it ends on its own its result wakes the teammate once, as a line
  of Hotline's queued like any other, said on a live call to the teammate
  as well as written. A stop the teammate or the person asked for wakes
  nobody. The desk shows each beside the session's state, never as part of
  it (`SessionInfo.processes`, sent when the set changes), with its output
  tail read on demand (`process.output`) and a Stop (`process.stop`).
- `Driver::Child`: an external harness over the Agent Client Protocol on
  Zed's `agent-client-protocol` crate, a child on tokio.

The built-in loop classifies provider failures before rendering them. Transient
failures retry only inference from committed in-memory history, up to three
retries with backoff, jitter and bounded provider retry hints. Completed tool
calls are not dispatched again. Stop and revocation remain terminal; input
admitted but not consumed when a failure closes admission returns to the session
queue. Quota, authentication and configuration failures require intervention.
Explicit replay failures get one fresh continuation from execution facts;
model switches also reset opaque provider state. Neither path rebuilds an
automatic retry from the tape's text-only history. Oversized execution records
remain in local tool-output files, with a bounded excerpt and path in context.
The earlier global colon-ID filter is removed. Native reasoning IDs, encrypted
Responses data, Anthropic signatures and Gemini signatures survive normal
continuations unchanged. A backend rejection of a Responses input ID or explicit
signature/replay error instead enters the fresh boundary. This deliberately
drops opaque state as a unit, with a notice; clearing a Responses reasoning ID
alone would silently make Rig omit its encrypted content too.

Known model context limits trigger a fresh continuation at a conservative
threshold before the next inference, including within a long tool turn. The
driver rebuilds its history from the turn's committed facts under the same
preamble and wake; the chapter stays open, with its collaboration authority, so
a long handoff reads as one chapter. Chapters close only when idle, when the
agent asks (`new_chapter`) or when the person starts fresh. Unknown
limits remain unknown; a provider context-limit refusal can request the same
boundary once. A continuation that still cannot fit fails explicitly. ACP owns
its own internal request loop and context management; Hotline does not interrupt an
opaque child turn using a guessed token count.

The loop writes each round's request itself (`turn::round_request`), so a
turn sends the same settings an agent's answer would (`build::RequestSettings`:
the output ceiling, the effort, the cache it asks for). Rig keeps the system
prompt as a request's first message, and the loop rebuilds each round's
conversation from its history, so the prompt is put back on every round
rather than carried from the first.

Claude over the API caches nothing unless a request asks, and every round of a
turn resends the tools, the preamble and the history. A turn therefore asks: the
tools and the preamble carry cache markers, and the request's cache is a
top-level breakpoint that moves forward with the conversation. Claude through
OpenRouter gets that request-level marker and, on its way out, one on the
preamble, which OpenRouter passes on (`build::openrouter_model`). A one-shot
answer such as a chapter's note asks for nothing, because a cache write costs
more than a plain read that nothing follows. Rig counts every provider's cache
reads and writes inside its input tokens, Anthropic's included, so a round's
usage is already whole when it meets the context threshold or the turn's
record, which keeps cache reads and writes as counts of their own; adding
Anthropic's again would price each cached token twice and fill the context
early. That count is `pricing::Tokens::of`, the one place Rig's usage is read,
so turns and the call assistant meter it alike. A response counted at no
tokens at all reported nothing, and keeps what it reserved.

Every Hotline request accepts a finish reason Rig does not know as an ordinary
stop. Rig 0.44 began failing a reply whose finish reason was outside its list,
and marking it never to be sent again. A gateway that passes its upstream's own
reason through would then fail a spoken answer that arrived whole, and a
turn's reply would drop out of every later request while the results of its
tool calls stayed in. Hotline ended a reply on any reason it was not told was
a truncation or a filter before, and still does: a length or content-filter
finish, or a reply the provider says failed, runs none of its tool calls.

An ACP prompt failure never automatically reissues that prompt. The next operator
message replaces the failed child only after the old process exits, opens a fresh
session with the same granted servers and disposition, and supplies a briefing
that distinguishes uncertain execution from completed work. Failed checkpoints
are withdrawn. A failed first briefing is not treated as a successful restoration.

Error cards use sanitized structured details carried inside the existing notice
text, after a plain-language title and summary. The JSONL event shape, segment
layout and importer remain byte-compatible; older clients can still read the
notice. The desktop's card leads with what happened in the report's own words,
the title and summary, or a plain-text legacy error's first line split at its
colon, and expands the raw details on demand. Image normalization and provider research are in [image input](image-input.md).

The session vocabulary is ACP's: a prompt is content blocks, an update is a
session update, a permission is a request with options. The in-process
driver produces the same updates from Rig's stream. A driver has no idea
what a tape is.

An ACP harness that reports `AgentAuth` can offer **Sign in** on the desktop
failure card. Initialize retains the harness's supported authentication methods;
the card holds only their names and ids. Agent methods use ACP `authenticate`.
On Linux and macOS, terminal methods run the configured harness with its advertised argument suffix
and environment overrides in a private interactive terminal. They never pass
through `authenticate`, a shell command string, or a conversation draft. The
terminal and its input are transient; the harness, not Hotline's provider vault,
owns the account and credentials. A successful login reopens the agent session
without replaying the failed message. The person can put that message back in
the composer for review; a failed turn may already have performed work.

A turn that failed on the network, at the provider, on a rate limit, in a
harness or for no reason known can be tried again: the failure card on the
latest turn offers **Try again**, which is `session.retry`. The room checks
the tape (the last turn failed and no message came after it) and queues the
same line again as a retry, writing nothing new. Hotline Agent re-runs on
the history it kept, which already ends with the person's line and any reply
shown before the failure, so the model is not asked twice; a history that no
longer ends there, and every harness, is prompted with the same words. A key,
quota, context or request failure fails the same way again, so its card does
not offer it. The driver's own backoff (three tries for transient errors)
has already run by the time the card appears.

This recovery is desktop-only. Claude's `NO_BROWSER` method starts its interactive
CLI, not a structured URL/device-code protocol. Hotline does not scrape that TUI
into a phone login form or relay Claude session tokens. Unsupported methods and
older failure notices keep the manual sign-in guidance. Proactive auth-status
badges are not inferred from missing notifications or offered by this recovery.

### 4. Tools as MCP, served in-process

Hotline's own teammate tools (search the thread, chapters, message a teammate,
react, ring, schedule, ask the human) are one MCP server hosted in-process
on `rmcp`. Hotline Agent gets its workspace tools natively plus every MCP
server the teammate's policy grants, connected by Hotline as the client. A
child driver is handed the same list, Hotline's server included, in the form
ACP takes. One tool surface, one policy, one ledger.

`read_thread(thread, after?, limit?)` reads a teammate's own thread from its
beginning, in folded log order, with full events and an event-id cursor for
following pages (50 events by default, at most 100). A call's thread **is its
transcript**, including the spoken and written versions of replies and each
tool call in its own position. Search hits and posts name the same key and
say this explicitly, so the home agent can read what “like we said on the
call” refers to. Both drivers use the same lease-checked handler; ownership
comes from the thread's parent, or membership for a pair. The window shows
a call's speakers and tools inline, with the written version available when
it differs from what was spoken, and keeps the composer for continuing it.
No tape events or segment layouts change.

The global MCP configuration is the operator's gateway. New teammates get
no gateway servers; the operator grants selected servers or all servers on
each teammate. All includes servers added later. A saved choice is preserved,
including on import; a missing or invalid imported policy grants nothing.
Reach governs local workspace tools, while an MCP grant authorizes that
server's own capabilities and permissions. The shell sandbox does not confine
granted servers. These are standing choices, without per-call approval cards.

Teammate collaboration uses the same capability boundary. A teammate asks
another to work without a card when the other has no more access than it
(the whole machine is more than its own folders): the receiver can do
nothing the sender could not. Up in access, the person is asked each time,
by a card in the sender's chat: "Goldie is asking Huck for work", "Huck has
more access than Goldie and works with its own access: your whole Mac.",
with Allow (this request only), Always (this direction, where the recipient
stands) and Deny. A recipient on another agent sets its own access, which
Hotline cannot see, so asking one raises the card too, unless the sender
has the whole machine: "Huck runs on Codex and works with its own access."
The card is answered from the Needs you line by the message box, in any
conversation on any desk the window shows, and its own conversation keeps
one quiet line (task-577). Always is one `collaboration_informed` record for the
direction, with the recipient's footings it covers; it survives rename and
restart, and only the person takes it away (below).
Revocation clears waits and queued work. An authorized reply does not grant
the reverse direction or any third party. Discovery gives any caller only
public teammate names and ids.

A card a teammate raised to ask the person is the teammate's to take back.
`request_human` returns the card's id, and `withdraw_request` supersedes the
caller's own pending card as `withdrawn` and delivers nothing; a card that is
neither answered nor withdrawn expires after two hours, or the up-to-a-day
`wait_hours` the teammate chose, and the teammate is told once. A forgotten
card otherwise kept the teammate reading "needs you" on the phone for as long
as it stayed up. The card carries `expiresAt` so the choice survives a
restart. The status and the field are additions to the `human_action` event:
every tape the importer brings over still reads as it did, and a card without
`expiresAt` lives the default from its `ts`.

Whatever a teammate says somewhere other than its DM reaches the DM through
one door, `Room::post` ([ADR 0008](adr/0008-one-agent-thread-layer.md) §3):
a call's summary and its `post_to_chat`, a job's report, final word or
reminder, and every file `send_file` or `generate_image` sends, from any
thread; a job's file is its turn's one post. Each is one `agent` event stamped with where it came from, in
two optional fields: `from` (the thread and its kind, the shape a delivery's
`from` already has) and `scheduled` (the job, the shape a user event's
`scheduled` already has). They replace the `call:<id>:` event id and the
"From the call: " text prefix, which the window now draws from the stamp. Both
are additions to the `agent` event and written only when present: a tape
written before them has neither, the importer copies it unchanged and reads
it as it did, and it reads an agent event that carries them, which the
previous edition never wrote. A post reaches the person as a reply does,
except from a call they are on. The home agent is not woken by a post the person asked for (a call, a work
thread, a job); its live session is handed the post ahead of the person's
next line, and a session that starts later reads it from the tape with where
it came from.

An agent asks for that door with `post_to_chat(text, wake?)`, one of
Hotline's own tools, which Hotline Agent calls in process and an ACP child
over the desk's MCP server, so a quiet job on either driver can be heard. It
is listed in every session but a subagent run's and gated by the handler,
not the model: a work thread, a pair and a job may post, once a turn, and so
may the DM's quiet turn, one its inbox woke (for new items, or to offer
what it set aside) that the person has not written into; the DM's own turn and a subagent run may not; `wake` hands the post to
the DM on a turn of its own when an arm needs the home agent to act. The
rows are in [security.md](security.md#posting-to-the-chat-from-any-thread-adr-0008).
It replaces the quiet run's `tell_person`, which only Hotline Agent offered,
and the per-turn arming behind it.

HTTP MCP servers may opt into OAuth 2.1 in the gateway. Hotline follows
protected-resource and authorization-server metadata, requires authorization
code plus PKCE S256, and uses the advertised DCR endpoint when no saved or
configured client exists. Credentials and registration secrets stay in the
private vault, bound to the server URL and issuer. Hotline Agent uses rmcp's
refreshing client; ACP receives a capability checked loopback proxy so its
child process never sees OAuth tokens. The page the browser lands on after
sign-in is one escaped card under a Content-Security-Policy that loads
nothing but its inline style, with no script. Where sign-in connects is
decided by the server's own address: one on the internet reaches public
addresses only, one the person runs on this computer or their network
reaches private ones too
([security.md](security.md#where-an-mcp-servers-sign-in-may-connect)).
Operator sign-in does not alter a
teammate's MCP grant, and sign-out invalidates live sessions before clearing
the vault record.

A step a teammate takes is said in a few words wherever a turn is shown at a
glance (the work card and the peek on the desk, their twins on the phone):
`said` on each tool event on the tape, worked out once by the core as the step
is written (`hotline-core/src/glance.rs`). The agent's own description of a
step wins when it gives one (Claude's shell tool writes one beside every
command, passed on as `Update::ToolSaid`); Hotline's own tools are said from
`HOTLINE_TOOLS`, the one manifest of their labels, and a tool added without a
label fails `every_hotline_tool_has_a_label`; anything else is said by its ACP
kind, the connected service a tool belongs to, or the program a command runs.
The windows only group a run of one kind into a line and count it, so the desk
and the phone never keep lists of their own.

The facts a glance shows beside the words are recorded on the same event when
the step finishes, never fetched or guessed afterwards: `endedTs` (how long it
took), `sources` (the web pages a fetch, a `curl` or the teammate's browser
opened, and a web search's results, marked `found` when the search only
listed them and not when its tool hands the model their content, each as the
step's own output named it, a page title only when the tool wrote one; see
`glance::sources_of`), and on each changed file the lines its diff `added` and
`removed` (`hotline_support::lines`), counted from the two versions the tool
showed. A step without one of them shows without that fact.

Outcomes, not work (epic-42, approved by George 2026-11-12). A teammate says
three things in one voice: an opening line that fits the ask (the house style
in `session/pacing.rs`, skipped when there is no wait), what it is on
(`activity {type, message?}`) and what came of it (its reply, and
`outcome {type, message, state?, id?, ended?}` once for each thing left
behind). The conversation shows only those, and the desk writes no words in
the teammate's voice. Each call is an `activity` or `outcome` event on the
thread it was made in, so they survive a reload and an older client skips them
as unknown kinds. The composer's mark moves by the declared type and shows its
message; with nothing declared it moves by the tool in use and says the
desk's plain account of the turn (below); under a
reply the line lists the turn's outcomes (failed first) and its time, and is
the one press into the path, where steps sit under the activity they happened
during. An open outcome is rewritten in place by the teammate, by its `id`:
updated, closed as what it became, or `ended` with nothing left behind; it is
looked for on the calling thread and then the main conversation, so a job can
close what the conversation opened. The desk closes nothing by itself yet.

After George's first run of it (2026-11-12): a thread's line in the
conversation is the job and what it is doing or how it ended, with no kind
word ("Helper", "Command"), which stays in the opened thread's header, the
Threads list and the row's accessible name. A turn held open only for its
subagents still reads as done everywhere (no Interrupt, no beat, a line sent
goes into the turn), but the mark stays in the composer at rest beside the
last words the teammate declared in the turn: parking writes no `turn` line,
so the declaration stands until the turn truly ends or another replaces it,
through the lines the person sends while it waits.
The house style asks for that wait to be said with `activity` and not in the
chat, for no word when a helper reports until there is an outcome, and for
outcomes and replies written for a person (no process ids, raw paths or
commands to run unless asked).

What started the turn decides how much is said (George, 2026-11-16, the
reply-rules page). A teammate doing dev work sent fifteen replies in two
hours, ten of them set off by work coming back rather than by the person, and
two only saying nothing had changed: the house style read a return as
something to reply to. Now it tells the two apart. A return (a helper, a
command, a thread, a colleague) is material for the job, spoken to only when
it gives the person what they asked for or needs them, and otherwise the
teammate writes nothing and the turn ends with no bubble. The two sizes are
named: an answer is as long as the question needs, a report on work is a
receipt of one message, two at most, with the rest under the reply and in the
thread the work ran in. A failure is always said, something not checked only
when it changes what the person should do, and the closing line of what is
still running or what comes next is gone. The lines that wake a teammate (a
command that ended, asides or inbox items heard while idle) say the same, and
a person on the phone is read a sentence or two. At the moment work comes
back to a teammate nobody is waiting on, Hotline adds one line of its own
with the facts the standing text cannot know (it came back by itself, how
many messages the teammate has sent since the person last wrote, the phone)
and the rule in a sentence (`session/returns.rs`); a result that lands while
the teammate works on the person's request gets nothing. One return is the person
writing: their own answer to a page, a form or a card, which can come back
through a command Hotline cannot see into. Read as work that came back, it
had the teammate act on the person's marks without a word, so the texts name
it, and it gets the opening line or a reaction before the work.

A turn that returning work starts is quiet (George, 2026-11-16). On Claude
Code the texts helped less, because Hotline sends it nothing when its own
program wakes it, and an empty answer is followed by a line its harness
makes it write. So Hotline decides, not the model: a line of Hotline's that
work came back begins, work the agent began by itself, and the rest of a
turn after it replied and parked are quiet, as the inbox's turn is, and the
teammate reaches the person with one `post_to_chat`. The texts say so in
the teammate's terms: what it writes there is not read, and the post is how
the person hears the job is done, a decision is theirs or something failed.
The danger is the job's most important message, "done, here is what you
have", written as words instead of posted. Those words are kept, marked
`said`, and the turn's existing line opens a path that shows them whole:
no new element in the chat, and nothing silently dropped.

Reactions, both ways (George, 2026-11-16): "When I send a thumbs up it
doesn't always need a reply", and a follow-up mid-turn that is small can
have a reaction, "tricky though to not make that the default". So the house
style allows a reaction only for the opening line or a bare acknowledgement,
only where Hotline says it is enough or after a go-ahead, never for
anything the person must read, never beside a reply and never for
everything; and Hotline says it is enough in two marked moments: the
person's emoji alone (a reaction, no reply needed) and a line said while
the teammate works (a reaction for what changes nothing, words now for a
question or a change). An answer said mid-turn is chat even when tool calls
follow it, since the narration rule had taken it for narration by its
place.

Silence during the work, but never a lost reply (George, 2026-12-14). Two
reports showed the narration rule hiding what the person needed: a
Copilot teammate's draft, written before the `outcome` the house style
asks for and followed by an empty completion, ended its turn with no
bubble; and a Claude Code teammate's sign-in link, followed by `activity`
and a tool that waited for the sign-in, stayed in thinking for the whole
wait. Narration between steps still stays out of the chat, but Hotline's
bookkeeping calls (`activity`, `outcome`, `react`) never turn the line before
them into narration; a tool that shows the person something says the line
that introduces it; a message with a web address is said at once, the one
place the rule reads the words; and a turn the person waits on that ends
having said nothing since its work began says its last line after all,
under that line's own id so it is read once, or leaves the notice
"Finished without a reply." Nothing is asked of the model and no request
is added (`session/narration.rs`, [sessions.md](sessions.md)).

Work for the person never ends with its report unread (George,
2026-12-15). Three times in one day a Claude Code teammate's own helper or
background command finished, the teammate checked the work and wrote the
person a reply, and the person saw nothing: the turn was quiet, Hotline's
note on posting never reached the agent, and every word was kept as the
turn's path; after a `send_file` only the caption arrived. The fix is
Hotline's, not the agent's: a quiet turn of work coming back (a command,
a thread's post, the agent's own work, the rest of a parked turn), for the
person, that ends without a post in words has the lines it ended on after
its last tool written as chat under their own ids, and pushed as any reply.
The inbox's quiet turns, pick-ups, asides' wakes and a colleague's work stay
silent, a post stays the turn's one say, and the rule reads position, not
words ([sessions.md](sessions.md#a-quiet-return)).

Each line from the person carries the authenticated socket's app. A
remote desktop also records its name in the optional `clientDesk` field
on the user event. Old tapes and untyped pairings keep their old meaning.
Only a local desktop line permits opening a browser on this machine.

The bar is never bare while the teammate works (George, 2026-11-13). A
mark with no words beside it read as broken, most of all through a long wait
on a helper, and most turns on every harness declare nothing. So the words
are the roster row's `activity`, worked out once in the core
(`activity_line` in `wire/roster.rs`) from what the desk already has, never
from a clock: the teammate's own words from `activity` first; else, while it
works, "Getting started" until the agent has given anything back (read the
line, or written a thought, a reply or a step), "Working on it" while a step
is in flight, and "Thinking" between steps, as it reasons or writes; and while
the turn is over or held open only for its helpers, the words it last
declared in the turn, else "1 helper working" or "N helpers working", gone
when the last helper is. Working is one reading of the session on both sides
(the core's `working`, the window's `isWorking`), so the header's beat and
the bar cannot disagree. A line the person sends mid-turn begins its own
part of the turn only once the agent has read it, so what is said of the
work still going on is not wiped by a line waiting behind it. The rail, the
phone's row and `list_teammates` read the same row, so no tool's title or
command is shown there any more. A thread pane, which has no row, still says
only what the teammate declared in it.

A face blinks only while its teammate works (George, 2026-11-13). Motion in
the window means a true state, so the blink is not decoration: in the team
list, the pins and the head of the conversation's menu, a face in a style that blinks shows its eyes-shut picture
for a moment every few seconds exactly while `isWorking` holds, and is still
when the teammate is idle, stopped, waiting on its helpers or waiting on the
person (a card waiting on you is a stare, as the mark stops blinking in
`blocked`). The core keeps the eyes-shut picture beside the face as its
`shut` pose; the window stacks the two pictures and shows the shut one with
a stepped CSS keyframe, which wakes no script and, measured in WebKit, costs
a quarter of what DiceBear's own animated SVG does and lets the GPU process
drop its buffers between blinks. Each face's rhythm and phase come from its
teammate's id, so faces never blink in step. A face that blinks leaves its
dot steady, the pin's and the pill's, so one thing moves on the face; a face
with no pose keeps the beat. The header's face and the composer's mark both
move while the teammate works (George, 2026-11-13): the face says who is
working, the mark what it is doing, and the mark is unchanged. The call
card's face and the faces in the conversation's lines stay still. With
Reduce motion on, nothing blinks.

A face is drawn, and a model spends nothing on it until the person asks
(George, 2026-11-14). Setup's Picture is the desk's seeded face, the same
for the same teammate, and nothing follows it: the quiet job that had the
teammate compose its own face a few seconds later is gone, because it spent
a turn nobody asked for. Asked for a new picture without saying which kind,
a teammate that has `generate_image` asks in its reply whether the person
wants a drawn face or one made by an image model (`ask_question` is yes/no,
so it is no card); one without the tool draws and does not mention the
other. A change to the drawn face, or a kind named, is not a question.

Then (task-448, George 2026-11-12): a helper's or a command's row between the
ask and the answer is path, not outcome. It repeated the composer's threads
count while it ran, was pushed up as the person kept talking, and stood
afterwards as a "Done in" line that meant nothing. So a run's link draws no
row: while it runs it is in the threads count, and afterwards it is in the
path of the turn that started it, where it started, helpers started together
as one line ("Started 4 helpers") that unfolds to each and opens each with
Back to the path. A failed one marks the line under the reply, the one
place the desk adds words of its own there, because a failure must not be
missed and has nowhere else to show. Work threads, pairs, calls and jobs are
conversations in their own right and keep their rows. A subagent is a
"helper" wherever the person reads it; the code and the wire keep subagent.
This is a drawing change: the tape and the wire are as they were.

A helper is one concept whatever the agent calls its tool for one (George,
2026-11-12, task-449). The ACP driver keeps an agent's own launch of a
subagent under Hotline Agent's kind, `subagent`, from the agent's name for
the tool and not its title, and the call that sent a command to the
background as `background`; a glance says them "Started a helper" and
"Started a command". The path drops such a start, done, when the turn has
the helper's or the command's own line to stand for it, and keeps one that
failed, which started nothing. Hotline's own tools called through an
agent's MCP client are known the same way, so Codex's `activity` and
`outcome` are the lines they wrote and not steps.

A reply's sources are back on the line under it (George, 2026-11-12): of
"how it got there" they are the one part someone who does not code cares
about, and for an answer of fact they are the evidence. They are not
outcomes, since nothing was left behind, so they carry no outcome mark and
sit after the outcomes and before the time, as a stack of the sites' icons
(three, then "+N" for the other sites) named in words for the pointer and a
screen reader. A source is a page the turn opened (George, 2026-11-12;
`sourcesOf` in `ui/src/turnFacts.ts`), in the order it first opened it: a
fetch's page, a `curl` or `wget` command's, and a page its browser went to.
The browser is the computer's (`computer__browser`, `mcp__Computer__browser`
through an ACP agent), whose answer says "navigated to <address>" or "opened
new tab at <address>", and the desk's (`browser`, `mcp__hotline__browser`),
which heads every answer with the page it is on; a click that names no
address opened nothing that can be told. A step written before the desk
recorded a browser's page is read for it from its answer, as a fetch's from
its title. A search whose tool hands the model the pages' content read them,
so its results are sources: Claude Code's `WebSearch` (a `fetch` step titled
`Search "<query>"`) answers with the links and then what it drew from those
pages, where Hotline's `web_search` hands back each result's title, address
and a preview of at most 300 characters, a listing. The desk writes Claude's
results unmarked, and the window reads one an older desk marked `found` the
same way, by the step's title and kind. What a search only listed is no
source, as it is not evidence for the answer: the search's own line keeps it, its count of results ("6
results") and, opened, each result with an eye on those the turn opened; a
listing's title still names a page opened without one. A page on this
machine or the local network is not a source: 127.x, `localhost` and
`*.localhost`, `::1`, `0.0.0.0` and `*.local`, the phone's rule
(`localAddress`); nor is a `file:` page, a local file or a search's query.
The "+N" counts sites, where the desk's caption before 0.48 and the phone's
count pages, because the stack is one icon a site and its words name sites. The
path lists them first, by name and link, in the pane and where it opens in
place in a thread. The composer's slot stays the mark and the teammate's
words: no site icons there.

The line under a reply reads as one run from the left (George, 2026-11-13,
0.49.1): its outcomes, its sources, then its time and the chevron straight
after, a dot between each, as the phone's line has it. Before, the time sat
at the column's far edge, and under a turn with nothing else to say a lone
"43s ›" stood away from the reply it was about. The press hugs the words,
as the conversation's other quiet lines do, and the time wraps with the
words before it rather than alone on a row (`inline-lines.css`).

Sends in a turn the person reads are told in a bubble, and their inbox rows
fold into the turn's activity line (superseding task-505's standalone sent
row in the chat). When a teammate sends or sorts in a turn the person
started or a quiet turn that posted a bubble, `inbox_sent` and
`inbox_sorted` draw no chat-level rows of their own: they live inside that
turn's `Steps` when opened (at the place they happened) and under Inbox in
the turn's path pane. The teammate says in one short line what it asked and
of whom, the turn keeps its normal activity line, which says what it read
and sent ("Sent a message"), and a bubble woken by a colleague's message
keeps its "From Timo's message" line. A quiet turn that posts nothing draws
nothing: George ruled on 2026-11-21 that the chat never shows a standalone
"Inbox" line (superseding task-494's "Inbox · read 3, sent 1" run).
It is the window's drawing; the tape, the wire and the phone are unchanged,
since the phone has no inbox rows yet.

A teammate that waits on its helpers is one phone notification per ask
(George, 2026-11-13, 0.49.1). A four-helper job pushed what the teammate
said as it started them and again as each reported, four or five
notifications for one question. The push now waits for the turn's true end
and carries the last thing said in it; a call still hears each line when it
is said, and a card that needs the person is still pushed at once
([sessions.md](sessions.md#a-turn-left-open-for-its-subagents)).

### 5. No fleet in the first version

The mesh, admission, membership, replication and hop are a quarter of Hotline
and the least felt in daily use. They are not ported. When moving a
teammate between machines earns its place, it is shipping its streams and
starting the session elsewhere, designed then on the log.

What did earn its place is narrower: two desks the person links so their
teammates can talk ([Linked desks](#linked-desks)). Nothing is replicated
and nobody moves; each desk keeps its own teammates, and a message crosses.

### 6. One process, one language, a thin shell

`hotline-core` is a Rust library with no Tauri dependency and every behaviour
in it. `hotline-app` is the Tauri 2 shell: the window, the desk door, the
menus. The window remembers its size, place and maximised state, and posts
a desktop toast when a teammate finishes or blocks while the window is not
focused — the first through a plugin, the second through a plugin on Linux
and Windows and through the notification center on macOS, where a click
comes back as an event and the toasts thread by teammate; the judgement is
the page's either way. The window
is built fresh in Phase 1 against the generated contract and the
subscription wire; `../hotline/src/mainview` is the reference for which
screens exist and how they behave, and a component is lifted from it only
where that is cheaper than writing it. Bun and Node exist only as the UI's
build tools; nothing runs on them.

The window's shared thread store keeps raw streaming text privately and
publishes whole reply bubbles, every growing thought, and the presence of a
reply even before its first bubble is whole (the mark reads that as writing).
A frame that changes none of those wakes no reader. Queued words and the
durable event that settles them publish together; only the raw fold settles
bubble remainders, so a hidden final paragraph cannot be lost. Live timestamps
are fixed on first arrival. Cadence still controls when whole bubbles appear;
header controls and work-card follow layout do not rerun for unrelated body
updates. `ui/tests/streaming-store.test.tsx` exercises this subscription boundary
and the final rendered reply, alongside the pacing and cadence tests.

Room-wide picker and inspector metadata (backend names, model efforts and
voice capability choices) shares in-flight and settled reads within one desk
connection. Room credential/model events, settings changes other than the
last-used model, and reconnect snapshots discard those reads. An unobserved
room reloads before serving them again; a replaced endpoint or token owns a
new cache. No credential read or persona computer status enters this cache.
The latter still refreshes per teammate and on its existing timer.
`ui/tests/room-reads.test.tsx` measures twenty teammate selections: model
efforts 10 → 1, backends 20 → 1, voice status 20 → 1, capabilities 20 → 1,
with computer status unchanged at 20. It also checks mounted invalidation,
remote desk isolation and late replies.

Providers use Rig's native clients for inference. Rig also signs ChatGPT and
Copilot in and refreshes them, through Hotline's own token store over each
login's directory (`providers/rig_login.rs`): ChatGPT's record is the
`auth.json` it has always been, and Copilot's is `copilot.json`, into which a
login made before Rig 0.45 is moved once from its `access-token` and
`api-key.json`, those removed only after the new record is written. Both
records use the vault's `CredentialFile`: plaintext moves to the configured
credential store on first read, verified before a reference replaces it. A
failed migration preserves the plaintext and refuses its use; it never
falls back from the keychain to a file. One
authenticator per credential serves turns, voice, image generation and
discovery, sharing one refresh and one in-memory token, and the store locks
each record file, never a provider, for any other authenticator over it (a
sign-in), so a rotated refresh token is spent once and a Copilot device flow
waiting on a person holds only its own login. Their models go through a
transport (`providers/outgoing.rs`) that signs each request with the live
token as it leaves. OpenRouter offers pasted keys and browser PKCE
sign-in; Hotline exchanges the code for a private API key and hands that key to
Rig's OpenRouter client. Ollama Local takes a server URL, while Ollama Cloud
takes an API key for `https://ollama.com`. Both use Rig's Ollama client for
native chat and model discovery. A discovered list belongs to its connection,
so replacing a server or account cannot reuse another connection's list.
Grok offers subscription device sign-in alongside xAI API keys. Hotline uses
the OAuth device flow and a private token store; a shared refresh lock keeps
teammates from spending the same rotated refresh token. Rig's xAI client
still owns inference, with a bearer-refresh HTTP client that retries a 401
once and never falls back to an API key. A 401 or 403 on a ChatGPT, Copilot
or xAI sign-in is checked against that sign-in's model list before the card
goes out (`Failure::checked_against_sign_in`, once per provider a minute):
if the list answers, the card says the provider is refusing requests
(`provider_refused`) rather than asking for a sign-in that would not help.
Z.ai Standard and Coding Plan are
separate API-key connections using Rig's native Z.ai endpoints.
Custom OpenAI-compatible connections have stable, separate provider ids, a
name, base URL, optional key, API choice, and an editable model list. Rig's
native OpenAI Responses and Chat Completions clients own inference and model
discovery, on a dialect of the connection's own that makes bearer
authentication optional and keeps Rig's catalogue of OpenAI's models from
describing a model that only shares an id with one of them. Inference runs
over a thin transport (`providers/compat.rs`) that repairs Responses frames
compatible servers send more loosely than OpenAI (missing sequence numbers or
item ids and statuses, a float `created_at`, echoed `instructions` items, an
empty `error`) before Rig reads them. Keys are privately bound to the exact
endpoint, so editing a URL requires explicitly supplying or removing its key.
Discovery fills the form without changing a saved connection until Save.
Provider discovery supplies current model IDs wherever Rig has a supported
listing client, or Hotline reads the listing itself where Rig drops what a
model is for; each listed model gets one kind and the chat picker keeps the
chat ones. The bundled models.dev snapshot enriches exact provider/model
matches with metadata; it does not gate newly discovered IDs. Manual model
IDs belong to the existing connection and survive refreshes and releases.
Unknown metadata remains unknown. Refresh changes the available list, never
the selected model, connection endpoint, or credentials. Persisted connection
data is separate from the application's bundled snapshot.
Claude subscription access stays with Claude Code through ACP.

Application updates follow Prism's Tauri updater: a six-hour GitHub check,
brief notes in Settings, and user-triggered signed download, install and restart.
Installer-specific manifest keys preserve the installed package format. The
core has no Tauri dependency; it provides an idle restart lease so the desktop
cannot discard queued work or race a new turn. A held lease pauses admission
and leaves due schedules durable; dropping it after failure resumes the room.
User data stays outside replaced application assets. Development builds never
check or install updates.

### Voice calls: desk first, teammate second


Turn by turn attaches to an agent thread (ADR 0008 §5). A new call has a
Call thread; `voice.call_start.thread` attaches to an existing work or call
thread owned by the selected teammate. Both use the work-thread occupant,
`Room::thread_agent` and `Room::run_queue`: one queue, independent revocable
lease, tools and checkpoint restoration, on Hotline Agent and ACP. Spoken
lines never enter the home DM. Hang-up detaches speech and leaves accepted
work running; only the turn in flight at hang-up posts its completed reply
as one chat message, and only if this call has not already delivered a result
or file to chat. Otherwise the closing note accounts for its late reply.
Replies over 900 characters or three paragraphs post
a short subject-first summary, with the full text kept on the call thread;
if summarising fails, a short notice points there instead. Later typed turns
stay on the thread unless they explicitly post. Calls and work threads
can be continued by text and called again.

Two minutes after hang-up (`CALL_CLOSING_DELAY`), once all the run's queues
are idle, the chapter summariser writes one subject-first account of the
discussion, decisions and finished work. A new call to the same teammate
invalidates the pending note, including one being generated, and retains its
source threads for the next note. One post links every source thread through
optional `from.sources`; older readers still use `from.thread`. Each source
then parks. These additive fields leave tape segments and the importer unchanged.
The summary receives the results already delivered to chat. Interrupted speech
or clipped model context is never evidence of a missing written result; a note
claiming a result was cut off is replaced with a factual pointer to the results.
A notice in the thread marks the covered interval by log position, so a later
note includes only new work even when timestamps tie. New input during the
summary causes it to be retried before publication; queue admission and final
parking share a gate. If no summariser answers, the post explicitly says so
and links to the transcript. The front's Digest and five-minute summaries
are gone. Live voices use `tell_teammate` to put the person's words, quoted,
into the main conversation, or `start_helper` for a work thread of the
teammate's that reports to the chat (ADR 0008, amended 2026-12-07). Reads
still run beside them. `stop` ends one helper, the main turn or all. Speech
from both sides and each read/work tool are written in order on the thread.
Live text is buffered until completion or a work boundary; repeated updates
still fold by id. An interruption keeps the generated text before its cut
notice, and hang-up or provider loss flushes any remaining text. The clone's
agent messages never become call speech: its tools remain tool entries and
its completed answer is one `Work result` tool entry. Only the answer after
the last tool is offered to the live voice; the clone's opening is never
spoken. The actual voice response is recorded under its own speech id.
The clone posts drafts and files with a subject, then returns a short spoken
result. GPT-Live's client delegation uses this same work tool, without a
call-assistant delegation loop.

The call's chat row reads parked once its thread parks. The roster carries
`workingCalls`, the call thread ids with a turn in flight, so the row says
running only during a turn; an open thread between turns reads open.

Posts carry optional `from.title` and `silent` fields. A post made while the
person is on that thread's call is kept silently even after hang-up; later
posts update the preview, unread rail and notifications. These fields are
additive, leave the segment layout unchanged and are ignored by older tape
readers, including the reference importer. Replies to a post route to its
source thread. A fresh home-chat line stays with the home agent, receiving
all posts since it last spoke and source thread ids for its reading tools.

A call belongs to one owner connection and its selected desk. The desk is the
primary entry point; an optional teammate target uses that teammate's standing grants and its
call thread. Call and utterance ids correlate replies,
so unrelated work or an old reply never speaks on a direct call. Hold, hangup,
interrupt and connection revocation cancel voice input and output; an agent
instruction already accepted by the session keeps working.

Audio remains the default input for existing clients. It requires a
transcription provider, a connected one or a model on the desk, and accepts
whole WAV/AAC clips, or negotiated PCM.
An owner with `voiceTextInput` may request `inputMode: "text"` on `voice.status`
and `voice.call_start`; the latter echoes that mode and advertises only
`text/plain`. This mode resolves speaking independently of transcription.
The phone commits one finalized on-device transcript with
`voice.text {callId, seq, text}`; partial recognition never becomes an
instruction. Empty or oversized text, repeated sequences, another input mode,
hold and an unfinished preceding turn are refused before work is queued.
There is no remote STT request or STT budget reservation for device text.
Dispatcher and speaking costs keep their existing budget and ledger rules.

A conversational call answer is said once: its `<spoken>` words are also
its written record. Only a result speech cannot preserve needs a standalone
`<written>` version. The core recognizes code, tables, links, sent files,
lists of four or more items and write-ups over 120 words, and posts written
results through `Room::post`. Short conversation does not generate a second
chat message. The existing in-flight hang-up post and one closing note remain.

The core permits a contextual chat pointer at most once in three caller turns.
The teammate streams its own opening without a pointer; once the result is
known, the narrator can add a brief pointer in its own words. No stock phrase
or fixed word cap is requested. Turn by turn and narrator instructions carry the
turn count, last pointer turn and three recent generated spoken lines; live
voice receives the same state. Reservations count even if speech is cut or
generation fails, conservatively avoiding a repeated reminder. A conversational
turn never reserves one. Generated speech remains distinct from proof of hearing.
The optional `spoken` field and tape segment layout are unchanged.

Turn by turn speaks the teammate's own opening as it arrives, always cutting
its first piece at a clause break once the opening sentence passes six words,
including an untagged prose opening, and streams the spoken reply. It never
waits for a rewrite before saying that opening. Ordinary turns stay silent
while the model responds; only after 8 seconds of unexplained silence with no
speech emitted yet does the core send one warm, wordless WAV on the ordinary
clip wire, to desk and phone alike. Only an audio clip suppresses that cue,
not text awaiting TTS. There is no repeating client chime, stock opening
acknowledgement or repeating canned progress line. Before multi-step tool
work, the teammate states its action and a coarse size (*a moment*, *a couple
of minutes*, or *a while*) and works in silence. With `voice.acknowledge`
on, the desk's fast model names the request in the teammate's voice instead,
asked for beside the hand-off so the turn never waits for it, and the
teammate's prompt says so and asks for no opening of its own; the line is
dropped if the teammate speaks first or it is not ready 4 seconds after the
person's last word. Once per turn, 90 seconds
after it last spoke (or after the cue, when it went straight to its tools),
the core leaves it one overrun note asking for a sentence of real progress.
The note is `Driver::note`, not a steer: it bumps no steering revision, so a
wait, a model request in flight and a queued tool call go on, and Hotline
Agent reads it after its next tool results; an ACP agent takes it through its
steering extension at its next step. Hold, a cut-in or the turn ending leave
no note, and it never repeats. The desk window's recognizer ends a turn after
1.2 seconds of pause, or 0.55 seconds when an English draft ends in `.`, `?`
or `!` or is at most four words that do not lead into more; other languages
and audio-only calls keep 1.2 seconds.
Interruption cancels queued speech as before. Live work that has no spoken
version can still be rewritten before the live model says it.

The live model is the teammate: its name and goal (including manner), up to
4,000 characters of chapter context and 32 recent chat lines within 12,000
characters. The prompt teaches the kinds of turn, fresh lookups for state,
code and results, short answers and an explicitly requested longer answer.
Call-state refreshes replace the instructions through `session.update`, at
turn/tool boundaries and when durable state changes (checked every half
second). They include budgeted call speech, interruption notices, running
work, eight recent already-said lines and eight confirmed chat posts from
this thread. All injected prose is scrubbed as the starting context is.
The prompt and tool framing forbid relay language and repeated acknowledgements;
the fixed spoken regression deck checks all three live models when credentials
are supplied. Speech-to-speech audio cannot be filtered before it is heard.

A finalized transcript that is wholly a goodbye speaks `Goodbye.` and ends
either kind of call. Audio goodbye still requires enough genuine audio to
avoid a tiny hallucinated farewell. Replies use progressive independently
playable clips when negotiated, with ordinary whole-clip output preserved.
Clients cannot silently switch a text call to a paid audio provider; input
mode stays fixed for that call and a fallback requires an explicit new call.

The desk can also hear on its own, so a person on Windows, Linux or a
headless server, or a phone calling it, need not send what they say to a
provider. It is sherpa-onnx with NVIDIA's Parakeet transducers: one C library
with onnxruntime linked in statically, prebuilt for every platform Hotline
ships, where whisper.cpp would mean building C++ in every job and a model that
is slower on a CPU for the same accuracy. The same library runs Whisper, for
the languages Parakeet does not hear, and Moonshine, so a second engine is
never needed. A transducer is told the names it should expect (teammates',
the person's own words) with each utterance, rather than its transcripts
being corrected afterwards: a correction can only guess at a word the model
already lost. A model is half a gigabyte, so it is
never bundled: the owner downloads it once, each file pinned by hash at one
Hugging Face commit, never at an address that can be uploaded again, and
until then nothing is installed. An installed model is automatic's first
choice for hearing, before any paid key, because it is free and private and
was the owner's own act; it costs zero in the ledger.

Grok subscription speech is a separate, explicit provider choice backed by the
stored xAI login. Automatic speech keeps selecting API providers. A missing
login or subscription refusal returns an error; it never selects a paid speech
fallback. Subscription STT and TTS record zero estimated paid API spend, while
the desk dispatcher and agent work retain their ordinary spending rules.

### Interruptions describe playback, not generation

A live model keeps the desk's microphone open while it speaks: confirmed
local speech onset stops playback before waiting for the wire, and live
audio remains muted until the caller's next transcript arrives. Turn by
turn does not listen while a reply plays. The desk window lets go of its
recognizer, or ignores its microphone, from the first clip until playback
ends, and a tap (Cut in) is the way to interrupt. Echo cancellation in the
browser's capture and the Mac recognizer's voice processing did not keep a
reply on a speaker from being heard as the person and cutting itself off;
a realtime model handles its own echo, the pipeline cannot. Late clips from
a cut Turn by turn line are discarded. Interrupt by speaking, on by default
and only where this Mac's analyzer hears the call, listens over the reply
again without letting energy cut it: a voice only pauses it, and only words
the reply did not say interrupt it, through the same `voice.interrupt` as a
tap ([design/voice-interrupt.md](design/voice-interrupt.md)).

An interruption writes a notice on the call thread with its speech id. When
the client reports where playback stood (the last clip begun and how far
into it), it says which sentences were heard in full, which never began, and
the one cut, with a cut point that is exact only from a voice's word timings
and otherwise labelled an estimate from playback time: elapsed audio does
not establish a word boundary, so it is never offered as one. Without a
report it carries the whole generated line and says where it stopped is
unknown; a live front's played milliseconds are given as such. The notice metadata is additive; older readers keep its text, and the tape
segment layout and importer are unchanged. The written reply remains intact.
The next Turn by turn thread turn gets
the interruption as playback context, separately from the saved caller text,
and live providers receive truncation or interruption context. Cutting a
streamed reply also prevents its late completion from starting speech again.
The phone uses the same wire commands; its client-side onset and speaker
checks are a separate task-206 verification, not established by desk tests.

The Grok Voice and GPT Realtime socket adapters leave VAD in charge of
committing caller audio and starting its answer. From `speech_started`
through `input_audio_buffer.committed` until the automatic `response.created`,
a late tool result or line to say adds context without sending `response.create`.
The automatic answer consumes that context once. Playback truncation after
provider-detected speech does not send a second cancellation; a tap without
provider-detected speech still cancels active generation. No interruption
clears or manually commits the microphone buffer. Boundary traces identify
the socket session, elapsed milliseconds and turn state without audio,
transcripts, tool contents or provider identifiers. They show whether a stalled
turn reached speech stop, commit and response creation; scripted ordering tests
do not establish real-provider VAD timing, which needs the Linux audio QA pass.

Live work admission also checks the caller's finalized words. English dictation
opened by “draft”, “say” or “write” and ending in a dangling connector, article
or verb (such as “saying that” or “the fog horn should”) stays unfinished across
provider turns. A `tell_teammate` attempt receives a silent wait result, even if
its arguments invent a complete sentence. Silence alone never releases it;
caller continuation closes the phrase, and the front requests the complete
work again. Stop remains available. When a tool beats transcription after
speech onset, admission waits for that transcript. This is a bounded lexical
check, not a general sentence parser; complete requests keep ordinary latency.
Scripted fronts prove the four-second pause on both Grok Voice and GPT Realtime;
real microphone timing and other languages still require audio QA.

### A transport drop holds the call for twenty seconds

A lost client socket holds its call for twenty seconds. Replaying the call
subscription from the same paired device resumes the existing call and thread,
with one “We're back on the same call.” line. A different device cannot take
it over, and another subscription does not transfer an active call's lifetime.
Revoking the pairing ends the call immediately, including during the hold.
Expiry uses the ordinary hang-up transition, so S5 detaches voice and preserves
ongoing thread work and its closing note. An explicit user hold stays held on
reconnection. The window shows Reconnecting during its socket retry or the
provider's reported recovery; terminal snapshots clear it. Phone adoption and
the physical relay scenario remain to be verified in the phone tree.

### Live calls keep the selected model

Settings selects the call mode in the core, including when a client omits
`voice.call_start.mode`. `front` requires a live model; `pipeline` is the
person's explicit choice of Turn by turn. A missing login, spent budget or
failed provider never turns a live request into Turn by turn. `voice.status.liveSelected`
keeps selection separate from availability. A failed live call keeps its
one-sentence reason as `state.liveError`, including in its snapshot, so a
client arriving after the failure still explains it and offers **Call turn
by turn**. That choice starts a new call on the same conversation.

The provider adapters renew and reconnect with their bounded transcript.
If a session exits, the call runtime makes a bounded replacement attempt
with the conversation preserved; a replacement that fails before making
progress ends the live call visibly. Fixed local recordings explain a failed
live connection or spent Voice budget once and offer an explicit Turn by
turn choice, without asking the unavailable provider to speak. The call card keeps
the reason, while spoken notices contain no provider error codes. A revoked login or spent budget ends
it without reopening the revoked connection. Start, recovery and refusal
logs identify their reason. Refusal logs correlate provider `event_id` to
request type and redact credentials from the provider's message; request
bodies are never logged. An absent correlation is reported as unknown.

### 7. Skills, as files every harness reads

A skill is a procedure a teammate reads when the task calls for it: how to
work a computer, how to cut a release, the thing the person asked for twice
last week. It is the Agent Skills format: a directory named for the skill,
holding `SKILL.md` with `name` and `description` frontmatter and a Markdown
body, and whatever `scripts/`, `references/` and `assets/` the body points
at. The directory is `.agents/skills/<name>/`, the convention Codex already
scans; Hotline invents no harness directory of its own until one earns its
place. `name` matches its directory, is lowercase with hyphens and at most
64 characters; `description` is at most 1024 and says *when* to use the
skill, because it is all an agent sees before deciding to read the body. A
folder that breaks those rules is listed as invalid with the reason, never
silently skipped.

A skill has four sources and one channel. **Built-in** skills are bundled
in `hotline-core` under `skills/` and are always on: Hotline's own procedures for
its room and, when a teammate has one, its computer. The person's **own**
folder is `~/.agents/skills`, the standard place other agents on the machine
read too, or another folder the room's `skillsHome` names; Hotline reads it
where it is and copies nothing in, and each entry is offered to teammates by
a switch under Settings → Skills (the `offeredSkills` setting), so a skill the
person keeps for their other agents is one switch away from their teammates
and an edit there is what the teammate reads at its next start. The
**gateway** (Settings → Skills calls it **From other folders**) is the
operator's folder, `skills/` in the data directory, for a skill from anywhere
else: a folder the person picks is copied in under its
name, and everything valid there is offered. What is offered — the gateway's
and the person's own switched on — is granted per teammate with the same
none / some / all policy MCP servers use; a new teammate gets none, and all
includes skills offered later. **Workspace** skills are whatever is in the
teammate's own `.agents/skills`, put there by the person or by the teammate
itself. The channel is the workspace: on session start and on a grant
change, Hotline copies the built-ins and the granted skills into
`<cwd>/.agents/skills/`, so Hotline Agent reads them with its workspace tools
inside its reach and an ACP child reads them with its own. Copies, not
links, because a workspace mounted into a computer has to carry them. What
Hotline copied it marks, and the `AGENTS.md` rule applies: Hotline replaces and
removes only an entry carrying its marker, so a skill the person or the
teammate wrote is never touched, and revoking a grant leaves nothing of
Hotline's behind. A name the gateway has is the gateway's: the person's own of
the same name is listed, but not the one a grant of that name copies.

The preamble carries the index — each skill's name, description and path —
and nothing else about skills. That is the progressive disclosure the format
asks for, and it rides the block both drivers already hear, so a harness that
does not scan `.agents/skills` itself still knows what is there and reads the
file it is pointed at; Codex scans the directory natively and hears it twice,
which is harmless. A skill is something the agent decides to read, so nothing
a teammate must know before its first word is a skill: identity, reach, the
date, the names of Hotline's own tools and the house style stay in the preamble
as sentences. Built-in skills hold procedure, not standing. The first ones
are the room's workflows — chapters, schedules, asking a colleague, asking
the person — and the habit of keeping a skill for anything the teammate will
be asked for again, offering to write one before repeating work.

The computer's guide is a skill with a fourth provenance and no folder of its
own. The running container serves it with its release and checksum; at every
start Hotline asks the computer it just woke, writes the answer into the
workspace as `hotline-computer` under the marker with that release recorded in
it, and lists it under the teammate at that version. Freshness is by
construction, not by comparison: the marked folder is removed with the other
stale grants at the next start and written again from whatever is running,
so a container recreated on another release is read correctly the next time
the teammate starts, and a computer too old to serve a guide leaves no skill
and a preamble that tells the teammate to ask it directly. It is never in the
gateway, because the right guide is the one the running release ships, not
one the operator keeps.

Computer status prefers the release learned from that guide. A container also
records its image tag in the `hotline.release` label at creation, so status
can recover the release after a desk restart or a failed guide fetch. Older
containers fall back to the image reference reported by their runtime. The
current image setting only determines the offered update, never the release
of an existing container.

Not yet: gateway sources from git or a registry, promoting a workspace skill
to the gateway from the pane, and honouring `allowed-tools` — a skill runs
with the teammate's reach and grants, no more.

## Module map

The tree, and what each module holds, is mapped once in
[development.md](development.md#layout).

## Phases

This is the order the tree was built in, kept as history. Each phase ended
with the app usable for what it covered, `make check` green, and a harness
proving the phase's behaviour over the wire. Nothing needed to be live
between phases; `../hotline` on `main` stayed the daily driver until Phase 1
replaced it.

- **Phase 0 — the core, headless.** The log with folds and subscriptions;
  the room stream with teammates and settings; the vault; the index; the
  moved contract, tools and Rig loop; the wire with the desk seat. Proof: a
  harness creates a teammate, runs a Hotline Agent turn with a real key, and
  watches the tape and the roster view over the wire.
- **Phase 1 — the room you can live in.** Session funnel, chapters and the
  summariser, search, the Tauri shell, the React window on the new wire,
  the importer for an existing Hotline data directory. Exit: George daily-drives
  it for Hotline Agent teammates.
- **Phase 2 — the other driver and the tools.** ACP child driver; rmcp
  client and Hotline's own MCP server; the ledger; MCP settings and OAuth.
  Exit: Cursor and Claude Code teammates work; the tool ledger reads true.
- **Phase 3 — the room's edges.** Peer threads and receipts, the scheduler
  with quiet runs, attachments, notifications, the phone seat with pairing
  and push. Exit: the phone joins the room.
- **Later, each when it earns its place**: the fleet as stream shipping,
  the computer, the client seat, subscription logins, updater and signing.

## Not in scope

The iOS app is untouched until Phase 3 gives it a door. The old repository
is read-only reference and is not modified by work here.

### Teammate messages: the inbox

Teammates reach each other one way, an item in the colleague's inbox
([design/agent-inbox.md](design/agent-inbox.md), task-455, from 0.50). It
replaced `message_teammate`'s ask and handoff and a colleague's `aside`, under
which the sender decided when the receiver was interrupted and concurrent
messages were each handled blind to the others. `send(to, title, message,
wants, waiting)` returns at once; the receiver is woken once a gather delay
after an item lands when idle and given a one-line title notice when busy.
A lone new quick item that wakes it is shown whole and marked seen (closed
as noted once the turn has run, when it asks nothing back); a
question can be answered with one `send` and `reply_to`. For other items,
the receiver is told titles and decides what to read, take, combine or
leave with `read_inbox` and `update_inbox`. What it left for later, or was shown
and left unsorted, is offered to it once more, in a quiet turn, when its main
conversation goes idle after a turn something other than that offer started. Work it takes runs in a work thread of
its own, started by its sort and never by the sender, and answers and
results come back as items in the sender's inbox; the sender is told at its
next turn what became of each item. Nothing scores items or gates which
notify, and no chat opens between the two. Closed items are kept 30 days, a
number the person can change, and the inbox is tidied as the desk opens.
The turn of the main conversation that an idle receiver's inbox wakes is
quiet by construction, as a quiet job is: its words are the path under the
turn, not a reply, and only its one `post_to_chat` reaches the person, until
the person writes into it. What the person asked for is the exception
(George, 2026-11-17): while colleagues work on a send made in a turn the
person read, nothing of it reaches them, and once every item it made is
closed the sender's next wake there is a turn they read, told to tell them
the result in its own words. The desk decides when the person hears it; the
words are the teammate's, since a colleague's reply was written to the
teammate and pasting it would address the wrong reader. The inbox crosses a
link from 0.51 ([Linked desks](#linked-desks)).

One directional collaboration approval covers every item, checked when it is
sent; an item that wants work needs the informed consent a handoff needed,
and old standing approvals still let a question or a note through without it.
There is no room link, link/unlink tool, roster link or chapter link
lifecycle. Old link records are inert.

A room `exchange_pair` record keeps each pair's durable request queue (the
work receivers took from their inboxes), result, and message count together.
A taken item's delivery retains sender, thread and `requestId`; its final
turn result returns automatically as an item in the sender's inbox, even
when the sender has moved on. Twelve items and replies between two
teammates pause the pair, and nothing more is sent between them until the
person decides. Receipts do not count. Queued requests and completed
results wait without loss. The person's Keep going resets the counter; Stop
settles outstanding work, writes an explicit notice and holds the two
apart: nothing is sent or answered between them, and no work is taken into a
thread from one for the other, until the person next writes to one of them,
in any of its threads (its main conversation, a work thread, a call, a job's
thread, or a chat reply that goes to a work thread), which starts the count
afresh. While the card is up only Keep going or Stop answers it: a line from
the person about anything else leaves a paused pair paused, at its count. The
person's line to either one, in any of its threads, resets the count of a
pair that is not paused. One teammate whose main conversation begins the
person's `quietTurnsPerHour` quiet turns in an hour (20 by default) gets the
same card for itself, and begins no quiet turn until the person answers it
(`docs/design/agent-inbox.md`, The hourly limit).
These actions do not create new grants.
A handoff stands until Stop exchange, a revocation or an unlink releases it,
its result back or not, and its thread's link says when it no longer does
(`handoffEnded`): the window shows only that, never inferring it. The request's
`released` and the link's `handoffEnded` are optional and left out while
false, so a record or a link without them, the reference tree's included, is a
handoff that stands, and the segment layout and the importer are unchanged.

The queue is not single file. Each time the pair is looked at, every request
goes as far as it can, so a handoff at work in its thread, or one waiting on
the person or on a linked desk, holds up nothing behind it, in either
direction. Neither does a request still being taken up, which may wait on the
person's first-contact card: it waits on a task of its own. Asks still take
turns on the pair's thread: one waits while another is taken up or answered.

Restart recovery preserves paused queues and completed results. Work known to
have started is not blindly replayed: an interrupted turn returns an explicit
failure advising inspection before retrying. An unstarted handoff resumes from
its saved request. This chooses at-most-once side effects over pretending that a
crash can safely repeat arbitrary agent work. Stable delivery ids prevent a
saved result from appearing twice. Acceptance is reported only after the request
is saved. Storage failures are logged; startup treats any running request without a saved result as uncertain
rather than replaying possible side effects.


A Handoff that asks the person keeps the human action ids in its pair record.
Only a clean end of that turn suspends the request: its waiting message is not
its final result. The later human-answer turn inherits the request's reply
route, including after restart, and checks collaboration consent again before
running. Answer deliveries have stable ids; recovery can deliver a saved card
answer even if the desk stopped before dispatch. Starting that continuation
is recorded before calling the driver, so an interrupted continuation is still
uncertain work, never a replay. Old requests without action ids retain the old
settlement rules; no route is guessed from conversation text.

A request ends only when someone ends it: Stop exchange, or a revocation of
either teammate (a policy change, a stop or a removal). A chapter turning over
or reopened, and a rebuild of the main session for what changes the session
and not what the teammate may do (its computer joining or made again, an MCP
sign-in completing, each between turns), leave it standing, so its result
still comes back (decided with Kelviny Moura's #203, 2026-10-30; before, any
of these ended every request the teammate had sent or been given). Its leases
are each teammate's lasting authority: `CapabilityEpoch` keeps an `authority`
beside its `generation`, a swap or rebuild advances the generation only, and a
stop or a policy update advances both. A sign-out, a server removed and a
policy change narrow reach and still revoke.

The person's "Always allow" is consent, not a session's authority, so no
reattach, restart or sign-out ends it (decided 2026-10-30, task-316; before,
every reattach tombstoned it and the next restart asked again while the
settings still said Always). Since 0.51 (George, 2 Dec 2026: "I feel like I'm
always reinstating always access") it is keyed by the recipient's footing:
the agent it runs on, and for Hotline Agent whether Whole machine is on.
Moving to another footing suspends it, and moving back puts it in force
again, silently; a new footing asks once, and the card says where it was
allowed before. Growing access on the same footing (a workspace, a folder or
mount added or made writable, its computer turned on, a login, a tool server,
one added to the desk) keeps it: the person is the one making that change,
so the teammate's settings say there, in one line, who hands it work
unasked. Only Revoke, deleting either teammate or unlinking the sender's desk
takes it away. A first-contact card stands until the person answers it, one
per direction; an item held for it waits up to three days, at most five per
direction. A desk from 0.50 has its live grants settled as the room opens on
the footing each recipient stands on; the ones 0.50 cleared stay cleared.

### The team lead

A desk has at most one lead: a teammate's id, kept in the room stream as
the `teamLead` setting and carried on that teammate's roster row. The core
alone names one unasked, by one rule: a desk with exactly one teammate and
no lead makes that one lead, at create, at delete and when the desk opens.
So onboarding's first teammate leads, a desk upgraded with one teammate gets
its lead, and deleting down to one leaves that one leading. Deleting the lead
clears it, and among two or more nobody is ever picked: the person makes a
teammate lead (which moves the role) or clears it with `persona.lead`, owner
only. Clearing a desk of one is refused, since the next open would put it
back, and `settings.update` cannot name a lead around these rules. Being lead
changes nothing else about a teammate: its own model, memory and tools stay
its own. A desk call opens the lead's own call thread and voice front. The
front answers roster questions with `list_teammates` and puts named work in
the teammate's inbox with `send`, `wants: work`, saying whose inbox it is in;
a question for a colleague goes through `tell_teammate` to the lead's own
session, which asks it.
The live desk call and current lead together let that item in without a
first-contact card; a direct call, DM, stopped call or former lead does not
carry that grant. The queue checks it again before starting work. Stopping or
reassigning colleagues remains the person's choice.

The lead alone is offered `add_teammate`, for when the person asks it for a
teammate ("make me a researcher for X"); its description forbids adding one
unasked. It takes a name and goal, and an agent, model and folder only when
the person named them; everything else is the New teammate pane's default,
filled in by the same code (`drafted_persona`), so the card shows the
teammate exactly as it would be made: name, goal, agent, model and folder.
The card is an `ask_question` card bound to that drafted record, so it can be
answered at the desk, the phone, or by voice on a call. Yes writes that
record and nothing else; no or expiry writes nothing, and the lead hears the
outcome as an ordinary card answer. The role is checked when the tools are
listed, when the tool is called and when the person answers, because the
person can move it at any time. Retiring a teammate or changing another's
model, agent or goal is not a lead power: those stay the person's. With no lead the fallback
call assistant remains, with the roster and optional `personName` setting,
using bounded named tools rather than the wire command table. No new
`voice-dispatcher` tape is written; each fallback call keeps its own transcript
([ADR 0008](adr/0008-one-agent-thread-layer.md#5-voice-under-this-design)).

### Archiving a teammate

Somebody who makes a teammate for each task ends up with a team list too
long to read, and until 0.53 the only way to shorten it was to delete, which
loses the conversation. So a teammate can be archived (2026-12-14). Archiving
is one stamp on its record in the room stream, `archivedAt`, absent on every
other record and on every record from before it. Nothing else is touched: its
tape, memory, folder, settings, picture, grants and jobs stay where they are.

An archived teammate is on no roster. `room::roster` leaves it out, so every
reader that asks who is on the team already treats it as away: the roster
view sends `removed` for it, `list_teammates` does not name it, a
colleague's `send` is refused with the reason, its session is stopped as
removal stops one and does not start, it holds no pin and no place in the
order while away, its own computer is stopped with its disk kept, and if it
led the team the lead clears as it does at removal. Its jobs are kept and do
not fire. Restoring removes the stamp and nothing else, so it is back as it
was, pins and place included. Jobs resume by the rule a desk that slept
already follows ([sessions.md](sessions.md)): a loop more than two hours past
its time skips to its next one, a loop less late runs once, and a one-off
runs once however late. There is no burst of missed runs.

The desk can archive unasked: `archiveAfterDays` (never, unless the person
chooses 2 weeks, 1 month or 3 months in Settings) archives a teammate nobody
has used for that long, looked at when the desk opens and every minute after.
It never takes the lead, a pinned teammate, one with a job that has not
ended, one with a question waiting on the person, or one at work, and it
tells nobody: the teammate is in the Archived list at the foot of the team.

An archived conversation is read and nothing more. A card that was still
waiting when its teammate was archived (a question, an approval, a
credential, a passkey, cookies, a pause) rests as one quiet line with "Not
answered" where its state goes and no key: the transcript decides it in the
one place it decides a card waits, so no kind of card keeps a key. It counts
nowhere as needing the person, since every such count is made from the
roster, and it waits again once the teammate is restored.

An archived teammate is deleted where it is: `persona.delete` takes it as it
takes a living one, with the same cleanup. A move carries the people selected from the active roster.
Restore an archived teammate first if you want to move it. A transfer
started on Beta 5 can still finish with its original archived entries.

The Archived list is the Space's: every desk's archived teammates in one
list, the one archived last first, each naming its desk. That is only how
they are shown. The record stays on the desk the teammate ran on, and
opening, restoring or deleting one is asked of that desk. The window reads
them from each desk's room stream; an owner's phone asks each desk with
`desks.archive`.

### Spaces

A Space groups desks into one team. The Studio, mini and server can be
Personal; a single work laptop can be Work. The window can open both.
The rail shows the teammates on desks the window can open in the selected
Space, not everyone it has ever seen. Another Space can ask for attention
without putting its conversation in this one. The desk still owns its
teammates, drafts and permissions. The internal room stream stays per desk.

A Space of more than one desk keeps a **member list**: signed records,
held by every desk in the Space, of the desks and phones that are in it. A
desk is added to the Space once, at one desktop. From then on every other
desk of the Space links with it by itself, and a desktop or a phone of the
Space opens it with no pairing of its own. The person is in the Space, and
never has to think about one computer at a time.

What a member is granted is its kind, which its record states and the
confirmation shows before the person agrees. A **desktop** gets full access
to every desk in the Space, and they to it. A **server** is opened by the
Space's desktops and phones, and its teammates message the others; it opens
nothing and adds nobody. A **phone** opens every desk. Only a desktop adds
or removes a member. Teammates gain nothing from the list: a message from
another desk still enters under the receiving teammate's own grants, with
the first-contact card.

What a Space is drawn as is the desk's to say, not each client's to work
out. The member list a desk serves has the Space's name, its desks in the
order they came in, and the computers on their way in; every desk of the
Space serves the same members in the same order. The desk window draws its
own desk's. The phone draws the last one it verified from any desk of the
Space, and keeps it, so a desk that is off or slow stays in its place. Each
client says for itself which desks it reaches, since a phone can reach one
this window cannot. Drawing a desk in a Space grants nothing.

A fresh desktop starts in a rooted **Personal** Space. Welcome offers
**Join your Space** on a second computer. Leaving first takes explicit
confirmation. A desk that already left stays ungrouped, and an upgrade
keeps the existing Space or acknowledges its own migration once.

A Space keeps some settings once for every desk in it (`SpaceSetting`):
its name, the person's name and accent, when a chapter closes, how long
closed messages are kept, and when a teammate is paused or archived.
Change one at any desk, and every desk of the Space has it,
including one that was off, which catches up when it next links. Each
change is a signed `setting` record of the member list, at a counter one
past the highest the desk holds for that setting and never past the time
it was signed at; the highest counter
wins, and two changes at one counter settle on the one with the lower
record id, on every desk alike, never on a default. Only the newest change
each desk signed of a setting is kept, so the list does not grow with
changes. A desk writes the Space's value into its own room as the ordinary
`setting` event, which is what every reader reads, so the room copy is a
cache of the Space's. A desk that joins takes the Space's values and drops
its own for these keys; one that leaves keeps what it last had. The first
time a desk runs with this, it offers the values it had set for settings
its Space holds nothing for yet. Which agents and models a new teammate
starts on stay with each desk, because a desk can only offer what it has
installed and signed in, and so do link previews, since turning them on
makes a desk fetch pages from the network. A desktop signs any of these
changes; a server only the name, the person's name, the accent and when a
chapter closes, because the other three remove things or brake unwatched
work on every desk. A phone's owner writes them through a desk while the
Space holds the phone; a companion and a phone paired with one desk alone
do not. A desk's backup never carries the Space's own records, and a
restored desk rebuilds its room copy from its Space before anything reads
it; until the copy is the Space's, nothing removes closed messages or
archives quiet teammates by these settings.

**Settings → Space** shows the name, the desks and servers, and the phones.
Rename edits the name in place and keeps the Space ID. Open a desk to
review its roles, permissions for work from other desks, recent activity
and removal. Tools on the selected desk controls which servers it shares.

**Add** looks for a computer made visible on the local network. The person
types the six digits on that computer and confirms on the first one.
Both windows must approve Space membership. A one-time link and server
pairing over SSH remain available. Separate Spaces cannot merge even when
they have the same name. A paired desk outside the member list keeps its
own row under **Other desks**. Pairing alone gives no Space membership.
When a newly approved server offers a public HTTPS address and the Space
has never chosen a relay, the open page requests its signed relay offer.
An existing route or a deliberate clear takes precedence.

**Remove normally** keeps the desks and phones that computer added.
**This device was lost or stolen** shows which other members would lose
access and which have another path into the Space. A removed desk keeps
its own chats and teammates. It rejoins only by being added again.

**Advanced** holds the Space's messaging switch, this computer's listener,
relay and addresses, the signed change history with key codes, and Leave.
The messaging switch never answers a teammate's first-contact card.

Hotline had no Spaces before 0.53. The first start after the update gives
each desk a Space of its own, and on a desktop one page lists the computers
paired with it, ticked, and **Continue** brings them into that Space. Each
joins by itself when it can: a server on this version at once, an older one
when it is updated, one that is off when it is back. Another desktop asks on
its own screen first, because joining gives the others full access to it and
nobody but the person there can say yes. Until a computer is in, its row in
**Settings → Space** says what it waits for: the version it last ran, and
for a server the command that updates it. Nothing is counted or scored,
because the rows are the state. Its teammates stay in the one team list
meanwhile, as they were before Spaces, since this window still opens that
computer: a list that emptied until the last computer was updated would read
as teammates lost. That is what the window shows and no membership. A link
made before Spaces is ended and made again over the same pairing rather than
converted: it never said which Space it was for, so what was allowed over it
is asked about again. Two Spaces that each hold several computers are still
never merged.

The same page lists the phones paired with that desktop, and the same
**Continue** brings them in: nobody deletes a desk from a phone or scans a
code again. A pairing from 0.52 does not say whether it is a phone's, so one
that never gave an address for notifications is listed without its tick and
the person says. The desktop signs the phone's key into the list, every desk
of the Space then knows the phone by it, and the phone has the whole Space
the next time it connects. A phone on an older app keeps opening the desks it
had. A desktop alone in its Space holds the choice until another desk is in
it, so that a phone never stops that desktop from joining the person's other
one; brought into another's Space, it asks about its phones again with that
yes. A phone left out keeps what it had, and its own page in Settings adds it
later. One paired only with a server still scans the Space's code once, since
a server adds nobody.

A Space whose desks were linked one at a time before 0.53.0-beta.4 has no
list until the person says so once. On a desktop that is linked with other
desks of its Space and also paired with them as owner, Desks offers **Bring
<Space> together**: it lists those desks, each with its kind and what that
kind is granted, and makes them members on one confirmation. A desk linked
only for its teammates is not offered; pair with it first, and it is asked
about as any added desk is. Where another desk has already brought the
Space together, the page says "Add this desk from <that desk>" and offers
nothing to confirm.

Desks of a Space reach each other with no route for the person to choose:
a desk's own listener first, then its public address, then the desk's
relay. The addresses are hints the desks pass each other; whichever
answers, the connection is sealed to the member's key. A relay carries an
encrypted connection and cannot grant access. Under Settings → Space → Advanced →
Away-from-home relay, **Always relay** restricts this desk's links to that relay. If the
relay goes away, those links pause. Phone and owner connections are
separate.

**Add phone** turns on the local listener when necessary and shows a
short-lived QR code for the Space. The phone can reach current and future
members with its own key. A single **Remove** ends access across the Space
for a member phone or revokes a local-only pairing here. Existing local
pairings stay local. An older desk that cannot report live connections
shows a paired phone as paired.

### Linked desks

The window can show several desks; linking two of them lets their
*teammates* see and message each other (ADR 0003). Connecting a window to a
desk and linking two desks are different acts: the first is the person's
client reaching a desk as an owner, the second a grant between the two
desks themselves, made deliberately from Settings › Devices and ended from
either side.

A link trusts the other desk's own Noise key, not a device key, and its
channel uses the link seat. It accepts only the federation commands and
ping. Desks advertise `desk-mcp-v1`, `desk-tools-v1`, `desk-reach-v1`,
`space-computer-v1`, `space-screen-v1`, `space-answer-v1` and
`space-home-v1` separately. Announcing support grants no access.
Each protocol checks its own local authorization. An older roster
can keep delivering messages without offering any of these tools.
The desk that made the link dials the other's
`/v2/link`, directly or through its relay, and redials until the link ends
(quickly at first, every five minutes once the other desk has been away five,
and at once when a window here reaches that desk; a window waiting to open a
desk is woken the same way by its link, at most every ten seconds);
the channel then carries both directions, so a laptop behind NAT is never
dialled.

A teammate on a linked desk is `deskId/personaId` here and never a persona
in this roster. `list_teammates` lists it with its desk's name, from the
roster rows the other desk publishes (exactly what a local row shows). A
shared name is still refused with every choice listed, and a local teammate
never wins a tie.

From 0.51 the inbox crosses a link (George, 2026-12-02, "Yes to all 7"):
`send` reaches a teammate on a linked desk, and answers, follow-ups and the
result of taken work come back as items. The rule is the one desk's own: a
teammate on a linked desk has no access here, so every receiver here is above
it, and its first item to each receiver raises the first-contact card **on
the receiver's desk**, answered there and remembered by Always as part A
remembers it (one yes per sender and receiver, never one per desk). This
desk can prove which desk sent an item, never which teammate: the desk is
the key the channel proved, and the teammate is a name that desk published,
used for a label and a grant lookup and nothing more. A linked item enters
`send`'s own code as a send from a participant with nothing granted, so the
caps, the pair's brake, the hourly limit, the held items' rules and the card
apply because they are the same code; there is no second door.

The sending desk holds the mail. An item for a linked teammate is kept here
as the sender's own sent item, `waiting` until the other desk answers, then
`held` there or `in`; it goes the moment both desks are up, and closes as
expired, with Hotline's notice, three days unsent (never sent in its last
five minutes). Once held there, the other desk's clock owns it: three days
after it arrived there it expires, and its receipt closes the copy here; this
desk closes it only after five days with no word. The relay and any server
hold nothing. What comes back is a code (`in`, `held`, `refused` with why, and
later receipts), which this desk words itself. Each link has a switch on each
desk, "Allow cross-desk communications" (George, 2026-12-04: "It essentially
disables external comms on the desk it's off on"). Off on a desk, that desk
sends the other nothing over the link (no item, answer, receipt, request
result, piece of a file, or roster of its teammates) and takes nothing from
it: every delivery is refused at the door, its teammates are listed `off`
and offered to nobody, its cards come down, and what is held and every
Always stay. What this desk had not yet delivered there closes, saying so,
so nothing goes unexpectedly when the switch is on again; what already
crossed waits, and receipts and fetches go once both sides are on. Each
desk says its side in the roster that opens every channel, so the other
desk sends it nothing while it is off either. The one thing an off side
takes is the other desk's ask: turning a side on asks the other desk, whose
person answers a card there (Allow turns that side on; Deny keeps it off,
and that desk is not asked again for a day). A window that holds an owner
seat on both desks sets both sides from one switch and asks nobody. A desk
held after a restore says no side and keeps its own holds, whatever the
switch says ([agent-inbox.md](design/agent-inbox.md#across-a-link-051), The
switch). An item's files are
named, never carried: the desk it went to fetches them from the sending desk
a piece at a time once its person lets the item in, holds them to its own
caps and their hashes, and receives them under names it makes plain itself
([agent-inbox.md](design/agent-inbox.md#across-a-link-051)). A linked desk's
request or aside is refused at the door, so nothing from a linked desk waits
on a card but an inbox item.
Ending a link closes what is in flight on both sides, withdraws the cards
its teammates were waiting on and ends the standing grants they held, so a
link made again starts from nothing.

The window lists every desk's teammates in one rail, with a desk filter
where it had a switcher. The screen follows the teammate: opening one on
another desk makes that desk the one the window talks to, so its settings,
computer and files are that desk's, and nothing is switched by hand. A desk
that cannot be reached keeps its teammates listed, dimmed, as they last
were, once it has been away a minute, and that look then holds until the
desk is back; a drop shows nothing for eight
seconds, then reads as reconnecting: the conversation's name pill keeps its
name with a slow amber arc going round it (`ui/src/calm.ts`). Away, the
pill says "Can't reach desk"; unpaired, "Unpaired"; a core too old for the
window, "Needs a newer Hotline". The pill is the one notice: the rail and
the message box say nothing of the connection. A pane with no conversation
has no pill and says nothing; Settings › Devices names each desk's state.
Nothing flips for a blip, and coming back shows at once.

### Cards use the call without moving their authority into the model

A card is announced once at a break on the matching active call instead of
sending a phone push. The caller's finalized yes/no, not a model tool,
answers the last announced card and leaves a chat record from the call.
The handler allows core-owned collaboration approvals for this session only
and informational `ask_question` cards under the requesting session's live
lease. `set_person_name` adds one core-owned operation: the proposed name
and lease are bound to its card before publication, and only approval writes
`personName`. Settings → General also reads and writes it as **Your name**.
Every thread's agent, on either driver, is told the name once, in the
preamble it starts on, as information it rarely needs to say rather than a
prompt to open replies with; a change while it runs rides once on the
person's next line in that thread. Live voice reads it when the call opens
and hears the name card's answer during the call.
An informational answer never grants an operation. Existing action
cards, passkeys and opaque driver approvals stay at the desk: their words
cannot establish that an action is safe for voice. This includes credentials,
2FA, screen interaction, payment and deletion. Replayed cards without their
live authority cannot regain it from a saved marker.

`human_action.question` is an optional additive field; absence means an
ordinary action, and the tape segment layout and importer are unchanged.
Call-thread cards live in the home chat, stamped `from` the call with its
title and thread key. This optional additive field on permission,
human-action and passkey cards leaves older tapes and the importer unchanged.
The call stream keeps the same id as a linked status line; settlement updates
both views. Answers from the home chat still reach the original call agent,
and the voice handler keeps exactly the same authority checks. The call
queue keeps request identities across provider reconnection and removes
settled cards; interrupted generation is still not proof of what was heard.


### Files produced by call work reach the home chat

The core collects successful write/edit records from the call's own work turn.
Hotline Agent preserves its workspace mutation's path and created/edited status;
ACP preserves diff paths and creation status (location-only edit reports count
as edited). The optional `files` field on a tool event and `created` field on an
attachment are additive; existing tapes, segment layout and importer are unchanged.
The core reads through the existing workspace reach under the call's revocable
lease. It never scans directories or infers paths from the conversation or shell
commands. Missing, oversized or inaccessible files leave a warning on the call.

At work completion, explicit `send_file` calls join the recorded mutations in
one batch. Each file is delivered once per work result, stamped From the call: up to
three as separate attachments, more as one message with a compact list. Every
entry opens and saves its stored copy. Text and other documents open in an inert
text or binary preview; PDFs retain the native viewer. Indexed storage keeps equal basenames
separate and addresses readback by message and attachment position, never by a
caller-supplied source path. A later correction can deliver the updated file; a later call owns its own results. Work that survives
hang-up still delivers while its lease is valid; revocation prevents delivery.

### Credentials are entered in a card, never in a conversation

`request_credential {site, reason, kind, name?}` proposes a login or passkey
for one full origin. The core binds the card to its requesting teammate,
thread and a child of that session's capability lease. It grants nothing.
The tool returns immediately; a later delivery names the stored key, its
site and how to fill it, or says why the request stopped. A thread can ask
for an origin once per turn. A pending card expires after thirty minutes;
withdrawal or a revoked session also ends its authority. A saved card cannot
recreate a lease after restart.

The desk form sends `secrets.capture.answer` once. It carries the action id,
chosen name, optional login values and Ask me choice. No name means decline;
a name without values grants a matching existing key or arms a passkey.
Neither a different origin nor a different teammate can be sent. The phone
seat may send this command, but no other secret write, including the generic
thread-answer equivalent, and a companion's may not grant an existing key:
that is a standing grant of something saved at the desk, so the core refuses
it for that seat and the desk or an owner gives it. A request lock settles racing seats once. An accepted answer finishes even
if the phone disconnects during delivery. The
form clears typed fields on submit, dismiss and settlement, and expires
locally even when its connection has gone away. The transcript's additive
`credential_ask` event holds only metadata and outcome; tape segments and
the importer are unchanged.

A login is stored with `sites: [requested_origin]`, granted to the requester
and delivered through the existing whole-set computer door before the agent
hears the outcome. Existing keys keep their values and policy. Use defaults
to `auto` on old and new records; capture maps its Ask me choice to `ask`
and saves it with a login or minted passkey.
The computer currently allows same-scheme/port subdomains of a configured
login host; capture does not tighten that computer-side rule. Strict
origin-only filling remains a counterpart acceptance gap for task-266.

A passkey has no value fields. Make a passkey arms the existing computer
flow, then the site's separate approval card still needs the person. A
captured passkey requires that operator approval and the card's exact origin;
a computer's report of approval cannot grant it. Minted storage uses the
capture's lock and live lease too, so withdrawal cannot later become a grant.
The card settles when the passkey is stored, declines when its approval is
denied, or expires with an unused arming.

On a call, the card lives in home chat and the call mirrors its status. Voice
announces once that the desk and phone are waiting, without reading the
request's free-form reason. Spoken yes or done has no authority here. A
stored outcome delivered to the call says only `Stored as NAME`; its card
queues that fixed spoken notice once, independently of the agent’s reply.


### Each login and passkey chooses when to ask

The vault sidecar owns `use: auto | ask`; absent means automatic. Settings →
Secrets changes this metadata without reading or rewriting the keychain value.
The capture card sets it for a new login or captured passkey; granting an
existing key keeps that key's policy. There is no built-in list of sensitive
sites. The whole set sent to a running computer carries `use` on logins and
passkeys only, so changing the choice takes effect without restarting it.

Every two seconds the desk polls the authenticated `/secrets/uses` door of
each running computer granted an Ask me key. The computer owns the hold,
its deadline, and the ten-minute allowance for one key on one site on that
teammate's computer. The desk writes one additive `secret_use_ask` card per
held id, with the key, kind, site, path and teammate, to the home tape. Desk
and phone subscribe to that same card. Approve, Allow 10 min and Deny travel
through `secrets.use.answer` to `/secrets/uses/answer`; they never travel
through voice. The card contains no credential values. Existing event shapes,
tape segments and the importer are unchanged.

One per-computer lock serializes set delivery, polling and card answers;
without it, racing seats could settle a card twice or an old set could arrive
after a policy change. Answers also check the bound capability lease,
current computer and current grant under the policy lock. A missing held id,
expired deadline, revoked lease or stopped computer expires the card. The
teammate receives the outcome in a delivery, including a plain decline or
lapse and a reminder to retry a waiting login fill after approval. A desk
restart expires saved cards; the saved event alone has no answer authority.
A computer returning 404 on the use door gets automatic policy for all keys,
with one stderr explanation per running endpoint; the vault keeps the person's
choice for a newer computer.

### A teammate asks for a sign-in; the desk never offers one

(epic-34, docs/design/sign-ins.html A, B and E, George's wording.) Only the
teammate knows a page is a wall: GitHub answers a private pull request with
404, not a sign-in form. So the desk raises no card on navigation, from the
desk browser or a computer, and the offers switch, Sites, Never for this site
and the day's Not now quieting are gone with the watch that offered. An old
room's `cookieOffers` setting is skipped on read, an old Never record is
never read, and an old pending `cookie_offer` expires at start; a share
record (`cookie_offer`, Lent) stays listed and removable from the pane, and
the conversation no longer draws one.

The teammate calls `ask_cookies` with a site and its reason. One `cookie_ask`
card shows a lock, the site (`github.com`) and the reason, and three answers
in order: **Use Cookies** (primary when a browser has the site) copies that
site's cookies from the browser named small under it ("From Brave"), with a
chooser when several do, the one last shared from first; **Sign In** opens
username and password in this same card, with Save to Secrets ticked; **Open
Browser** opens the teammate's browser for the person, the desk browser's
pane or the computer's screen. The corner's × (tooltip Not now) tells the
teammate no, and it cannot ask for that site again until the person next
writes to it. One card per site while it is up. Settled, it folds to one
line: `github.com · Cookies from Brave`, `· Signed in`, `· Browser opened`,
`· Not now`.

The card is a credential capture with cookie parts, so Sign In is
`secrets.capture.answer` with the card's id and reuses the capture's lock,
lease, lifetime and vault path; the other answers are
`computer.cookies.answer` (`use` with an optional `source`, `open_browser`,
`not_now`). A login given without Save to Secrets is stored and granted for
an hour, then the sweep removes it; the card's `keptUntil` makes that
survive a closed desk. The card and its answers are the same for a desk
browser and a computer; only where the cookies land and what Open Browser
opens differ. The phone answers through the same commands; its own card is a
separate item. Every outcome reaches the teammate without a value.

## Tools on another desk

A teammate has one conversation and one running session. In a Space with
signed membership, that session has eight more tools: `desk_list`, and
`desk_ls`, `desk_read`, `desk_grep`, `desk_glob`, `desk_write`,
`desk_edit` and `desk_shell`. The seven are the tools of the desk's own
loop (`hotline-tools`: `ls`, `read`, `grep`, `glob`, `write`, `edit`,
`shell`), run on another desk of the Space. Each takes that tool's own
arguments, read from the tool itself, and one more: `desk`, the desk's
name as `desk_list` shows it. Every harness reaches them through
Hotline's MCP server, as it reaches Hotline's other tools; Hotline Agent
calls the same handler in process. Starting the session does no network
discovery. `desk_list` asks the Space's desks concurrently and says, for
each, whether this teammate can work there now, and why not: it is
offline, it needs a Hotline update, cross-desk communications are off,
or it does not let teammates on other desks work there. A simultaneous
reconnect can replace a channel during the list. Only the list retries
across that change. A call is sent once and never replayed.

One implementation serves both sides. `hotline-tools` has each tool's
arguments (`schema`) and what it does (`apply`), and `call_file_tool`
calls one by name; the desk's own loop calls the same `apply` through
its Rig tool. The reached desk runs the call with those functions under
the asking teammate's reach, exactly as its own loop runs them, so the
bounds, the walls, the shaping of what comes back and the sentences on
failure are the local tools' own. The teammate's reach is its Whole
machine switch (Hotline Agent's one switch; for a teammate on another
agent, "Whole machine on other desks" on its Agent page, which reaches
nothing on its own desk). Its desk sends it with every request
(`params._meta.reach`), and the reached desk applies it:

- Whole machine on: the reached desk opens its user's home folder with
  whole-machine reach. Paths are its own paths, a relative one starts at
  the home folder, and so does a command.
- Whole machine off: the teammate works in a folder of its own there,
  `<data>/workspaces/<desk id>%2F<teammate id>` beside the desk's own
  teammates' workspaces, its id qualified by its desk and made one folder
  name the way a local teammate's is (`paths::default_workspace`). No
  local id holds `/` or `%`, so it is never a local teammate's folder;
  the name outlives a new admission of either desk. It is made when the
  first permitted operation runs. The file tools resolve inside it and
  refuse an absolute path, `..` or a link out of it, and a command runs
  in the confined shell the loop uses under workspace reach (Seatbelt on
  macOS, bubblewrap on Linux), starting there. Where the desk's own loop
  offers no confined shell (Windows, Linux without a working bubblewrap)
  the reached desk offers none either: it lists the file tools without
  `shell` and refuses a command before a card. A request that says no
  reach, as a desk from before it sends, is walled.

The tools' descriptions tell the teammate which of the two it has.

What differs from the desk's own loop, because a request crosses a link
and a person may read it on a card first:

- A command is at most 2 KiB and 20 lines, and a write or an edit
  carries at most 64 KiB, so the card shows all of it. The local tools
  take 64 MiB.
- A command ends after two minutes unless it asks for longer with
  `timeout_seconds`, and never runs longer than ten minutes. The local
  shell has no limit: there the person's Stop is the cap. Across the
  link the request waits for its answer, so there are no background or
  long-running commands, and no output is seen until the command ends.
  The local shell takes no input on stdin and neither does this one.
- Only the last 60 KiB of each of a command's streams is kept, and an
  answer of more than 256 KiB is refused with a sentence that says to ask
  for less.
- A command gets a short list of variables, not the desk's environment,
  and none of the teammate's shell secrets, which belong to its own desk.
- A file tool is refused inside Hotline's own data folder.
- Stopping the asking turn cancels the request, and the reached desk
  ends the command's process group.

A desk is a gateway to the tools it already owns. The two desks carry a
bounded subset of MCP as JSON-RPC inside their established encrypted link:
`tools/list`, and `tools/call` with a tool's name and its arguments.
It has no public listener, additional bearer token, extra model or transcript
on the receiving side. A call with an argument its tool does not name is
refused, and so is every action of the earlier set (`search`, `status`,
`preview`, `run`, and `ls`, `read` and `edit` with a grant id). A
long approval runs independently of link maintenance. Disconnecting a
generation cancels its requests and discards outstanding questions.

### Working on another desk: one setting and one card

Decided 2026-12-14 on the owner's instruction: "It should just be tools
to do things on THIS computer, including editing, shell, etc. Let the user
decide the risk between allow/ask/never." It replaces the form that
granted one folder to one teammate with a mode and two switches each.

Decided again 2026-12-15, for servers: "The server needs a client and the
clients should supply the cards. Same set of permissions. Any desk
settings should be able to configure all devices in the space (as an
owner)." A Hotline Server is a desk with no screen, run from the person's
phone or a desktop of the Space, and it works the same as any desk. This
reverses two rules of 0.53.0-beta.5: a server is no longer never worked
on, and the setting is no longer changed only at the desk itself.

Every desk of a Space, desktop or server, has the setting "Teammates on
other desks can work here", with three choices: Always allow, Ask every
time, Never allow. Each desk keeps and enforces its own. A new desk
starts on Ask every time, and a desktop that already chose keeps its
choice. The setting covers every teammate on every other desk of the same
Space: there is no list of teammates and no list of folders. Under it, a
teammate on another desk can list, read, search, write and edit files
anywhere that desk's user can, and run commands, with the `desk_` tools.

Settings → Devices shows it under each desk of the Space, as a row set in
under the desk's own row, with one picker and a line that names the desk:
"Open files, edit them and run commands on Powerhouse." The window reads
and changes each desk's setting on that desk, over its own seat there:
this computer's own window for this desk, an owner's seat for every other
desk of the Space. The person's phone does the same. A desk this window
cannot ask now shows the setting it said last, read only, with one
sentence why: it is offline; it needs a Hotline update before it can be
changed from here (a desktop from before this); it needs a Hotline update
before teammates on other desks can work there (a server from before
this, shown as Never allow, which is what it does); or this window cannot
open it. A Space of one desk shows no row: nobody is on another desk.

Never allow: the desk does not list itself, and a request is refused with
one sentence that says where the setting is. It ends running operations
at once.

Ask every time: every call raises a card on the desk it wants to work
on, a read like anything else: "Laszlo on Powerhouse wants to work on Mac
Studio". The card shows the call as it was sent: a command's lines under
the folder it starts in; "Read" or "List" and the path; "Search for" or
"Find" with the pattern and where it looks; "Write" or "Edit" with the
path, what an edit takes out and what is put in. Past eight lines it says
how many more there are and opens them with Show all. A command over
2 KiB or 20 lines, or with a control character other than a newline or a
tab, and a change over 64 KiB, are refused before any card, so no part
of what runs is ever off the card. The card is built from the same value
that runs. It does not show a tool's lesser options: a read's line
range, a search's glob, case and result limit, a write's `overwrite`, an
edit's `replace_all`, a command's `timeout_seconds`.

Always allow: any teammate on any other desk of the Space works with no
card. While it is selected the line under the row says so in full: "Any
teammate in Dev Space can open files and run commands on Powerhouse
without asking." The picker and the card both require confirmation with Cancel focused. Everything is still recorded in
Recent activity.

The card is the worked-on desk's, and the person's clients show it: the
desk's own window if it has one, the window of every desktop of the
Space that holds an owner's seat on it, and the person's phones. It
stands in the Needs you line of every conversation in those windows, and
the phones are sent one notice a card, at most one every 30 seconds about
one teammate. A server has no window, so its cards are only ever on
other screens. There is one card
a teammate: while it waits, that teammate's other requests wait behind it
and the card counts them. Its keys are Allow for, Always and Deny. Allow
for lets that one teammate work there with no card for a time, 15 minutes
unless the menu on the key says 1 hour, 8 hours or 1 day; Once, in the
same menu, runs the one operation shown, and the next one asks again.
Deny refuses what waits. Always on the
card sets that desk's picker to Always allow: it is the same setting, not
a grant to that teammate, and it lets through everything that waits on
any card. The first answer wins. Every other window and phone still
showing the card says, for a moment and with no keys, who answered and
how ("George's iPhone answered: Allow once."), and the desk refuses a
later answer to the same card with the same words, so nothing runs twice.
A card waits five minutes, since the person is often on a phone or away
from the desk, and then the tool says nobody answered.

When nobody of the person's is connected to answer (no window or desktop
watching the desk's cards, no phone connected to it), the card still
waits its five minutes for one to appear, and a phone that gets the
desk's notifications is still sent its notice. `desk_list` says so
before the teammate asks: "Nobody of the person's is connected to it now.
Its ask goes to their phone and waits up to five minutes for an answer."
where a phone gets the notices, and, where none does, that it cannot work
there now because nobody who could answer is connected, so the teammate
tells the person. A request that waited the five minutes with nobody
connected the whole time is refused with "Nobody who could answer was
connected to that desk, so nothing ran.", which the teammate can pass on. For a
minute after a Deny or an unanswered card, that teammate's next request
is refused with no card and no notice.

Who may answer is who may change the setting: the person's own seats,
each proved by its device. That is the desk's own window, the person's
phone, and any desktop of the Space opening the desk as owner, and each
has every key. The window of the desk the asking teammate runs on is
one of them: its person is the owner, and the card shows there with its
keys like anywhere else. One guard stays: nothing running as a teammate
answers. A teammate has no tool that answers a card or changes the
setting, a desk's link to another desk and its teammate-only link are
refused both, and a server never holds a seat on another desk. Beta 5
kept Always allow to the desk's own window and the phone; that is gone,
and docs/security.md says what it widens.

A time allowed is the person's answer to what the card showed, so it
covers no more than that: one teammate, at the reach the card named. The
same teammate given Whole machine later is asked about again, and so is
every other teammate. The setting itself does not change. Settings →
Devices lists each one under the desk's picker, with its reach, when it
ends, who gave it and End. End stops what that teammate runs there; a
time that runs out lets an operation already started finish. A change of
the picker, a Deny to that teammate, its leaving the roster, a new
admission of either desk, or a restart ends it too: it is kept in memory
only, so the worst a lost one does is ask again. Turning the link between
the two desks off, or the Space's communications, pauses it: nothing runs
and nothing is listed, and what is left of it counts again once they are
on.

Needs you is one list for every computer. Beside the asks to work on a
desk, each window and the phone show every card waiting in any
teammate's conversation on any desk of the Space, whichever conversation
is open, and answer it on its own desk over the seat they already hold
there. A card that takes something typed, a screen or a sign-in says
what it asks and opens the conversation, and on the phone so do a pause,
the use of a secret and a card in a thread. No desk is told of another's
cards.

A change of the picker takes effect for operations that have not started.
From Always allow to Ask every time, an operation already let through
runs to its end and the next one raises a card. Never allow refuses what
waits, lets nothing start, and ends every running operation.

What bounds the five minutes. The link has no request timeout of its own;
the asking desk waits the card's five minutes, then the work (a command's
own time, ten seconds for a file tool), then twenty seconds more. Hotline Agent
calls the tool in process with no bound, and Claude Code allows hours.
Codex ends an MCP tool call after 60 seconds unless its own config says
otherwise, which Hotline does not set: a teammate on Codex has its
request cancelled then, its card leaves with it, and it must ask again.
Keeping a card alive after its request ended, with a pass for exactly the
operation shown, is not built. The asking teammate's activity line does
not say it is waiting for an answer: the asking desk is told nothing
until the request ends, and saying so would take a new notice from the
worked-on desk. The Needs you line says it in every window that may
answer.

The setting is saved only on the desk that is worked on, in
`desk-work.json`. No file means Ask every time; a file that cannot be
read as a setting means Never allow. Every request is still checked
against the Space root, both admissions, the peer's key and the peer's
roster. A new admission on either side, the member leaving the Space, or
the teammate leaving its desk's roster or being archived there ends what
that teammate has waiting on a card, with a sentence that says it left. A
restart or a reconnect keeps the setting: only waiting cards and running
operations end with their connection.

A command runs as the desk's own user through the shell runner the local
tools use. Anywhere on the desk it starts in the home folder and is
handed `HOME`, `USER`, `LOGNAME`, `SHELL`, `PATH`, `LANG`, `LC_*`,
`TMPDIR` and `TERM=dumb`, not the desk's own environment; in the
teammate's own folder it gets the confined shell's own environment, its
`HOME` inside that folder. Stop, Never allow and a closed link end its
whole process group. With Whole machine on, the file tools are refused
inside Hotline's own data folder. A command is not, and a search that
starts above that folder walks into it: see the residual risk in
`docs/security.md`. With it off, the folder's wall keeps every tool out
of the rest of the data folder that holds it.

The card says which it is in a quiet line under its headline: "In its
own folder", or "Anywhere on this Mac" ("this computer" elsewhere, the
desk's name in a window on another computer), and a walled call shows
the folder as where it starts. Recent activity says the same after the
desk in each row's tag.

Recent activity says what ran: the teammate
and its desk, the command or the file tool's path on one line, how it
ended and when, with the whole text and the command's directory one press
away. An operation is recorded once it was permitted, by a card, by a
time allowed or by Always allow; a request that was denied or not answered leaves no record.
The text is cut to 500 characters and kept for the 20 operations the list
shows, in `desk-operations.sqlite3` in the desk's data folder, readable
by its owner alone. It is in no backup and not in the room log, and no
peer's request is answered from it. The person's seats read it, a page of
twenty at a time, newest first by when each operation started, so one that
finishes while its page is unread stays on it: Settings → Devices opens a desk's Recent
activity in a sheet from its opened row, and the phone reads it the same way. Its
head says who last chose the setting and when, from the newest twenty
changes the desk keeps beside the operations.
The journal's other rows stay ids and outcomes, the newest 2,000 and
none older than 90 days.

Both desks must announce `desk-tools-v1`. A desk from before it is
listed by `desk_list` as needing a Hotline update and is sent nothing. A
server must also announce `desk-host-v1`: a server from before it never
hosts work, so it is listed as a Hotline Server too old to host
teammates' work, and is sent nothing.

`desk_list` gives every desk it cannot work on its true reason: offline;
not on this Space's list of desks as the asking desk has it;
cross-desk communications off; needs a Hotline update; a server too old
to host work; Never allow; nobody connected who could answer; or, only
when that is what happened, "It did not answer."
A desk that also announces `desk-reach-v1` reads the reach; one that
does not would refuse `_meta` and reach anywhere, so it is sent only a
teammate with Whole machine on, saying nothing, and a teammate with it
off is told that desk needs an update and sends nothing.

### Folder grants are replaced, not migrated

The one setting deliberately replaces per-folder grants: a folder for one
teammate on one named peer, with a mode, an edit switch and a file
approval. None of that is offered, listed or honoured. A `desk-access.json`
saved by an earlier build is left on disk untouched and is never read, so
a desk on Never allow refuses even where an old folder grant names the
teammate and the folder, and a desk on Ask every time asks. The earlier
on/off switch of this branch never shipped and has no migration. A desk
on this build does not understand the folder listing of a desk on an
older one, and offers it nothing there.

The earlier tool, `use_desk`, and its actions are deleted with the
project adapter that served them (its filters for hidden paths and
credential files went with it: the tools are now the desk's own, with
their protections and no others). So is the SwiftUI preview: a teammate
that wants a picture of a view runs the build with `desk_shell`. An
operation's status can no longer be asked for; a call that may have run
says so, and the teammate looks before it repeats a command or a change.
The two journals still record each operation's id and outcome.

### An isolated computer belongs to one Space

Settings → Computers holds what a desk provides and no teammate's name.
Roles appear under each available desk on Settings → Devices. Open the
desk's row with its chevron to change Teammates or Computers, choose a
paired Relay, and see the work setting for the same desk. Computers uses the existing hosting offer.
Settings → Computers keeps the runtime, image, hosting status and Stop
and Resume controls. An older host without `deskTags` keeps its switch.
A desk cannot give up Teammates until its active roster is empty. To
restore or add a teammate afterward, turn Teammates back on first.
A running computer blocks removal of Computers until it has stopped.
A computer a desk
hosts is named there by the desk it came from, never by the teammate.
Each desk offers one running slot to its Space. A previous host can
still turn off its computer if its peer leaves.

Where one teammate's computer runs is that teammate's own setting, under
Computer: "Runs on", Automatic or a desk by name. The row is absent
while no other desk in the Space can run the computer or keeps its
files, so a single desk sees what it always did. An earlier build put a
per-teammate picker in Settings; that made the owner name every teammate
in a pane about machines, and it is gone.

The desk where the teammate lives chooses where its computer runs.
An offer saved by Beta 5 now covers the Space. No placement or start
begins while a teammate move is pending on either desk.

Automatic is decided by that controlling desk, once. The teammate's own
desk comes first when it has a container runtime, or when the computer
has a custom image, mounted folders or shared credentials, which only
its own desk can give it. Otherwise it is the offering desk with the
shortest round trip on the desk link that is reachable, compatible and
has room. Round trips within 10 ms of the shortest are one tie; a tie,
and a desk never timed, go to the desk with the most room and then to
the lower desk id, so the answer never depends on the order desks
answered in. A desk that cannot take the computer is not a candidate
however near it is.

The round trip costs nothing of its own. A desk link already answers the
first roster it is sent and a ping every 25 seconds; the controller
times those answers and keeps a smoothed figure (seven parts old, one
part new) in memory for the open link. No message, timer or file is
added, and a restart starts the figure again. Room is the number of
computers' disks the host can still keep, of its eight. The host adds it
to the answer it already gives when asked how it stands, and only for a
controller that says `space-room-v1`, since an older controller refuses
a field it does not know. A host from before the word reports no room
and ranks as having none: it is still chosen when it is the nearest, and
loses only a tie. Desks are asked how they stand when Settings →
Computers or a teammate's Computer page opens, after a change there, and
when a computer starts; a Space at rest sends and writes nothing about
computers.

The controlling desk saves the selected member before asking it to
start. Once assigned, the computer stays there even when stopped or
unreachable: Automatic chooses a desk the first time and never again.
There is no automatic migration, and when the assigned desk is away the
teammate is told in one sentence and nothing starts anywhere else. A
placement saved before Automatic existed stays exactly where it was. A
teammate with a computer on its own desk and nothing chosen shows
Automatic and stays on its own desk.

A different desk is chosen only by hand, and the window asks first: the
computer starts fresh on the new desk and its files stay on the old one.
The controller checks the new desk can take it before touching the old
one, then stops the old computer. It keeps the old desk's plan, so
choosing that desk again returns to the files left there and never to a
second empty disk; the question says which it will be. Files are never
copied between desks. A phone cannot choose a desk, as before, so the
row is not shown there. The host can stop a workload locally and require
a separate Resume before it runs again. Capacity and access to a desk's
projects are independent decisions.

The session keeps its normal local computer gate. The gate carries
bounded MCP requests over the encrypted desk link. The host supplies the
container's loopback address and bearer. A newly connected session
acquires a fresh handle. A missing disk requires investigation, so a
retry never substitutes an empty computer.

A request, and an answer of up to 640 KiB, cross in one packet. A full
screen as a picture is often larger, and a teammate on its own desk's
computer has no such limit, so a larger answer of up to 16 MiB crosses
in parts of 480 KiB: the host keeps it inside the running computer's
entry and the controller takes the parts at the pace its screens and
files keep, so other tools on the link are not held behind it. The
teammate's session is given the whole answer, byte for byte. The host
keeps four such answers a computer, forgets one nobody took a part of
for 45 seconds, and drops them all with the computer's entry. An answer
over 16 MiB, a request over 640 KiB, a fifth waiting answer, and a large
answer for a controlling desk from before `space-answer-v1` are each
answered with a sentence that says so, as the tool's failed result.
"The assigned desk did not answer" is kept for a desk that did not.

A Space computer's screen, files and `send_file` behave as they do for a
computer on the teammate's own desk. The controlling desk serves the
same viewer socket to the same seats and relays it to the host over the
desk link; the host alone holds the container's port and bearer and
opens the container's screen socket and file routes itself. The viewer's
protocol bytes are unchanged, so the phone and the desktop window need
no second protocol.

The link is request and response with a 1 MiB frame and a budget of 20
frames a second, so the screen is a numbered exchange, not a second
socket. The controller sends each turn with the input typed since the
last one; the host applies input in turn order and answers with the
frames waiting, in parts of at most 480 KiB. One exchange waits on the
host for up to 20 seconds so a new frame leaves at once, and a newer one
releases it. Measured on one Mac over a loopback link in a debug build,
a frame reaches the viewer in a median of 18 ms and a key reaches the
container in a median of 17 ms, 87 ms at worst; the ignored test
`a_frame_and_a_key_cross_a_loopback_link_at_an_interactive_pace` repeats
the measurement. Requests leave at most once every 70 ms, which bounds a
large frame or file at about 6 MiB a second.

Frames are differences, so none is dropped on the way. When a viewer is
slow the controller stops asking, the host stops reading the container's
socket at 4 MiB queued, and the container falls back to a full frame, as
it does for a slow local viewer. The host honours input only after that
viewer took control. A screen belongs to one start of the computer: a
stop, a pause, a withdrawn offer, a new link generation, or the teammate
leaving the controlling desk ends it, and its handle opens nothing
afterwards. A window that cannot reach the computer says why in one
sentence and tries again quietly. A host from before `space-screen-v1`
is said to need a Hotline update.

When the controlling desk is also the host, the window opens the
container's own page as it does for any local computer.

### Moving a teammate

Open the teammate's menu and choose Move. Pick a desk with Teammates
turned on under Runs on. The receiving desk needs the same agent.
Review the names, both desks and any schedules. The switch to keep
schedules running starts off. A schedule left paused during a move
stays paused even if you later enable background work. Add it again
to run it on the new desk.

Conversations, notes, memory and schedules travel. Anyone controlling
the destination can read what moves. Sign-ins, files, permissions and
running computers stay behind. Finish pending work and stop using
assigned computers first. Both desks keep their own backups.

A change to the team or its history requires a fresh review. A staged
copy can be discarded before retirement. Once the old desk retires the
selected teammates, reconnect both desks and choose Resume in Devices
to finish the same move. Keep both memberships intact. Take new backups
after the transfer. Never start a second copy from an old backup.

### Sharing an MCP server with the Space

A desk can share one of its own MCP servers with its Space in Settings →
Tools. Sharing offers the server to every desk. Which teammates get it is
each teammate's own setting on its own desk: All, the ones ticked, or
None. Each server gets a new id in the Space. Its revision advances when
its name or settings change. The desk's whole list has a revision too,
which also advances when a server stops being shared. Two desks can share servers with the same name.
The name then carries its desk's name in the teammate's session.

The desk that runs a server keeps it. Its command, address, variables,
keys and sign-ins never leave that desk. A teammate's desk connects to
each granted server through a loopback door of its own, with a bearer
for that one session. Both the native Hotline Agent and ACP agents use
that door the way they use the computer gate. Each request crosses the
existing encrypted link as a `hotline/tools` request under the
separate `space-mcp-v2` capability. Project tools keep their own
handler. The host checks the share, the Space root, both admissions,
communications and the live link on every list and call.

Each desk asks the others for their shared servers when a link opens,
when a host says its list changed, and once a minute. The last answer
and each server's tool list are kept, so a session can start
while the host is asleep. Calls then say the server is offline and
nothing ran. A teammate restarts only when the servers it was started
with no longer match what it is granted. A host going to sleep does
not restart anyone. A teammate whose MCP servers are set to None gets
no shared server either, and neither does a job run without MCP.

Only finding servers and listing tools is retried. A call is sent once.
Both desks record its id, the teammate, the asking desk, the host and
the outcome. If the reply is lost, the teammate reads Outcome unknown
with the call id, and must check what the server did before trying
again. Phones do not see or use shared servers in this release.
