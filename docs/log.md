# The log

Everything the room remembers is an event on a stream. A stream is an
append-only JSONL file — one event per line — folded by `id` when it is
read. `Log` in `crates/hotline-store/src/log/` is the only door to every
stream, and the only writer. Append and compact share one lock for the
whole log, because both are read-then-write: an append measures the file
to say where its bytes landed, and two of those at once would be told an
offset that is already taken. Opening a log touches nothing: a stream's
file is made when something is appended to it.

Six streams, one rule for all of them:

| Stream | File | One per |
| --- | --- | --- |
| `Room` | `room.jsonl` | room |
| `Tape(id)` | `transcripts/<id>/<epoch>.jsonl` | teammate |
| `Pair(key)` | `threads/<key>.jsonl` | pair |
| `Run(id)` | `runs/<id>.jsonl` | subagent run |
| `Side(id)` | `sides/<id>.jsonl` | side thread |
| `Call(id)` | `calls/<id>.jsonl` | direct voice call |

A subscriber is handed every event appended after it asked. History is
`Log::load`, not replayed on subscribe. A stream nobody is still
listening to is dropped from the map, so a client that names streams at
will cannot grow it for as long as the socket stays open. Publish happens
after the bytes are on disk, never before.

## Fold by id

Later lines win by `id`, and each id keeps the place it first appeared. A
tool call that moves from pending to completed is one line superseding
another, not a second entry. A line with no `id` is skipped. A torn final
line from an unclean exit is skipped.

`Log::compact` rewrites the file the stream is currently written to with
that fold. A fold that changes nothing skips the write. A tape's older
segments are closed history and are left alone, duplicates and all.

## Tombstones

A delete is not a new kind. It is the same kind and id again with
`"deleted": true`. The fold finds the tombstone instead of what it
replaced, which is also what makes a delete something a mirror can ship
rather than an absence it has to notice.

The roster is every `persona` event that is not deleted, in the order the
teammates first appeared. A setting tombstone is not an override: that
key's default stands again. A credential tombstone is not a credential.
A schedule tombstone is not a job.

## The tape

One segment per owner epoch, `transcripts/<id>/<epoch>.jsonl`. The open
segment — the one an append lands in — is the highest epoch on disk, or 1
for a tape that has none yet. The legacy flat file `transcripts/<id>.jsonl`
stands in for epoch 1 only when `1.jsonl` is not already there.

A reader never moves a flat file. The first write relocates it into
`1.jsonl` by rename and keeps its bytes. A writer that finds both the
flat file and `1.jsonl` refuses rather than guessing which is the tape.

This layout is the previous edition's, spelled the same way on purpose. The
workspace enables `serde_json`'s `preserve_order` so a line read and
written back keeps the key order it was written with. Tests pin a tape
this writes as byte-for-byte the file that Hotline's `transcript.ts` writer
produced for the same events, including after compact. Importing a data
directory copies tapes unchanged, and copies every thread those tapes
name whose key still has a teammate in this room.

`Log::append` on a tape answers which epoch, byte offset and bytes
landed, newline included. Offsets add up: the next write starts where
the last one ended.

An `agent` event is what the teammate said. `text` is the body. How a
reply is split into bubbles is [sessions.md](sessions.md#pacing).

## Threads

In code this stream is `StreamId::Pair`: *thread* now names any conversation
the room keeps ([threads.md](threads.md)), and this file layout, which is
unchanged, is the pair's. A pair is a stream like any other, minus the epochs: one file per pair,
`threads/<key>.jsonl`, and no segments. The key names the two
participants sorted by UTF-16 code unit, `ada~bob`. A key that does not
spell itself the same way again — unsorted, three-sided, or an id holding
`~`, `/` or `.` — is refused rather than written somewhere surprising.

Beside the stream sits a JSON sidecar, `threads/<key>.json`. It is not
events: it is a record of who is in the room, rewritten in place through
a temporary file. The bytes the tests pin against the previous edition are
`version` 1, the two ids (`a`, `b`), `sides`, `sessions`, `createdAt`,
`updatedAt`, and optional `labels`. The file is read as free-form JSON so
a field a newer build added is not dropped on the next label write. A
sidecar whose `version` is not 1 is ignored as a sidecar. A conversation
exists from the moment its sidecar is opened, whether or not anybody has
said anything yet; listing threads reads the sidecars, not the streams.
A pair is not offered to the search index yet: the index is over what
teammates say to the user, and what is said in their own threads.

Import copies a thread whose key names at least one teammate in this
room — sidecar and stream, byte for byte. A thread that already exists
here is left alone. A thread whose sides are both strangers is skipped.

A label for a side the roster cannot resolve is written onto an existing
sidecar. No sidecar, no invented one.

## Calls

A direct voice call is a stream of its own, `calls/<callId>.jsonl`, named by the
UUID the client minted for the call and checked like a side id. It has no
segments and no sidecar. It holds the call's `link` (rewritten as the call goes),
then the person's lines (`user`) and what the teammate said on the call, its
reply's spoken version (`agent`). A call recorded before 0.36 can also hold the
reports its front retold (`agent` with `relayed: true`), read as any `agent`
line. It is kept after the
call ends, and the teammate's search index reads it as it does a side thread. A
call with no teammate, a desk call, is not here: it is on the `voice-dispatcher`
tape.

## Side threads

A side thread is a stream of its own, `sides/<sideId>.jsonl`, with no segments
and no sidecar, named by a UUID the room mints and checked like a run id. It
holds, in order of first appearance, the thread's `link` (rewritten as
the thread goes, so it is also where the owner, title, state and saved agent
session are read from when the thread is parked, archived or continued), the
person's lines, and what the teammate said and did. A thread that is continued
goes on appending to the same stream. The one trace it leaves on the tape is the
same link. (A thread started before links has a `side` marker in its place, read
as the link it stands for.) A closed side thread's link is offered to the search
index as one message (title, outcome and closing note), and it replaces that
message each time the link is rewritten. What the person and the teammate said in the
thread is indexed too, as it is written, under the teammate and tagged with the
thread (`side:<sideId>`). See
[sessions.md](sessions.md#side-threads).

## Runs

A subagent's run is a stream of its own, `runs/<runId>.jsonl`, with no
segments and no sidecar. The run id is the id of the job that started it
and names the run everywhere: a run id that is not 1 to 64 letters,
digits and hyphens is refused rather than made into a path. The stream is
written the way a tape is — the same events, split and folded the same
way — and holds, in order of first appearance, the run's `subagent` line,
the task as a `user` event, and what the worker said and did. What was said
in it is offered to the search index, as it is written, under the teammate and
tagged `run:<runId>`.

The one trace a run leaves on its teammate's tape is its `subagent` line,
rewritten by id (`subagent:<runId>`) as the run goes:

```json
{"kind": "subagent", "id": "subagent:…", "ts": 1700000000000, "runId": "…", "title": "Check the crane", "status": "done", "elapsedMs": 41200}
```

`status` is `running`, `done`, `failed` or `cancelled`. `ts` is when the
run started, and the line keeps its place. `elapsedMs` is present once
the run has stopped. How a run is driven is [sessions.md](sessions.md#subagents).

## The room stream

`room.jsonl` holds the roster, the settings, the jobs that will wake a
teammate later, and the fact of each credential. One file, no epochs. The
folds are `room::roster`, `room::settings` and `room::schedules` in
`crates/hotline-room/src/room.rs`; the vault writes the credential events.
`kind` is the first key on every line this tree writes, because that is
the field a fold discriminates on and the one a reader of the raw file
looks for first.

A build leaves alone what a newer build wrote, since the update tracks let
a person open a newer build's data with an older one and go back. An
`exchange_pair` record is rewritten with the fields this build does not
know kept as they were, on the pair and on each request in it, and a
request this build cannot read, or that carries such a field, is written
back whole in its place and never moved (`session/exchanges/newer.rs`).
The field an older build wrote that this one no longer reads
(`crossing`) is not such a field: a request with only that is read, moved
and written back without it. The handoff a follow-up from before the inbox
continues (`continues`) is read, and written back as it was. A pair record this build
cannot read at all is never replaced, and nothing passes between its two
teammates here: an item between them, the person's Stop of them, and a
taken item's work are refused, saying a newer Hotline saved their
messages.

The person's Always for one teammate to hand another work is a
`collaboration_informed` record, `{"kind": "collaboration_informed", "id":
"collaboration:<from>:<to>", "from", "to", "footings": [..]}`, the footings
being where the receiver stood each time the person said Always: an agent's
id, or `hotline` and `hotline+machine` for Hotline Agent with Whole machine
off and on. A footing this build does not know, or one in a shape it cannot
read, is never in force here, and a grant or a Revoke rewrites the record
from the line found, so it and any field a newer build added stay. Revoke,
a deleted teammate and an unlinked desk write it `deleted: true`. A record
from before footings (0.50) is settled once as the room opens
(`session/consent.rs`, `upgrade`), and 0.50 reads one this build wrote as no
standing grant, since the teammate's `allowedSenders` it also needed is
never written now.

A teammate held at its hourly limit on quiet turns has a `quiet_limit`
record, `{"kind": "quiet_limit", "id": "quiet-limit:<personaId>",
"teammate", "held"}`, `held` being `paused` or `stopped` and null once the
person has let it go on (`session/inbox/limit.rs`). The id is never a
teammate's own, since the stream folds by id alone. It is rewritten from the
line found, so a field a newer build added stays, and a `held` this build
does not know holds the teammate as a pause does until the person answers.

An inbox item (`inbox_item` on a teammate's `inbox/<id>.jsonl`) is held to
the same rule. From 0.51 an item that crossed a link to this desk carries
`farId`, the sending desk's id for it (never a key here), and `farTold`, the
last of its fates that desk was told (`in`, `held`, `declined`, `dropped`,
`closed`, `expired`, `stopped`); what this desk keeps of the items its
teammates sent to a teammate on a linked desk is the same line on
`inbox/<deskId>@<personaId>.jsonl`, with `crossing` (`waiting`, `held`,
`in`) while it is open. A 0.50 build keeps all three as fields it does not
know, and never opens a file whose name has an `@`. A `desk_link` record
carries `paused: true` while the person has turned off taking items from
that desk; absent, it takes them. One that carries a field this build does not know, on the
item or on a receipt, is read and moved as any other, and every rewrite
keeps that field as it was found (`InboxItem::newer`), and so is a field it
wrote inside a thread the item names (`fromThread`, `about`, `work`) while
the item still names that thread (`InboxItem::nested`): a turn offering it,
the notice a busy receiver is handed, reading it, each sort, an answer, a
take and its letting go when the work cannot be queued, a work thread's
start and result, the person's Stop of that work, its sender being told,
the person's card, expiry and the pick-up. One this
build cannot read at all, in a state or with an outcome (or any other
value) it does not know, is never rewritten, expired, woken or swept:
`read_inbox` lists it with its state and outcome as written, among the open
items or, when its state is `closed`, the closed ones, and among its
sender's sent ones; reading it with its id shows its words without marking
it seen; and a sort or a reply that names it is refused, saying a newer
Hotline saved it (`hotline_store::inbox::newer_of`). The window's inbox
pane lists it as a plain row that says a newer version saved it. A closed
item this build can read is removed once it has been kept the room's
`inboxKeepDays`; one it cannot read never is. As the desk opens each inbox
stream is written again with each item's latest line, a line this build
cannot read kept byte for byte (`Log::tidy`).

A setting nobody has set is the default: `defaultBackendId` is `"hotline"`
(Hotline Agent), `chapterIdleHours` is `8`, `inboxKeepDays` (how many days
a closed message between teammates is kept) is `30`, `linkPreviews` is
`true`, and `mcpServers` is an empty list.

### `persona`

The teammate's record as the contract serializes it, with `"kind":
"persona"` beside it. `id` is the teammate's. Always present:

| field | |
| --- | --- |
| `id` | the teammate |
| `name` | |
| `goal` | |
| `backendId` | |
| `cwd` | |
| `mcpPolicy` | `{mode, serverIds}` |
| `sessionCheckpoints` | `{backendId, sessionId}[]` |
| `createdAt`, `updatedAt` | milliseconds |

Present when they were set: `node`, `face`, `team`, `reach`
(`"workspace"` or `"machine"`), `modelId`, `modeId`, `harnessOverride`,
`hopNotice`, `webSearchPolicy`, `computer`, `lastSessionId`. A
`subagents` field an earlier build wrote is ignored: a subagent is not
configured per teammate.
A tombstone is `{"kind": "persona", "id": "…", "deleted": true}`. An
event that does not read as a `Persona` is skipped rather than fatal. A
record whose `id` is empty is skipped the same way: an id with no
characters in it cannot name a tape.

### `setting`

One preference. `id` names it, `value` holds it:

```json
{"kind": "setting", "id": "chapterIdleHours", "value": 2}
```

A tombstone is `{"kind": "setting", "id": "chapterIdleHours", "deleted": true}`.

### `credential`

The contract's `Credential` under that kind. The secret is never here.

```json
{
  "kind": "credential",
  "id": "…",
  "providerId": "openai",
  "credentialKind": "api_key",
  "label": "personal",
  "revoked": false,
  "createdAt": 1,
  "updatedAt": 1
}
```

A tombstone is `{"kind": "credential", "id": "…", "deleted": true}`.
Revoking writes the same fields with `revoked: true`; the secret stays
until delete takes it.

### `schedule`

A job, as the contract serializes it, with `"kind": "schedule"` beside it
— that slot is the stream's. The job's own kind (`schedule` once, `loop`
every interval) is recovered from `every` being present. `room::schedules`
is the jobs still waiting to fire, soonest first; `room::all_jobs` adds the
ones that have ended:

```json
{
  "kind": "schedule",
  "id": "…",
  "personaId": "ada",
  "when": 1700000001000,
  "prompt": "Check the order",
  "quiet": true,
  "nextAt": 1700000001000,
  "createdAt": 1
}
```

A loop carries `every` (milliseconds) instead of `when`. A calendar loop
carries `calendar` too, `{"at": "09:00", "days": ["mon", "tue", "wed",
"thu", "fri"]}` (a 24-hour time of day on the desk's clock and the days,
Monday first), with `every` a day, 86400000, so a build that knows only
`every` reads it as a daily loop. A calendar this build cannot read leaves
that daily loop. `quiet` and
`reminder` are stored only when true. A loop may carry its end: `goal` (a
sentence), `until` (milliseconds since epoch) and `times` (firings left).
The core adds `lastPost` (`{at, text}`, what the job last posted to the
chat), `skipped` (`{slot, at}`, a loop's latest run skipped for starting
over two hours after its time: when it was due and when it was skipped,
cleared when the loop next runs), `awaiting` (the ids of the teammates its
last run waits on for a reply to what it sent, cleared when it ends),
`fromItem` (the inbox item whose quiet turn made it, on a job a teammate
made in a turn one item woke)
and, once the job has fired its last or been cancelled, `endedAt`: an
ended job is written again rather than tombstoned, because its thread stays
readable. Every one of these is optional, so a job written before them reads
as it did. A tombstone is `{"kind": "schedule", "id": "…", "deleted": true}`.
The clock that fires these is [sessions.md](sessions.md#the-scheduler);
each job's firings are turns on its thread, `jobs/<id>.jsonl`, headed by the
thread's link.

Import reads the previous edition's `schedules.json` and appends each job
for a teammate in this room as a `schedule` event, the same shape
`schedule.create` writes. That file's `everyMs` is this event's `every`;
a one-shot that never carried `when` uses `nextAt` for both. A job
already present by id is left alone. A job whose teammate is not here
is skipped.

## Open loops

A teammate's open loops are `open_loop` lines on its own
`loops/<personaId>.jsonl` (`StreamId::Loops`), read by
`crates/hotline-store/src/loops.rs`. Each line is the whole `OpenLoop`
([wire.md](wire.md#open-loops)) with `kind` and a `ts` (when it closed,
else when it was last changed), written again under its id each time its
state or summary moves, so the fold is each loop as it stands. Only the core
writes it, under the room's loops lock (`session/loops.rs`). A line in a
state this build does not know is no loop here and is never rewritten; a
field it does not know is kept on every rewrite (`OpenLoop::newer`).

Every change appends the whole loop again, and the stream is read whole on
each turn's index and each minute's sweep, so as the desk opens each loops
stream is written again with each loop's latest line, a line this build
cannot read kept byte for byte (`Log::tidy`), as the inbox's is.

## Startup settle

Opening the room folds every living teammate's tape, and every thread
beside it, before anything is served from either. A permission card left
open by the last process is a button nobody is behind, so it is
superseded with `decision: "expired"`;
a `human_action` card still `pending` is the same fact and is superseded
with `status: "expired"`. A `subagent` line still `running` belongs to a
run that died with that process, so it is superseded with `status:
"cancelled"` on the tape and at the head of the run's own stream. Then the
tape is compacted and the search index
is synced, because the fold just rewrote files and a tape written by the
importer or the previous edition has never been indexed here at all. The idle
chapter sweep and the scheduler's clock start on the same open; those are
[sessions.md](sessions.md).

## The vault

Hotline-owned provider keys, subscription logins and MCP credentials use
macOS Keychain, Windows Credential Manager or Linux Secret Service through
`keyring`. Vault files hold versioned, opaque references and integrity digests,
not their secret values. Each reference is bound to its exact data-root path
and record path, so copying it into another connection does not copy access.
Large records use 2,000-byte chunks for Windows' credential size limit. A
replacement writes a new generation, verifies it, then durably replaces the
reference before deleting the previous generation. Failed writes preserve the
old credential; an uncertain filesystem commit keeps both generations for
recovery. Missing records and locked/unavailable stores remain distinct errors.
There is no plaintext fallback for migrated credentials.

Existing JSON credentials migrate on first use. A failed migration preserves
the original bytes and refuses credential use. MCP launch arguments and
environment values migrate once, when the vault opens; starting a source
only reads the settings fold. The core atomically rewrites the room fold
after storing those values, removing superseded settings that also contained
secrets. An unavailable store, or a room line the pass cannot read, leaves
the original room untouched, is logged, and keeps Settings accessible, where
each source it could not move shows as waiting for migration. Only those
sources are held back: starting one retries the migration and refuses to
start it with the values still in the room. Window responses and subscriptions redact unmigrated
launch values. HTTP endpoints cannot contain userinfo, queries or fragments;
tokens belong in the authentication fields. Legacy endpoints with those parts
are hidden and cannot connect until replaced in Settings. Replacing or deleting
sources also compacts their old room history. Failed migrations preserve the
original files for recovery; this does not erase copies in external backups.

ChatGPT and Copilot use Rig's injectable token store, backed by the vault's
`CredentialFile`. Their `auth.json` and `copilot.json` become references on
first read; older Copilot `access-token` and `api-key.json` are removed only
after their combined record is stored and verified. The explicitly selected
`--store file` backend applies to these logins too. Unix vault directories
use `0700` and files `0600`. Windows creates directories with a protected
DACL for the current user and SYSTEM, repairs existing vault ACLs through
handles, and rejects reparse points.

Create writes the secret first, then the room event. Delete takes the secret
first, then the tombstone. Shared locks serialize mutation and OAuth refresh.
`list` returns room metadata; `provider_auth` resolves the first active
credential for each provider and surfaces unavailable storage as a connection
error. Model lists and manual model IDs remain ordinary non-secret vault data.

Linux needs a session D-Bus and an unlocked Secret Service, such as GNOME
Keyring or KWallet. Copying the Hotline data directory alone does not transfer
native-store credentials: reconnect providers and tool sources on the new
machine or data-root path. The store does not grant agents access to unrelated
credentials. What a teammate may use is a separate, explicit grant: the
shared secrets below.

### Shared secrets

`vault/shared/<NAME>.json` is one opaque reference per secret the operator
stored for teammates, the same record kind as above; the name is the
environment variable a granted computer finds the value under, and the
reference file's own modification time is when the value last changed. There
is no room event for a shared secret: the list is the directory, so nothing
about one is ever appended to a stream, and storing or deleting one never
rewrites another. The value is read back in exactly one place, the grant that
hands it to a teammate's computer (`session::Room::hand_secrets`); the window
sees names and dates. Which teammate gets which name is
`persona.secrets` on the teammate's record, which is names only; a record
written before secrets were the teammate's own carries them as
`computer.secrets`, and the roster reads them from there as the teammate's
(`Persona::from_record`) until the next write puts them on the teammate.

## The search index

`index.sqlite` is FTS5 over every teammate's messages and chapters. The
JSONL is the record; the index is a derivative, rebuilt from the tape
whenever they disagree, and safe to delete. A missing or damaged index
answers no hits and never costs a record.

The one connection that creates the file is `store::search::Indexer`, in
the process that owns the tapes. A question is asked over a read-only
connection that creates nothing. Live appends are offered to the indexer
as they land; import calls `sync`, which re-reads a tape whose size or
mtime differs from the stamp last written. A failed import sync is a
note on the report rather than a failed import, because the index is
rebuildable and the next start will catch up. A schema change is a new
`CREATE` and a rebuild — nothing migrates this file.

Two things are indexed. Messages answer "where did we say X", on the tape and
in the teammate's side threads and runs. A line from a thread has a row in
`message_threads` naming it, and a rebuild re-reads the threads a tape holds a
marker for. The window's search (`search.all`, from the field in the rail's
dock, which also matches teammates by name and lists the open conversation's
chapters when nothing is typed; `search.thread` stays on the wire) offers only
the tape's lines, because a hit must open; the agent's `search_thread` offers both. Chapters —
title, note, tags — answer "what was that thing we did in June". Chapter
hits come first. Each word becomes a quoted prefix term; the words are
ANDed, then ORed if nothing matched. A teammate's open loops are indexed as
lines of its own (`loop:<id>`), by key and summary, so an archived one is
still found.

The wire that subscribes to these streams is [wire.md](wire.md). What a
session writes onto a tape is [sessions.md](sessions.md).
