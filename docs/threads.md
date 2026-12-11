# Threads

A thread is a conversation the room keeps: an append-only stream with the
people and teammates in it, a parent it belongs to, a state, and the agent
that answers in it. The DM with a teammate, a side thread, an exchange
between two teammates, a voice call, a subagent run and a job are all
threads.
They differ only in policy. The decision and its trade-offs are in
[ADR 0001](adr/0001-threads-are-a-primitive.md); this document is the
design and the plan.

This describes the target. Until the phases below land, each kind still runs
on its own code. [Today](#today) is the map of that code. Phases 1 to 9 have
landed: [what is built](#built-so-far) says where, and where it differs from
what is written here.

## The model

```rust
pub struct Thread {
    pub id: ThreadId,
    pub kind: ThreadKind,            // Dm | Side | Pair | Call | Run
    pub parent: Option<ThreadLink>,  // the thread and the event it hangs off
    pub participants: Vec<Participant>, // Person | Persona(id) | Voice(persona)
    pub state: ThreadState,          // Live | Parked | Closed(End)
    pub title: Option<String>,
    pub binding: Option<AgentBinding>, // backend, session id, when it was saved
    pub note: Option<Note>,          // the closing note, chapter-shaped
}
```

A thread's events are the `TranscriptEvent`s the DM already uses. A kind adds
no new event shapes for its conversation, so one transcript renders every
thread.

**Policy** is what a kind decides. It is a value, not a subclass:

| Policy | What it decides |
| --- | --- |
| `seed` | The context a fresh agent gets: preamble, the parent's chapter note, the parent's tail, the thread's own history. |
| `tools` | Which teammate tools are served. Always a subset of the parent's. |
| `lease` | How authority derives from the parent: same, scoped, or without the computer. Never wider. |
| `idle` | When an idle thread parks or closes, and whether a restart parks or closes it. |
| `limit` | How many may be live per teammate, and what happens at the cap. |
| `surface` | What the parent shows: a link marker, a delivery on close, a push for cards. |
| `answer` | Who may answer cards raised in it: the person, or nobody (they expire). |

## The shared machinery

**One write path.** `Threads::write(thread, event)` is the only way an event
reaches a thread. It:

- appends to the stream
- indexes the event for search
- raises cards and routes them to the person's answer path, or expires them
  when the policy says nobody answers
- pushes to the phone when the policy surfaces cards
- mirrors to a live call on the parent DM
- updates unread and the roster's `waiting` flag

The tape path is the only one that does most of this today.

**One runtime.**

- **Agent builder.** `Threads::agent(thread)` builds the agent from the
  binding and the policy. It makes the folder, materializes `AGENTS.md`,
  handles the computer, and picks the preamble and history.
- **Turns.** `Turns` and the turn loop exist once and are keyed by thread.
- **Resume.** It is one mechanism. A binding's session id is resumed through
  the ACP child when it can reopen it. Otherwise the agent is seeded from the
  thread's own stream: history for Hotline Agent, a fenced transcript for an
  ACP child.

**One lifecycle.**

- **States.** `Live` has an agent. `Parked` has no agent, and saying
  something wakes it. `Closed` is read-only until continued.
- **Sweep and settle.** One sweep applies each thread's `idle` policy. One
  restart settle parks or closes orphaned threads and expires dead cards.
- **Closing note.** Closing writes the note through the same summariser
  chapters use.

**Typed links.**

- **Link marker.** A thread with a parent writes one `link` event on the
  parent: `{thread, kind, title, state, outcome}`. It is rewritten by id as
  the thread changes. This replaces the four marker id schemes (`side:`,
  `subagent:`, `xthread:`, `exchange-paused:`).
- **Deliveries.** A result flows back as a delivery whose provenance is a
  field (`from: {thread, kind, request}`). The turn loop no longer parses id
  prefixes (`handoff:`, `exchange-result:`, `human-answer:`, `voice:…`).

**One wire surface.**

- **Commands.** `thread.list | open | prompt | cancel | park | close |
  continue | answer`.
- **Subscription.** `{thread: id}`, with one `ThreadDelta` for streaming text
  and thoughts.
- **Old shapes.** The existing commands (`side.*`, `peers.*`, the
  side-specific deltas) stay as thin aliases until phones on older builds have
  aged out. `voice.*` stays as the call control surface; the call's
  conversation is a thread.

**One client view per client.** `useThread(id)` and one conversation view
render any thread. They are already the main transcript and composer that the
side-thread pane reuses. On the phone it is one hook and one sheet in place of
`use-peer-thread`, `use-side` and `use-run`.

## Kinds as policy

| | DM | Side (work thread) | Pair (before the inbox) | Call | Run | Job |
| --- | --- | --- | --- | --- | --- | --- |
| Parent | — | DM, and the opener's DM when a colleague's item opened it | both DMs | DM | DM | DM, listed with the teammate's jobs rather than drawn on it |
| Agent | main session | the teammate's own agent, full tools | none: nothing is written to a pair now; teammates reach each other through their inbox | Turn by turn: the teammate on the shared work-thread occupant; live front delegation waits for S6 | a clone of the home agent, the reading tools | a clone of the home agent, the home thread's tools but the chapter moves, `react`, `open_link` and scheduling; built per firing from its running note |
| Lease | the teammate's | the teammate's; the computer through an exclusive lease | none of its own: each request holds both teammates' lasting leases, and the turn answering it runs under its thread's | the teammate’s own lease, including the exclusive computer lease | scoped child of the asking session's; the same computer lease | scoped child of the teammate's, revoked when its agent is let go of; the same computer lease |
| Idle | chapters (setting) | park at 3 h; a thread a taken item opened closes with its result | nothing to park | voice detaches at 10 min; thread parks after the closing note, at least 30 s after hang-up | ends with the run | park after each firing; a person's turn parks at 10 min |
| Restart | resume | park | an ask from before the inbox still open ends as unanswered, its sender told by Hotline's notice in its inbox | park, transcript and binding kept | cancel | park; what came back and was not yet heard is handed over again, or to the DM once the job has ended |
| Limit | one | three live per teammate, park the idlest; taken work queues when all are mid-turn | none per pair; the brake counts every inbox item and reply between the two | one live call agent per teammate | job limits | one firing at a time; an overlapping one is skipped and said |
| Cards | person | person, pushed; `request_human` lands here | none | person, on the thread | expire | person, pushed, `thread.answer`; `request_human` lands here |
| Search | indexed | indexed | indexed under both teammates | indexed | indexed | indexed as written |
| Thread index | each turn, whole or "unchanged" | each turn, whole or "unchanged" | none: no turns of its own | each turn, as a work thread | its parent's line and the asides about it | its parent's line and the asides about it |

Teammates reach each other through their inbox
([design/agent-inbox.md](design/agent-inbox.md)), which is no thread: items
are kept on the receiver's stream, and each teammate's turns open with the
inbox section of their thread index. Work a teammate takes from its inbox is
a side thread: opened for the receiver by its own `update_inbox`, with the
item's sender as its opener. Its result returns to the sender's inbox as an
item that answers the one taken. No chat opens between two teammates.

Chapters stay specific to the DM. A side thread long enough to need chapters
should become a teammate.

## Storage

The stream files stay where they are, and no history is migrated:

| Kind | File |
| --- | --- |
| DM | `transcripts/<persona>/<epoch>.jsonl` |
| Side | `sides/<id>.jsonl` |
| Pair | `threads/<key>.jsonl` + sidecar; renamed `Pair` in code. A pair with a teammate on a linked desk is keyed by its `deskId/personaId` (the `/` escaped in the file name), and each desk keeps its own copy (ADR 0003) |
| Run | `runs/<id>.jsonl` |
| Call | `calls/<id>.jsonl` (new) |
| Job | `jobs/<id>.jsonl`, under the job's id on the room stream (new) |

A teammate's inbox, `inbox/<id>.jsonl`, is a stream of the teammate's but no
thread: the items sent to it, each written again under its id as it moves
([sessions.md](sessions.md#the-inbox)). An item sent leaves an `inbox_sent`
line on the thread it was sent from, and each sort an `inbox_sorted` line on
the receiver's DM. A teammate's asides, `asides/<id>.jsonl`, are likewise a
stream and no thread: what an inbound source left it, heard at the start of
its next turn in a thread ([sessions.md](sessions.md#asides)). The files an
item carries wait in `files-between/inbox-<item id>/` on the desk until the
person's first-contact card lets it in, and are then copied into the
recipient's received folder on the desk, `received/<recipient>/<sender>/`,
which it may read and not change
([sessions.md](sessions.md#files-between-teammates)); no thread holds them.

The thread records themselves (state, binding, title, note) live where each
kind keeps them today: the marker line, the sidecar, the persona record. They
are read through one `ThreadStore` trait. A later phase may consolidate them;
nothing here requires it.

## Phases

Each phase is its own PR, or a few, and keeps every existing test green. The
DM is ported last, because it has the most to lose.

1. **The type and the store.** Add `Thread`, `ThreadKind`, `ThreadState`,
   `ThreadLink`, `AgentBinding` and `ThreadStore` over the existing records.
   Rename the pair stream to `Pair` in code.
   *Done when:* every existing stream can be listed and loaded as a `Thread`
   with no behaviour change. **Done.**
2. **One write path.** `Threads::write` with indexing, cards, push, call
   mirror, unread and waiting, applied first to sides and runs.
   *Done when:* side cards push to the phone and set the roster's `waiting`,
   and run cards expire instead of hanging. **Done.**
3. **One runtime.** Merge the agent builders, `Turns` and the turn loops, and
   put resume behind one mechanism. Port sides first, then runs.
   *Done when:* there is one `Turns` and the side and run builders are gone.
   **Done**, for sides and runs; the DM and pairs follow in phases 6 and 7.
4. **One lifecycle.** One sweep, one restart settle, one closing note, and
   the link marker with typed delivery provenance.
   *Done when:* the four settle functions and four sweeps are one each, and
   the turn loop has no id-prefix parsing for the ported kinds. **Done**, for
   sides and runs, with the others hooked in.
5. **Calls are threads.** Persist the call transcript to `calls/<id>.jsonl`,
   index it, link it to the DM, and let a closed call be read back.
   *Done when:* a call's lines survive a restart and `search_thread` finds
   them. **Done**, for direct calls.
6. **Work threads, and pairs on the shared path.** Handoffs and side threads
   become one kind: a work thread, opened by the person or a teammate, served by
   the target's own agent with the full toolset, sharing its computer through a
   lease, and returning its note to the opener. Asks stay lightweight pair
   threads, written, indexed and answered through the shared path.
   *Done when:* a handoff runs in its own thread while the target's DM answers
   the person, its result returns to the sender's DM, the computer lease
   serializes two threads, a card raised in a peer turn can be answered, and
   pair threads are searchable. **Done.** Peer read receipts stay a pair-stream
   concern (see below).
7. **The DM is a thread.** Move the main session onto the runtime and the
   lifecycle, keeping chapters as DM policy.
   *Done when:* `run_turns` is the shared turn loop. **Done**: `Room::run_queue`
   serves the DM and work threads, and `start_now` builds through
   `Room::thread_agent`.
8. **The wire.** Add `thread.*`, `{thread: id}` and `ThreadDelta`, and alias
   the old commands. Regenerate the contract, and check it is complete.
   *Done when:* both shapes pass the wire tests. **Done.**
9. **The desktop.** One `useThread`, and one view for the dock, peer threads,
   runs and calls.
   *Done when:* `useSide`, `useThread` (pair), `useRun` and their
   components are one hook and one view. **Done.**
10. **The phone.** The same, in the mobile repo, behind a `threads2`
    capability so older desks keep working.
    *Done when:* the phone opens any kind of thread in one sheet.

## Built so far

**Phase 1.** `crates/hotline-core/src/thread/` holds `Thread`, `ThreadId`,
`ThreadKind`, `ThreadState`, `End`, `ThreadLink`, `AgentBinding`,
`Participant`, `Policy` and `ThreadStore`. `ThreadStore::load`, `list` and
`all` fold the records each kind keeps and write nothing. The pair stream is
`StreamId::Pair` in code, with the same files.

**Phase 2.** `Threads::write` is in `session/threads.rs`, beside the room
whose fields it touches. Sides and runs write through it (`write_side` and
`append_run` are gone, and so are the direct appends of their markers). The
search index tags a line from a thread (`message_threads`), keeps it across a
rebuild, and offers it to `search_thread`.

Where this differs from the design above:

- **`ThreadStore` is a struct, not a trait.** It has one implementation, and a
  trait can be cut from it when a second reads a different record.
- **`AgentBinding` has no save time.** No record keeps one, and nothing reads
  it. **`note` is the marker's text**, not a chapter-shaped `Note`, until the
  closing note is shared in phase 4.
- **`ThreadId` carries the kind**, so a `Thread` has no `kind` field of its
  own; `thread.kind()` reads it.
- **A pair has no parent**, because the model has one and a pair hangs off two
  DMs. A run's parent is found from the marker on the teammate's tape, since
  the run's own marker does not name its owner.
- **A record's word is the state.** A side or run a dead process left `Live`
  loads as `Live`, a pair, a conversation two teammates had before the inbox,
  is always `Parked`, kept to read, and a DM is always `Live`. The room's settle still parks the
  orphans. The store cannot tell a stopped DM from a running one.
- **`write` takes the teammate too**: `write(thread, persona_id, event)`. A
  run's id does not say whose it is, and the index, the push and the roster row
  are all the teammate's.
- **`Policy` holds only what the write path reads**: `answer` and `surface`
  (push, call mirror, index). The other policies arrive with the phases that
  read them.
- **The DM, pairs and calls are not on the write path yet.** `write` hands a DM
  to the tape's own door and refuses the other two with a log line. Each is
  ported in its own phase.
- **Only a permission is routed as a card.** The other cards (`request_human`,
  a passkey) are written to the tape by the session that parks on them, not by
  a thread's agent.
- **Unread is not written.** A client counts it against each thread's newest
  line; a write's part is to land that line and wake the roster row. What the
  server could own is the phase 6 read receipts.
- **The window's search stays on the tape.** `search.thread` and `search.all`
  do not offer a thread's lines, because a hit there could not open: phase 9
  gives it somewhere to go. The agent's `search_thread` offers them, with a
  `thread` field on the hit.
- **The call mirror is the existing `voice.card`.** A card in a side thread
  reaches a live call the way one on the tape does; the mirror is not tested
  at the call level yet.

**Phase 3.** `Room::thread_agent` in `session/agent.rs` builds the agent of a
side thread or a run from its kind's `Policy`, which now also holds `seed`,
`tools`, `lease` and `computer`. `bring_up` and `run_to_end` call it, and
`side_agent` and the run's own builder are gone. `session/turns.rs` holds the
one `Turns` (generic over the line it queues, so the DM's `Wired` lines use it
too) and `Threads::turn`, the turn both a side's loop and a run take: it drives
the agent, writes through `Threads::write`, delivers a refusal, and emits a
side's live deltas. Resume is in the builder: the binding is read from the
thread's own record, a child is asked to reopen it, and otherwise the agent is
seeded from the thread's stream.

Where this differs from the design above:

- **The builder is `Room::thread_agent`, not `Threads::agent`.** The tools
  hold a `Weak<Room>` made from an `Arc<Room>`, and `Threads` borrows a `&Room`.
  It moves onto `Threads` if that borrow becomes an `Arc`.
- **The lease is made before the agent.** `lease_of(kind, parent)` derives it
  from the kind's policy, and the caller passes it in, because a run's drop
  guard has to revoke it even when the start is cancelled halfway. A side's
  `Independent` lease is its own epoch; a run's is `Scoped`; the DM's and a
  pair's rows are set but nothing reads them yet.
- **A thread's own history is read by the builder.** A policy `seed` decides
  whether a kind has any: a side does, a run does not, though its stream already
  holds its task and marker when it starts.
- **A work thread opens before its agent exists.** Building the agent takes
  seconds: the computer's lease, the skills and `AGENTS.md`, reading the
  conversation the thread was started beside, then the harness's own start-up
  (an ACP child is spawned, initialised and given a session; Hotline Agent
  connects each granted MCP server). `Room::bring_up` does only what must be
  decided at once: the teammate's lease, the place under the cap, the thread's
  own lease, publication under the lifecycle lock, and the link and marker. The
  thread holds the claim on its queue from then on, so the task, or a line the
  person says, or a handoff, is written to the stream at once and waits behind
  the start. `Room::launch` builds the agent on its own task, and when it is up
  the first turn runs (`Room::run_queue`), so the first line is delivered the
  moment the agent is ready. Until then the thread is `working` on the roster and
  in its summary only while a line waits for the agent, which is how the window
  and the phone show it starting; one brought back, or opened, with nothing to
  say runs no turn and is not `working`, though it holds its queue. Lines
  written meanwhile are left out of the history the agent is seeded with
  (`Opening::heard_from`), so it hears each once. A start that fails writes an
  error notice in the thread and puts it away: a thread that had never run is
  closed as failed, one brought back from a park or an archive is parked, and a
  handoff's sender is told the thread could not start. A thread ended while its
  agent is starting stays ended: the start stops the agent it built. The
  conversation's tape is read off the async workers, and only its last lines are
  kept.
- **The run's one turn is `Threads::turn`, not a loop.** A run has no queue, so
  there is one `Turns` and no second turn loop for it to use; the loop over a
  queue is `Room::run_queue`, which the DM and a side share (below).
- **Not moved:** `start_now` (phase 7) still built its own agent. The builder
  already granted the computer when a kind's policy said so, but that branch
  had no caller and no test until it moved. The skills
  index is not materialised by the builder: a side and a run share the main
  session's folder, where `start_now` already wrote it.
- **Resume is not tested beyond a thread's own record.** The existing
  side-thread tests cover a reopened session and a refused one; the selection
  rule is a pure function with its own test.

**Phase 4.** `session/lifecycle.rs` holds the lifecycle once. `Room::sweep`
applies each kind's `idle` policy (`Policy::idle`): a side thread is parked
there, and a run has none. It calls `sweep_chapters` for the DM; a pair has no
agent to park. `Room::settle` replaces `settle_tapes`,
`settle_orphaned_sides` and `settle_orphaned_subagents`: it expires dead cards on
every tape and pair, moves each live thread by the kind's `restart` policy, and
calls `reconcile_exchanges`. `Room::queue_closing_note` is the one closing-note
path, read from the kind's `closing_note` policy. `thread::Link` is the `link`
event a thread leaves on its parent and heads its own stream with, written by
`Room::write_link` under one id and rewritten as the thread goes; `Link::read`
also reads the old `side` and `subagent` markers, and `Link::wire` turns a link
back into one on its way to a client. A delivery carries `from:
{thread, kind, request}` (`DeliveryFrom`).

Where this differs from the design above:

- **The link is the stored model; clients are sent the old markers.** Phones on
  current builds read `side` and `subagent` and nothing else of a thread, so
  `Link::wire` (a tape's snapshot, its pages and live events, and a thread's own
  stream) sends the shape each kind has always had. A wire change would have
  left those phones with no marker at all. The contract has no `link`; it moves
  with the wire in phase 8, when `thread.*` is added and the markers can go.
- **A link's fields are the design's plus what the marker held.** `thread` and
  `kind` of the design are `thread` and `threadKind`, since the event's own
  `kind` is `link`. `state` is `live`, `parked` or `closed`, `end` says how, and
  `outcome` is the one line. The saved session (`sessionId`, `backendId`), the
  closing `note` and a run's `elapsedMs` ride on it, because the thread's own
  record is read from it.
- **An old marker keeps its id.** A thread started before links is rewritten as
  a link under the id it has (`side:<id>`, `subagent:<id>`), so it is replaced in
  place. New threads are `link:<kind>:<key>`.
- **`xthread:` and `exchange-paused:` are untouched** (phase 6).
- **No id-prefix parsing could be removed.** The kinds ported so far, sides and
  runs, deliver nothing into a DM by id; every producer of `voice:`,
  `handoff:`, `exchange-result:` and `human-answer:` is a kind ported in phases
  5 to 7. The delivery is written with `from` now (`delivery_from`, for the
  pair's and the person's answers), so those reads move onto it with their
  producers. `run_turns` says so where it reads the ids.
- **`recover_exchanges` is started with the sweep, not called from the settle.**
  It is async and waits the first sweep's delay for the rooms to come up;
  `reconcile_exchanges` is called from the settle.
- **The live handles are not one yet.** `LiveSide` and `Running` each hold
  their own driver and lease and close through `end_side` and `Running::settle`.
  They write the same link and take the same note, but a single close waits for
  the DM and pairs to have handles of their own (phases 6 and 7).
- **A run in the sweep is listed, not handled.** The sweep walks the runs on the
  roster and finds `Idle::Never`. A call's row (`Close` at ten minutes) is set,
  and the voice's own clock still ends a call, until phase 5.
- **`Room::me`** is the room's own weak handle, replacing the one `Sides` kept
  for the closing note.

**Phase 5.** A direct call (one with a teammate) is a thread of kind `Call`.
`ThreadId::stream()` is `StreamId::Call`, `calls/<id>.jsonl`, and
`Threads::write` takes it. `voice/record.rs` is the call's writer: the call
pushes each person and voice line on a channel and a task of its own appends
them in order, so nothing on the live path waits on a file or the index. The same task writes the call's link (`Room::call_began`,
`call_ended`, which also queue the closing note) with its `outcome` ("Hung up",
"Went quiet", ...) and its `end`. `search_teammate` indexes a call's stream
with side and run lines, named `call:<id>`. The call keeps no memory of its
own: what was said on it is a turn of the teammate's session, which remembers
it as its conversation. The call's quiet clock is gone from the
voice: `Calls::quiet` reports how long each call has been quiet, and
`Room::sweep` applies the `Call` policy's `Idle::Close(QUIET_MS)`. `settle`
closes a call the last process left live as stopped, at the time of its last
line. A direct call's turn names its thread (`Wired::from`, `Origin::from`), so
the `voice:` id is read only for the desk's calls.

Where this differs from the design above:

- **Desk calls stay on the `voice-dispatcher` tape.** They name no teammate, so
  they have no DM to hang off, and the dispatcher reads that tape's tail as what
  was said on the desk lately, across calls. A thread per desk call would take
  that context away. They are indexed as before, still end in the sweep, and
  have no thread or marker.
- **The client marker is `call`, additive.** `Link::wire` sends a call's link as
  `TranscriptEvent::Call` (`callId`, `title`, `status`, `durationMs`,
  `outcome`). The desktop draws a quiet line, "Weekly recap · 4 min · Hung up". It has
  no Open yet: reading a closed call in the pane waits for the thread view
  (phase 9). The phone drops transcript kinds it does not know (its tape filter
  and renderer have no case for them), so no capability gate was needed.
- **Memory is rebuilt only for a call taken up again.** A call id is minted by
  the client for each call, so this matters for a call re-opened under its id;
  the rest of the call's lines are read from the thread by nothing else yet.
- **A call that settles has no `parked` state.** Its restart row is `Close`
  (stopped), as designed; there is nothing to resume.

**Phase 6.** Work threads (BRO-201).

- **One kind.** `ThreadKind::Side` is the work thread: the name stays as the
  stored and wire name so every old link, marker and phone build keeps working.
  The policy's tool variant is `Tools::Work`. A `Link` gained an optional
  `opener` (`openerId`/`openerName`); the `side` marker and `SideThreadSummary`
  gained an additive `openedBy`. A teammate's handoff opens a work thread on the
  target (`dispatch_handoff`, `Sides::bring_up`) and never lands in the target's
  DM; the brief arrives as a `Delivery` with cause handoff whose
  `DeliveryFrom` is the sender's DM and the request. `write_link` also writes a
  copy of the link on the opener's tape (`<id>@<opener>`), so both DMs carry a
  marker with title, state and outcome.
- **Result.** When the handoff turn ends and no human gate is open, the thread
  closes (`End::Agent` or `End::Failed`), unless a follow-up handoff is already
  waiting in it (see [sessions.md](sessions.md); one from the same sender
  while the turn runs steers it, and the two end in one result), and the result is delivered to the
  sender's DM, or to the sender's work thread when it was sent from one
  (`reply_thread`), from the work thread (`delivery_source`). The `handoff:` and
  `exchange-result:` ids are only idempotency keys; the turn loop reads
  `Wired::from`. `Stop` on the exchange cancels and closes the thread.
- **Tools.** The same teammate tools as the main session, bar `new_chapter` and
  `resume_chapter`, plus `archive_thread`. `request_human` raises its card in
  the thread, pushed with the thread's id; `send_file` and `generate_image`
  post their file to the chat, stamped `from` the thread (`Room::post`), and
  leave a notice naming it there; a reply to what it `send`s is heard there. Schedules and loops stay with the
  persona, and each fires on a job thread of its own.
- **Cap.** `MAX_LIVE` is 3 live work threads per teammate, operator- and
  teammate-opened together; parked ones do not count. At the cap the idlest
  non-working thread parks. Helpers or background commands an agent left
  running hold its thread as working for at most `SIDE_IDLE_MS` (three hours)
  past its last turn (`LiveSide::holds_work_out`); after that the sweep parks
  it like any idle thread and writes a notice in it naming what was ended. A handoff arriving at a teammate whose places are
  all mid-turn stays `Queued` (`Sides::has_room`, polled by the exchange
  worker): nothing is interrupted or refused, and a person's thread is never
  parked for a colleague's request while it is working.
- **Computer lease.** `computer/gate.rs` puts a loopback proxy in front of the
  teammate's computer MCP URL, one per agent. `tools/call` takes the
  teammate's lease (`Leases::take`), waiting up to 20 s and otherwise telling the
  caller who has it; `tools/list` and `initialize` pass through. A thread keeps
  it until its turn ends, until it has been idle 30 s with no call in flight, or
  until its capability lease is revoked (the gate then closes). The main DM
  takes part under the key `dm`. It never widens a
  grant: the gate only forwards to the URL the thread was already granted.
- **Asks.** `Threads::write` takes Pair: the core writes each question and
  its answer there, indexed under both teammates, tagged `pair:<key>`, and a
  rebuild finds them from the pair files that name the teammate. A pair has no
  agent, so it raises no card and has nothing to sweep.
- **The pair's pane is the two teammates' one conversation.** A handoff's
  request and result are lines of the pair too, stamped `handoffThread`, and
  `PairPane` reads that work thread's stream under the request
  (`WorkBlocks`), every page of it, each handoff from its own delivery to the
  next. Once the result is on the pair the words it was made of are left out
  of the work. A handoff that failed or was stopped says so from the thread's
  link. The asides between the two come from `aside.list` for each, except the
  ones Hotline leaves about a result or a stop, which would repeat what is
  already there. A handoff from a teammate on a linked desk has its thread on
  that desk, so its line here is plain.

Where this differs from the design above:

- **Read receipts are not in the shared unread.** They are a per-message state
  on the pair stream the peer pane draws; folding them in would change the
  stream's shape for no new behaviour. They stay with `peers.mark_read`.
- **Queue, not park, for a handoff at a full teammate.** Parking a person's
  working thread for a colleague would break the first rule of the phase.
- **The old `Pair (handoff)` kind is gone.** Pair now means asks only, with the
  exchange bookkeeping (`exchange_pair` phases, `EXCHANGE_CAP`, first-contact
  approval) as pair policy. A handoff saved before this phase (no `thread`)
  that was waiting on a human is failed back to the sender on startup.
- **A result for a work-thread sender returns to that thread** and not the DM.

**Phase 7.** The DM is a thread (BRO-202).

- **One builder.** `start_now` builds through `Room::thread_agent` with the Dm
  policy and keeps the per-teammate start gate. The Dm row says what is its
  own: `Resume::Checkpoint` (the teammate's own checkpoint is the session it
  resumes, and the only one it writes), `Seed::chapters` (the open chapter's
  lines are the agent's history and the wake block is in its preamble),
  `Computer::Download` (a start does not wait for an image that is downloading;
  the agent is told, and the computer joins after the turn), and the folder and
  skills it writes. `thread_agent` also subscribes to the driver's info,
  unprompted and subagent streams before it starts, for the DM only, and returns
  them with the driver's whole start report (`ThreadAgent::started`). `start_now`
  is the room's part: the gate, the roster, the `Session` it publishes, the
  watches and the chapter it opens. The computer is held under `Driving` key `dm`
  (`agent::lease_key`, now the one place a thread's key is made).
- **One loop.** `Room::run_queue` (`session/turns.rs`) replaces `run_turns` and
  `run_side_turns`. A kind is an `Occupant`: `Session` in `session/dm.rs`,
  `LiveSide` in `session/sides.rs`. The turn is one `Threads::drive`, over
  `runner::drive_updates`, which tells a `Witness` what each update came to.
  `Threads::turn` (a work thread and a run) uses the `Told` witness; the DM's is
  `Heard`, which carries what is the DM's alone: the stamps of the funnel, read
  receipts, the checkpoint, the reply to a call and to the phone, push for a
  permission card, and steering a line into a turn in flight.
- **Chapters stay DM policy.** Begin, close and resume are unchanged. The idle
  sweep is the Dm row of `Room::sweep` (`Policy::of(Dm).idle == Idle::Chapters`),
  the one row that is awaited. Checkpoints are still stamped on the chapter
  marker, and `resume_chapter` still nudges.
- **Provenance is typed to the end.** A queued line carries `voice` (the call it
  was said on) and `spoken`, so the loop reads no ids. The producers of
  `human-answer:`, `handoff:` and `exchange-result:` ids already set
  `DeliveryFrom`; those ids are only idempotency keys now. The one place an id is
  still parsed is `stopping.rs`, which restores a line kept across a stop.

Where this differs from the design above:

- **The DM's and a work thread's lines are still two types.** `Wired` carries
  what a call and a delivery stamp on a line, and a work thread's `Line`
  carries a handoff; a job's `JobLine` carries its firing's authority. The
  loop is generic over the line, so one type was not needed to share it, and
  merging them would have put a firing's authority on every thread's line.
- **The DM's witness is its own.** The tape's write door stays
  `Room::write_value`: `Threads::write` hands a DM to it and does no push, call
  mirror or `wake_roster` for a DM. Those are the turn's (`Heard`), because the
  DM's push is fed by an update and not by the stored line, and a `wake_roster`
  on every DM card would add roster events no client expects.
- **`Idle::Chapters` is awaited.** Closing a chapter waits on its note, so
  `Room::sweep` does the Dm row on its own and calls `sweep_threads` for the
  others, which it still does synchronously.
- **`xthread:` and `exchange-paused:` stay as they are.** The first is the
  pair's `peer` marker, with an exchange count of its own that a client reads;
  the second is a card, not a link. Writing either through `write_link` would
  change a wire shape. Phase 8 was additive and left them (see its notes).
- **The two live handles are not one.** `Session` and `LiveSide` each hold their
  own driver and lease and close through their own door; `Occupant` is the
  seam where they meet, not a shared handle.
- **A pair has no session of its own** (threads phase 5, #203 group C). A
  question is answered in the recipient's own threads, each through its
  `Room::run_queue` occupant: the DM, a work thread or a job. First contact,
  the exchange cap and the dual leases remain the pair's.

**Phase 8.** The wire (BRO-203). The wire's part is in `wire/threads.rs`; the
protocol is in [wire.md](wire.md#threads) and the seats in
[security.md](security.md#thread-commands-on-the-wire-bro-203).

- **Commands.** `thread.list | open | prompt | cancel | park | close | continue
  | answer`, and `thread.page`, which is `tape.page` for any thread (a one-view
  client needs older lines of every kind). Each reads a `ThreadId` and is
  applied through the room method the old command called. `thread.list` is one
  `ThreadSummary` for every kind, built from `ThreadStore` and the stream's own
  end (`summarize`); `Room::park_side_thread` is the one new room method, since
  a person could archive a work thread but not park it. The old commands that
  have the same effect (`session.prompt`, `session.cancel`,
  `session.answer_permission`, `human.answer`, `side.prompt`, `side.cancel`,
  `side.archive`, `side.answer_permission`, `tape.page`) are these handlers; `side.start`, `side.continue`, `side.list`
  and `peers.list` answer their own kind's summary and still do.
- **The subscription.** `{"threadId": {kind, key}}`. `{"thread": key}` stays a
  pair's, because a phone on an older build sends it; a new variant is additive,
  and a union on `thread` was not. In a command's params `thread` is a
  `ThreadId`, since no old command used the name.
- **One delta.** The room broadcasts one `ThreadDelta` and nothing else
  (`turns.rs::delta_of`, called from `Heard::delta` and `Told::delta`), for every
  kind including a run. The door turns it into `agent_delta`/`thought_delta` or
  `side_agent_delta`/`side_thought_delta` for a socket that did not declare
  `threads2` (`wire::delta_for`), and drops it for a run, as before.
- **Capability.** The hello lists `threads2`; `client.hello` is the per-socket
  declaration (`Outbox::threads2`), read as each frame is made. A declaring
  socket is sent `link` events (`Link::threads2`), including for markers written
  before links, and `thread_delta`; an undeclaring one is sent `Link::wire` and
  the older deltas, as before. The contract gained `TranscriptEvent::Link`,
  `StreamDelta::ThreadDelta`, `Target::ThreadId`, the commands, `ThreadAnswer`,
  `ThreadSummary`, `ThreadId`, `ThreadEnd`, `DeltaKind` and `LinkState`; nothing
  was removed or renamed. The window needed two lines for that: a `Results`
  entry per new command in `ui/src/wire.ts`, and `tape.ts` ignoring
  `thread_delta`, which it is never sent.

Where this differs from the design above:

- **`thread.answer` takes a typed answer**, `{kind: "permission"|"human", …}`,
  because the two cards have different keys, and routes by kind and the kind's
  `Policy::answer`. A run's and a call's cards are refused (their policy is
  `Nobody`), a pair's is a permission only and the owner's.
- **Pair `cancel` and `continue` are the exchange's stop and resume**
  (`teammates.exchange_stop`, `teammates.exchange_resume`), the only things a
  person does to one. `park` and `close` on anything but a work thread are
  refused: the DM's lifecycle is its chapters, a pair parks itself in ten
  minutes, a call and a run are not the person's to end here.
- **`thread.open` opens a work thread only.** A DM exists, a pair is two
  teammates', a run is a teammate's and a call is `voice.*`'s.
- **`xthread:` and `exchange-paused:` are still not links**, so a `threads2`
  client is still sent a pair's `peer` marker and an exchange pause as they
  are. Moving them is a wire change for the phone to age out of.
- **The window keeps no hello.** The desk's own socket is sent none, so
  `client.hello` answers the capabilities as well.
- **A phone's list leaves pairs out**, as `peers.list` is refused it. (Since
  0.49 it lists them: a DM between teammates is a thread on the phone too,
  and it already subscribes to and pages one. `peers.list` stays refused.)
- **Unread and read receipts are still the client's** (`peers.mark_read` stays).

Notes for phase 9:

- One `useThread(id: ThreadId)` over `{"threadId"}`, `thread.page`,
  `thread.prompt` and the other verbs, and one view. Declare `threads2` with
  `client.hello` before the first subscription, then read `link` where the dock,
  the peer pane, the runs card and the call line each read their own marker
  (`side`, `subagent`, `call`), and `thread_delta` where each read its own
  delta. `useSide`, `useThread` (pair) and `useRun` are what it replaces.
- The dock's list is `thread.list {personaId}` filtered by kind. `state` and
  `end` are one vocabulary for every kind, `working` and `waiting` are on the
  row, and `opener` carries "from Mack". A call's row opens a closed call's
  transcript, which has had nowhere to go since phase 5; so does a run's.
- A card is answered with `thread.answer` whatever the kind; the client need
  not know which room method it is.
- The window's search (`search.thread`) still finds only a tape, and a thread's
  hits have no thread to open until the view exists.
- The old per-kind markers, deltas and their wire types can go once the phone
  has aged out of builds that need them (phase 10 is the phone's switch).

**Phase 9.** The desktop (BRO-204). The window reads the `threads2` wire and
has one hook and one view.

- **The declaration.** `Wire` sends `client.hello {capabilities: ["threads2"]}`
  as each socket opens and holds `open` (and the replay of every subscription)
  until it is answered or refused, so the declaration is in place before the
  first subscription. A core older than `client.hello` refuses it and the window
  carries on, but it is then sent the older markers and deltas, which it no
  longer draws: a desk that old shows no thread lines and no live words, so the
  window needs a core from this release.
- **One hook.** `useThread(id: ThreadId | null)` in `ui/src/tape.ts` is the
  old `TapeStore` made generic: one store per `{kind, key}` per desk, subscribed
  by `{threadId}`, paged by `thread.page`, with the same linger, keep-eight cache,
  per-frame delta queue and `earlier`. State changes in one pure reducer,
  `reduceThread` (snapshot, event, words, page, pull, left), which the tests drive.
  It returns the verbs bound to the thread: `prompt`, `cancel`, `close`, `resume`.
  `answerCard(thread, answer)` is `thread.answer`, which the permission and
  human cards in `Transcript` call whatever the kind. `useSide`, the pair
  `useThread`, `useRun` and `useTape` are gone.
- **The DM moved too.** The main conversation reads `useThread(dmOf(id))`: a
  `{threadId: {kind: "dm"}}` subscription is the same stream as `{tape}` and also
  forwards `computer_pull`, which is all `useTape` had that the others did not
  (`pulling` is simply never set on another kind). The DM's composer still sends
  `session.prompt` and `session.start`, not `thread.prompt`: it starts a session
  that is down and shows the line before the core writes it, and `thread.prompt`
  on a DM is that same command.
- **One view.** `ThreadPage.tsx`'s `ThreadView`, in the conversation's place, renders every kind with `Transcript`
  and `Composer`; `powersOf(kind, state)` (in `dock.ts`) is the one place that
  says what a kind allows: a work thread has the composer, Loop in…, End thread
  (Archive, before epic-28's phase 6) and Continue, a pair, a run and a call are
  read-only. Stop in a thread's header is the person's Stop (`thread.cancel`);
  the composer's Interrupt and Esc send it with `interrupt`, which only cuts
  the turn, and the main conversation's send `session.cancel` with it
  (sessions.md, "Stop and Interrupt"). A work thread a teammate handed over has
  the same: Stop there ends the handoff for good, Interrupt leaves it to the
  person's next line, and End thread there ends the handoff too:
  one press on it, from All threads, the menu's tree, the rail or a
  link in the chat, opens the thread itself in the conversation's place: the brief at the top, said whole
  in the opener's voice, then the teammate's steps, words and cards as they
  happen (`HandoffPane`), never a row that leads to the thread (George,
  2026-11-21). Work taken from an inbox item reads the same, the brief under
  Message with Open › to the item. The person's own lines are drawn as theirs,
  the thread's teammate's under its name. Who handed it over is said once, in
  the pane's head (From, To, and where answers go, or that the handoff has
  ended: `handoffEnded` on its row or link); no bar over the message box says
  it again. The message box sends into the thread whatever is above it. While
  its teammate waits on the person, the composer gives way to the one field
  they answer in. In a conversation a handoff's line is in the person's
  terms, "Huck handed this to Juno · title", never "handed you".
  Whether a thread runs a turn is the word of the roster row of the teammate
  whose agent it is (`turnRunning`), so a handoff open in its sender's pane goes
  idle when the receiver's turn ends; a pair, which no roster row follows, is
  the list's. The
  person's conversation with the teammate that took a handoff keeps one line
  for all the ones it is working on, not a link each (`handoffsUnderway`):
  a handoff counts while its roster row says its thread runs a turn or has a
  line waiting (`sides[].working`), so a thread Continue only opened, a parked
  one and one waiting on the person are not "Working on". A pair keeps its two named chairs
  (`speakers`) and sends `peers.mark_read` as it did; a handoff opened from its
  delivery line keeps its sender, request and reply-route note (`HandoffNote`).
  `Thread.tsx` (the peer aside) and the work card's run view (`RunWork`,
  `runPieces`) are gone; `Work` is the current turn's read-only steps.
- **The list.** `thread.list {personaId}`, grouped by `groupThreads`: work threads
  first (waiting, running, open, parked), then pairs, runs, calls, each newest
  first, the closed ones folded. It is read again when the DM's links, the roster's
  sides or subagents, or a waiting card change, and in between `withLinks` brings
  rows up to what the links say (a thread that closed reads closed at once, one the
  list has not heard of is a row from its link: `rowOfLink`).
- **Links, not markers.** `Transcript` draws one `link` row for a work
  thread, a pair and a call (`LinkRow`, from `linkRow` in `links.ts`: a state
  dot, the title, what it is doing or what came of it, and no kind word, which
  stays where the person goes for detail: the opened thread's header and the
  Threads list; `linkLine`, kind and all, is its accessible name) with an Open
  that opens the thread in the conversation's place; the
  `side`, `subagent` and `call` cases draw nothing, since a `threads2` socket is
  sent a link even for one written long ago. A run's link (a subagent, which
  the window calls a helper, or a command a harness left running) has no row
  (George, 2026-11-12, task-448): `toBlocks` folds it into the steps of the
  turn open on the tape when it was written, where it was written, so it is
  part of that turn's path (`pathGroups`: helpers one after another are one
  `helpers` entry, "Started 4 helpers", each command a `command` entry, and
  a completed tool step said in the `subagent` or `command` group is dropped
  when the turn has a helper's or a command's entry to stand for it), and the
  path, a page of the conversation's menu, opens it from there in the
  conversation's place while the path stays in the menu. One written while the DM had no turn
  open, by a work thread's turn, stays a line of its own that nothing draws,
  reached from the Threads list. A failed one marks the line under the
  reply (`failedRuns`). A search hit on a run's link, like one on a step or
  an outcome, lands on its turn's line under the reply. The tape and the
  wire are unchanged: the phone still reads each link. A `peer` marker and a delivery still
  open the pair they name, in the conversation's place. The menu key's count
  is the Threads list's Live group, read from the same `thread.list` rows and
  roster by the same `listItems` rule (`menu.ts` `menuThreads`,
  `threadRows.ts`), and the menu's tree is what is going now (a pair, a
  conversation two teammates had before the inbox, is never live); its All
  threads row opens the list as a page of the menu. The band's side-thread chips and the rail's nested subagent rows
  are gone (desk-threads mockup, 2026-11-12): an idle work thread is reached
  from its link row or the list. That
  last is `thread.open` with no text: the thread opens untitled and idle, and
  the first line said in it names it. There is no `/side` command.
- **Not done.** `search.thread` hits are chapters and messages with no thread in
  them, so there is nothing to open: search stays on the tape. `park` is a verb the
  window does not offer (a thread parks itself, and saying something unparks it).
  (The inspector's Threads list of pairs was removed with the inbox, task-456:
  old pairs are in the pane's Threads list.)
  `xthread:` and `exchange-paused:` are still markers, as phase 8 left them.

**Review fixes** (after the phase 9 review). Computer calls: a call queued for
the lease is turned away if its thread was revoked while it waited, a release
waits for the call in flight, and the lease is held by an agent (`Holder::new`)
rather than by its thread's key, so a replaced DM agent cannot release its
replacement's hold (`computer/gate.rs`, `docs/security.md`). A companion's
`thread.list` leaves out calls as well as pairs (`phone_may_read`; pairs
are listed since 0.49). A work
thread's delivery is stamped read when its turn begins (`LiveSide::begin`), so
one saved and never admitted is handed over again after a restart, and a
colleague's result carries its request through `Line::from` and is checked
against stop and revocation as the DM's is, instead of being consumed on enqueue.
A restart settles the sender's copy of a handoff link with the target's, and
`withLinks` leaves a row alone when the list has heard of the thread since the
link. The search index carries `PRAGMA user_version` and is rebuilt once when it
is older (it backfills thread lines). The window refuses a core that cannot read the
`client.hello` or does not list `threads2` (`Connection` is `outdated`, and the
conversation's name pill says "Needs a newer Hotline"); a hello that failed for any other reason,
such as a remote desk out of reach, is a connection that did not come up and is
dialled again. The mobile review finding
is another change's.

Notes for phase 10:

- The phone's sheet can take the same shape as the window's `ThreadView`: one
  `{threadId}` subscription, `thread.list` rows grouped by kind, and
  `powersOf`'s table (speak and close only in a work thread).
- The per-kind markers, deltas and commands can leave the wire once no build
  that needs them is in use; the window no longer sends or reads any of them
  except `peers.list` and `peers.mark_read`.

**Thread awareness: the index** (epic-28 phase 4,
[thread-awareness.md](design/thread-awareness.md) §1). Each turn of the main
conversation, a work thread or a call opens with the teammate's thread index,
built from `ThreadStore::list` and the tape's chapters by `Room::thread_index`
(`session/index.rs`) and carrying the asides the turn hears; a job's firing and
a run are told their parent thread's line and the asides about them. The
shape, the cap and the "unchanged" line are in
[sessions.md](sessions.md#the-thread-index).

Where this differs from the design above:

- **Open idle work threads are active.** The design's sections are working,
  waiting on the person, ended; a live work thread or call with no turn running
  is neither ended nor older, so it is listed under Active as `open`.
- **"Today" is the last 24 hours**, for threads and chapters alike.
- **A teammate's own work threads are told as its own**, in the second person
  ("you did … for Quill"), with what the work was and what came of it, not
  as a kind, key, title and last line: a teammate listed its own handed-over
  work like a colleague's and said it had not read it.
- **The main conversation is listed only when it is working or has a card
  up**, since it never ends and every turn knows it is there; a job and a run
  are always told its line, as their parent.
- **A key is a `read_thread` key** (`side:<id>`, `run:<id>`); a chapter has none
  and is found by `search_thread`. A work thread the teammate handed a colleague
  is listed for the sender too, as "handed to Quill: …".
- **No unchanged line for a job or a run.** They keep no hash: a job's agent is
  let go between firings, and a run has one turn.

**Thread awareness: the window** (epic-28 phase 6, decisions 2 and 5). An
aside is a quiet line, never a bubble (`AsideLine`): in the recipient's main
conversation, where the window draws it from `aside.list` at its time, the
`(·)` mark, "from Goldie · work thread · 9:41 PM" in the instrument face and
the words, opening the thread it came from (a result's nudge, `result:<request>`,
is not drawn where the delivery it wakes the teammate for is, since that
delivery says the result already; the Threads list still lists it); on the thread that left it, "to
Quill · nudge · …", and for the person's Loop in… "Quill was looped in". Each
aside is also a note row in the pane's Threads list (`ThreadList`,
`threadList.ts`, epic-38): ✎, its words, "from" who and which thread, "to
you" for a `person` aside, and its time, opening the thread it came from,
whose own row counts the notes it left. The teammate's menu has Notes between
Threads and Remove, with how many the person has not seen (`asidesNew`); it
opens the list on its Notes chip. The list shown with notes in it marks them
seen (`aside.seen`); what was unread when it opened reads so until it closes. A work thread's header has Loop in…
(`LoopIn`: the colleagues on this desk, "Idle · a nudge wakes it" or "Working
· a thread answers", which sends `thread.loop_in`), and End thread where
Archive was; the looped-in colleague's one answer is drawn whole under its
face. How the core does both is in
[sessions.md](sessions.md#asides).

Where this differs from the design above:

- **The desk's notes are rows of the Threads list**, not a page of their own
  (epic-38): its search covers their words with the threads'.
- **The menu counts what is new to the person**, not what the teammate has not
  heard: showing the notes clears it, as the phone frame's "3 new" reads.
- **A looped-in colleague answers as a question.** Its one answer is an ask
  from the thread's teammate that the person's act grants, answered where the
  colleague's memory is (its main conversation when idle, a work thread of its
  own while busy) and delivered into the thread; it is not a turn of the
  colleague's run in the thread itself. So a busy colleague answers at once,
  not "next turn", and its words reach the thread's teammate as "Quill answered
  the message you sent them".

**Thread awareness: across a link** (epic-28 phase 8,
[thread-awareness.md](design/thread-awareness.md) §3, #203 group H). A
`ThreadId` may carry a `desk`, naming a thread on a linked desk by that desk's
kind and key, written `deskId/side:<id>`; only that desk resolves it. Asides
cross a link as their own delivery under the receiving desk's grant, a
handed-over thread's notes reach a sender on another desk the same way, its
question back reaches that sender with no card while the handoff stands, and
the person's Stop or End thread of a linked colleague's handoff crosses as
theirs. An inbox item may carry files, copied into the recipient's received
folder under `<sender>/`; nothing of the inbox crosses a link, files
included. How
the core does it is in [sessions.md](sessions.md#asides) and
[Files between teammates](sessions.md#files-between-teammates); the frames
are in [wire.md](wire.md#linked-desks).

Where this differs from the design above:

- **Turn reports are asides.** #203 sent a delegator every turn of a work
  thread on another desk as a report; here they are the notes a local opener
  is left, sent its desk and kept there, each resolved in that desk's own
  record and honoured only for a handoff it sent.
- **A desk says what it takes in its roster.** The link has no hello of its
  own, so the roster that opens every channel carries `features`; a desk that
  names no `asides` is sent none, and keeps every message and answer.
- **An aside across a link never raises a card.** It lands only under a grant
  that already stands there, the person's Always for that sender in force
  where the receiver stands, so a linked desk cannot fill the person's view with cards by leaving
  asides; the sender is told to message first, which asks.
- **A linked thread is learned, not listed.** A teammate names a thread on
  another desk as an aside from it said it, or by the handoff id it was given;
  the thread index lists only this desk's threads.
- **Files across a link are capped at 512 KB together**, not the 25 MB a
  file on one desk may come to, because they cross in the one frame of what
  carries them and a link's frame is 1 MiB.

**The agent inbox** (task-455, from 0.50,
[agent-inbox.md](design/agent-inbox.md)). One way to reach a teammate
replaces the ask, the handoff and a colleague's aside built above: `send`
puts an item in the colleague's inbox, the colleague's turns open with its
titles, and `read_inbox` and `update_inbox` read and sort it. Work is taken
into a work thread by the receiver's own sort, never the sender's send, and
answers and results come back as items in the sender's inbox. So, of what is
above: no question is answered in a main conversation or a thread of its
own, no thread continues by name, a handed-over thread leaves its opener no
notes (the item's receipts say where it stands), Loop in… is an item, and
nothing of it crosses a link: `send` refuses a linked teammate and a linked
desk's messages and asides are refused at the door. (Amended 2026-12-11,
task-609: since 0.51 `send` does reach a linked teammate, files included,
with answers and results coming back as items, an item held while that desk
is asleep, and the person there asked once before it is let in;
[agent-inbox.md § Across a link](design/agent-inbox.md#across-a-link-051).
A request or an aside a linked desk sends is still refused at the door.)

## Today

## Today

The map this design replaces, as of `qa/sides-voice` (main, plus side
threads, resumable side threads, and the call voice with memory), updated for
the phases built so far.

| Concern | DM | Side | Pair | Call | Run |
| --- | --- | --- | --- | --- | --- |
| Stream | `Tape` | `Side` | `Pair(key)` + sidecar + `exchange_pair` on Room | `Call`; desk calls on a `voice-dispatcher` tape | `Run` |
| Write helper | `write_value` | `Threads::write` | `Threads::write` (`write_thread`) | `Threads::write` (desk calls: `voice_record`) | `Threads::write` |
| Agent builder | `Room::thread_agent` (from `start_now`) | `Room::thread_agent` (from `bring_up`) | none: the recipient's DM or work thread answers | dispatcher front | `Room::thread_agent` (from `run_to_end`) |
| Turn loop | `Room::run_queue` (`Session`) | `Room::run_queue` (`LiveSide`) | the answering thread's | voice `run` | `Threads::turn` |
| Resume | persona checkpoints | marker `sessionId` | nothing to resume | none: each front starts from the DM's recent lines (`front_prompt`) | none |
| Idle | `Room::sweep` (chapters) | `Room::sweep` (3 h) | nothing to park | `Room::sweep` (10 min) | `Room::sweep` (none) |
| Restart | `Room::settle` | `Room::settle` | `Room::settle` + `reconcile_exchanges`, `recover_exchanges` | `Room::settle` (closed) | `Room::settle` |
| Marker | — | link | `xthread:`, `exchange-paused:` | link (`call`); `voice:` id for desk calls | link |
| Cards answered by | `thread.answer` (`session.answer_permission`) | `thread.answer` (`side.answer_permission`) | none raised | never | nobody (expired) |
| Push / waiting | yes | yes | yes | fallback push | no |
| Search | indexed | indexed | indexed | indexed | indexed |
| Desktop hook | `useTape` | `useSide` | `useThread` | `voice/call.ts` | `useRun` |
| Phone hook | team state | `use-side` (unreleased) | `use-peer-thread` | `voice/call.ts` | `use-run` |

## Open questions

- **Groups.** Should a thread allow more than two personas, for example a
  team-wide thread? The model allows it, but no policy uses it yet.
- **Calls about a side thread.** Should a call be able to bind to a side
  thread rather than the DM? It falls out of `parent` for free once calls are
  threads.
- **Record consolidation.** Should the thread records move into one
  `threads.jsonl` index once every kind reads through `ThreadStore`? That
  decision belongs after phase 7.
