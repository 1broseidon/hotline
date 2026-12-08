# ADR 0008: One agent thread layer; modalities attach to it, and the chat is the log of truth

- Status: Accepted by George, 2026-10-19 (task-215). Slices 1 to 4 are
  built (task-216, task-217, task-219, task-218), §7's jobs on their own
  threads (task-220), and §0's clone model for subagents and jobs
  (task-221); slices 5 and 6 (task-223, task-225) attach Legacy voice and live-front work to the shared call-thread occupant.
- Date: 2026-10-19
- Amended on `proto/agent-inbox` (task-455): `message_teammate` and a
  colleague's `aside` are replaced by the inbox
  ([agent-inbox.md](../design/agent-inbox.md)); the lead's desk-call front
  uses `send` for named work.
- Amended 2026-12-07 (epic-53, slice A): a live call is a layer on the
  teammate's main conversation; work asked on a live call goes to the main
  conversation, and the clone on the call's thread is retired for live
  calls; slice B adds the front's tools, helpers that report home and one
  result path. See [Amended 2026-12-07](#amended-2026-12-07-a-live-call-is-a-layer-on-the-main-conversation).
- Builds on: [ADR 0001](0001-threads-are-a-primitive.md), whose runtime
  this finishes for pairs and calls
- Amends: [ADR 0005](0005-front-is-a-full-agent.md)
  (the live voice stays a full agent for conversation and lookups, but real
  work goes to a clone of the teammate on its own model and harness, on the
  call's thread, never into the DM); supersedes the "Quiet" rule in sessions.md that only
  a Hotline Agent quiet run may escalate, and §7 the quiet run itself (now
  [Jobs](../sessions.md#jobs))
- Design: [threads.md](../threads.md), [sessions.md](../sessions.md),
  [voice-calls.md](../voice-calls.md), [security.md](../security.md)
- Tracking: epic-20; it bears on epic-19 (task-213, task-214) and epic-17

## Context

George, 2026-10-19 (epic-20): an agent is a thread. A text DM, a side
thread, a subagent, a scheduled or quiet run, a pair thread and a voice call
are each the same agent thread with a different modality attached, and
there should be one agent thread layer they attach to rather than a path
per feature. Voice is a modality, not a separate agent: on a call the
teammate itself is the full agent, with its tools, with speech in and
speech out. Any thread on any driver can reach the main chat through one
escalation primitive, today's `tell_person` adopted and renamed if a better
name fits. The person always falls back to the chat, and the system is
built that way: on a call, a doc, a link, a file or a summary is sent to
the chat, not read out.

ADR 0001 made the thread the primitive and phases 1 to 9 of
[threads.md](../threads.md) put the DM, work threads and runs on one write
path, one builder and one loop. Three things it left are what this ADR is
about: the pair and the call still have paths of their own, the call's agent
is a second agent (the voice front) rather than the teammate, and a thread
other than a quiet run has no door to the chat.

Line citations are to `release/0.41.0` at `419bdac5`, before task-212 moves
the voice engines.

## Today

### The kinds, and the path each takes

| | DM | Work (side) thread | Subagent run | Scheduled run | Pair thread | Voice call |
|---|---|---|---|---|---|---|
| Identity | `ThreadId::dm`, the `Tape` | `ThreadId::side`, `sides/<id>.jsonl` | `ThreadId::run`, `runs/<id>.jsonl` | none: a turn of the DM, its user line stamped `scheduled` (`session/prompt.rs:777-791`) | `ThreadId::pair`, `threads/<key>.jsonl` | `ThreadId::call`, `calls/<id>.jsonl`; a desk call is on the `voice-dispatcher` tape, no thread |
| Built by | `Room::thread_agent` from `start_now` (`session/start.rs:78`) | `Room::thread_agent` from `bring_up`/`launch` (`session/sides.rs:650`, `:727`) | `Room::thread_agent` from `run_to_end` (`session/runner.rs:389`) | the DM's session | `peer_session` (`session/peers/sessions.rs:308`), its own builder | nothing: the call has no agent (`Tools::None`, `thread/policy.rs:216-224`); a realtime front is opened by `run_front` (`voice/duplex.rs:323`) |
| Driven by | `Room::run_queue` with `Session` (`session/turns.rs:285`, `session/dm.rs`) | `Room::run_queue` with `LiveSide` | one `Threads::turn` (`session/turns.rs:181`) | the DM's queue | `runner::drive` (`session/runner.rs:91`) | the front's socket; heavy work relayed into the DM by `hand_off` (`voice/turn.rs:379`) |
| Whose agent | the teammate's main session, resumed from its checkpoint | a fresh agent of the teammate, seeded with the DM's tail, resumed by its binding | a fresh worker with no conversation | the teammate's main session | a fresh session of the target, checkpoint stripped | a realtime model speaking as the teammate, with the teammate's desk-side reads (`voice/front_tools.rs`) |
| Lease | `Same` | `Independent` epoch | `Scoped` child, revoked when the run settles | the DM's | caller's `scoped()` plus the target's | the teammate's current lease, checked per tool (`Room::front_reach`, `session/start.rs:50`) |
| Drivers | both | both | Hotline Agent only (`session/runner.rs:398-400`); an ACP harness's own subagents are mirrored as runs | both | both | the front is the provider's; work goes to whichever driver the DM runs |
| How its words reach the person | the chat | its own thread, opened from a link on the DM | a report to the teammate's turn as a job result; the person can open the transcript | loud: the chat; quiet: demoted to thinking by kind (`session/quiet.rs:55`, `session/prompt.rs:767`) | a delivery to the asker's DM or work thread; the person reads along | spoken; the call thread keeps it; the DM gets a summary at hang-up and every 5 minutes, and `post_to_chat` (`Room::call_posted`, `session.rs:1015`) |
| May wake the person | a reply pushes (`send_glance`, `session.rs:973`) | cards push; replies do not | never (`Answer::Nobody`) | loud: as the DM; quiet: only by escalating | cards push | the person is on the call; cards are signalled to it |
| Escalation | — | none | none, by design | quiet runs on Hotline Agent only | none | `post_to_chat`, the front's tool |

### Escalation, exactly

- **The trait.** `Escalate::escalate(&self, text)` (`driver.rs:205-214`),
  armed per turn by `Driver::escalate_next` (`driver.rs:326-330`). The
  default is a no-op; only Hotline Agent implements it (`driver/rig.rs:414`),
  so an ACP teammate's quiet run cannot escalate.
- **Who.** `Session::begin` arms a fresh `Escalation` only for a turn whose
  `scheduled.quiet` is true, and clears it on every other prompted turn
  (`session/dm.rs:125-145`). Work threads, pairs, runs and fronts never arm
  it. `tell_person` is not on the MCP server (`mcp/server.rs:84-104`); it is
  a Rig tool added for the one prompt (`driver/rig/tool_output.rs:17-63`,
  `driver/rig.rs:614-617`).
- **How often.** Once per run: a second call is refused
  (`session/escalation.rs:36-47`).
- **What it does.** Nothing is posted by the call. When the quiet turn ends,
  `Room::escalate` (`session/dm.rs:426-454`) writes the note as a `user`
  line stamped with the job (not quiet), and queues at the front a turn that
  tells the teammate "Tell them now, in your own words"
  (`session/escalation.rs:52-57`). The teammate's loud reply is what the
  person sees.
- **How it notifies.** As any reply: the rail's unread, the desktop toast
  (`ui/src/notify.ts`), and a push (`send_glance`), held while the person is
  at the desk. The trait's doc comment says the room posts the text itself,
  which is no longer what it does.
- **Tests.** Unit tests only, in `session/tests/scheduled.rs`; no headless
  harness covers it.

The other doors into the DM are each their own: `call_posted` writes an
agent message directly, with a `call:<id>:` id and a "From the call: " text
prefix, pushes nothing, and queues the text for the session's next turn
(`pending_calls`, `session/prompt.rs:313`); a pair's result and a handoff's
are deliveries (`deliver_identified`, `session/prompt.rs:183`); a work
thread's end rewrites its link on the DM. A file sent from a work thread
lands in that thread, not the chat (`session/files.rs`), and a file sent from
a quiet run is refused (`session/files.rs:35`, `:76-78`).

## Decision

### 0. Names (George, 2026-10-19)

A teammate is one agent with many arms. Everything it does, wherever it does
it, funnels back to the person; that is what makes it an agent rather than a
set of features. The names below are the ones code, docs and the window use,
and every future feature is placed among them.

| Term | What it is |
|---|---|
| **Teammate** | The whole agent: its home agent, its arms and its abilities. |
| **Home agent**, **home thread** | The teammate's main session, and its conversation with the person (today's DM). "Core" is not used: it collides with `hotline-core` and the core cycle. |
| **Arm** | The teammate working outside the home thread: a work thread (today's side thread), a subagent, a job, a call, a pair (with another teammate). An arm runs on the home agent's model and workspace, with a lease derived from the home thread's and never wider. |
| **Ability** | What any arm may use: tools, the computer, skills, MCP servers, as its lease allows. |

**A subagent is a clone with a focus** (George, 2026-10-19). The picture is
the home agent saying "I need to be in three places at once" and spawning
clones of itself, each with one focus. A clone is the same teammate, not a
lesser one: the home agent's model, workspace and abilities, under the same
permission set (its lease is the home thread's, narrowed only if the home
agent narrows it for the task). It does not start with the home thread
poured in, for context and above all for focus: it starts from its brief,
and reaches back on demand, as the home agent would, into the home thread's
history, chapters and other threads with the same tools (`search_thread`,
`list_chapters`, the thread readers), within the same lease. What it learns
along the way is its own context, kept on its thread.

### 1. The agent thread

An **agent thread** is a thread (ADR 0001) with an agent bound to it. It is
four things, each already a policy row in `thread/policy.rs`:

- **its agent**: the teammate's, on the teammate's driver, built by
  `Room::thread_agent`, resumed by the thread's binding or seeded from its
  own stream;
- **its lease**: derived from its parent by `lease_of`, never wider;
- **its stream**: `ThreadId::stream()`, written only through
  `Threads::write`;
- **its context**: the kind's `Seed` (the parent's tail, its own history,
  the DM's chapters).

What every modality shares is the path: one builder (`Room::thread_agent`),
one turn (`Threads::drive`, under `Room::run_queue` for any thread with a
queue), one write door (`Threads::write`), one lifecycle (`Room::sweep`,
`Room::settle`, the closing note, the link), and one door to the chat
(below). The **kind** stays what it is today: which stream, which parent,
whose agent and which lease. Nothing is renamed and no file moves.

Two kinds are off this path today and come onto it: the pair (built by
`peer_session`, driven by `runner::drive`) and the call (no agent). After
that, any thread with an agent is built and driven the same way, and a
seventh kind would be a policy row and a modality, not a subsystem.

### 2. A modality

A **modality** is what is attached to a thread's turns: where the line
comes from, where the agent's words go, whether the person sees them as
they are said, and whether they may wake the person. It is not a kind: a
quiet run is a modality on the DM's turns, and a call is a thread whose
turns carry the voice modality while the call is up. In code it is what
the turn's line and witness already carry (`Wired.scheduled`, `Wired.voice`,
`Wired.spoken`, the quiet window, `Heard` and `Told`); this ADR adds one
output, *spoken*, to a thread other than the DM, and no new type.

| Modality | Thread it attaches to | Input | Output | Words visible | May wake | What stays its own |
|---|---|---|---|---|---|---|
| Text DM | the DM | the person's typed line; deliveries | the chat | yes | a reply pushes | chapters, checkpoint, running processes |
| Work (side) thread | a work thread | the person's line, or a colleague's handoff | the thread | yes, in the thread | cards; posts to the chat | the cap of three, the computer lease, archive, the handoff's result |
| Subagent | a run | the parent's task | a report to the parent's turn | read-only transcript | never | job control (`inspect_job`, `wait_jobs`), no conversation |
| Scheduled run, loud | the DM | the job's prompt | the chat | yes | as a reply | the job stamp, Background work |
| Scheduled run, quiet | the DM | the job's prompt | thinking, by kind | no | only by posting | the quiet window and its 30-minute cap |
| Pair thread | a pair | a colleague's ask | a delivery to the asker | read along | cards; posts to the target's chat | first contact, the exchange cap of 12 |
| Voice call | a call thread | speech, transcribed | speech, and the call thread | the call card and its thread; the chat by summary and posts | no: the person is on the call; cards are said on it | the speech engines, barge-in, the Voice budget, the spoken contract |

The rule a modality cannot break: it narrows, never widens. It picks what
the person sees and hears, never what the agent can reach; reach is the
lease's.

### 3. Escalation: one door to the chat, `post_to_chat`

**The name.** `post_to_chat`. It names where the words go, which is the
point of the design: the chat is the log of truth, and posting to it is not
always an alarm (a call's summary wakes nobody). `tell_person` names an
intent that only fits a quiet run, and `post_to_chat` is already the name
the voice front's model knows. One tool, one name.

**The primitive.** In the core, `Room::post(teammate, from: ThreadId, post)`
writes one agent message to the teammate's DM. It is the only way anything
not said in the DM itself reaches it: the tool, a file or image sent from
any thread, a call's summary. It:

- writes an `agent` event, as the teammate, stamped with where it came
  from: an optional `from` (`DeliveryFrom`: the thread and its kind) and,
  for a scheduled turn, the job's `scheduled` stamp. Both are additive
  optional fields on `TranscriptEvent::Agent`; the reference tree's
  importer must read an agent event that carries them, and design.md says
  so when slice 1 lands (AGENTS.md, rule 4). They replace the `call:<id>:`
  id and the "From the call: " text prefix; a client draws "From the call",
  "From a scheduled job", "From *thread title*" from `from`;
- lights the rail, raises the desktop toast and pushes as a reply does,
  except when `from` is a call that is live, since the person is on it;
- reaches the home agent by who asked for the work (George, 2026-10-19):
  - **the person asked** (they scheduled the job, placed the call, opened
    the work thread): the post is for the person. The home agent is not
    woken; the post is handed to its live session ahead of its next line
    (`pending_calls` generalised), so it knows what its arms said and a
    typed follow-up does not start cold; a session that starts later reads
    it from the tape;
  - **the home agent asked** (a subagent it launched, a check it scheduled
    for its own work): the result wakes the home agent once, as a subagent's
    report does today, and the home agent decides what the person hears;
  - **an arm needs the home agent to act**, not only the person to know
    (the build broke under a refactor the home agent is in the middle of):
    `post_to_chat(text, wake: true)` posts and wakes it once. The handler
    allows one wake per turn, as one post per turn;
- never opens or obeys a quiet window: it is the one door out of one.

**The tool.** `post_to_chat(text)` is one of Hotline's own tools on the
desk's MCP server (`mcp/server.rs`), so an ACP child reaches it over the
server it already has, and Hotline Agent through the same handler in-process
(`as_dynamic`). It is listed for every session, because an ACP child's tool
list is fixed when its session starts; whether a call may post is decided by
the handler, outside the model:

| Safeguard | Today (`tell_person`) | `post_to_chat` |
|---|---|---|
| Who may | a quiet scheduled turn on Hotline Agent | any agent thread of the teammate, on either driver: a quiet turn, a work thread, a pair (to the target's own chat), a call. Refused on a loud DM turn ("your reply is already the chat") and to a subagent the home agent launched; a job (§7) may post |
| Where | the teammate's DM | the teammate's own DM only; never another teammate's |
| How often | once per run | once per turn of the thread; a second call in the turn is refused in the same sentence as today. A call's summary is the core's, not a turn's, and does not count |
| Authority | the turn it was armed for | the thread's capability lease, checked when the call lands, as `post_to_chat` does now; a revoked lease refuses |
| Stamp | a `user` line stamped with the job, then the teammate's reply | one `agent` message, `from` the thread, plus the job's stamp on a scheduled turn |
| Notify | as the follow-up reply | as a reply, except to the person on a live call |
| Size | free | clipped at 2,000 characters, as the front's is now |

What changes for a quiet run: the note is posted as the teammate wrote it,
rather than re-said by a second turn. The quiet turn's agent is the
teammate's own session, so the words were already its own, and the second
turn cost a model call and could wait behind the person's queued lines. The
tool's description says to write it as the message to the person.

A subagent the home agent launched is the one arm that may not post. It
reports to the home agent, which asked for it, and the home agent decides
what the person hears, as sessions.md has it now. A job (§7) is a subagent
the person asked for, and posts like any other arm. An ACP harness's own subagents may share the parent
session's MCP server; the handler cannot tell them from the parent, so a
post from one is the parent thread's and counts as its one.

This is a capability change and follows [security.md](../security.md):
default on for every agent thread but a run; the grant source is the
thread's kind and the turn's modality, read by the handler; enforcement in
the handler and `Room::post`; proved allowed and refused (loud DM turn, a
run, a second post, a revoked lease, another teammate's chat) through the
real handler on both drivers; residual risk, a teammate on a long work
thread posting once a turn.

### 4. The chat as log of truth

**Always reaches the chat**, through `Room::post`:

- an escalation, from any thread on any driver;
- a file, image or document an agent sends, from any thread: `send_file`
  and `generate_image` post to the DM, stamped `from` the thread, and the
  thread keeps a line naming it. In a quiet run a file is a post and counts
  as the run's one, which removes today's refusal and its cleanup;
- on a call, any reply whose written version carries what speech cannot (a
  link, a code block, a table, an attachment): the core posts that written
  version, decided by what the text contains, not by asking the model to
  remember. The spoken contract already asks for both versions;
- a call's summary at hang-up (section 5);
- a work thread's result and a pair's answer, as today: a link and a
  delivery.

**Never reaches the chat as a message:**

- a quiet run's words: they stay thinking on the DM's tape, as now, and are
  never a preview, an unread or a push;
- a call's small talk: it is on the call's own thread, which the call card
  and the thread view show;
- a subagent's working: its transcript is its run's; its report is the
  teammate's to pass on.

A link said in a visible work thread stays in the thread: the person read it
there, and the thread is linked from the chat. An agent that means the
person to keep it posts it.

### 5. Voice under this design

**2026-10-20 decisions, implemented by the voice slices.** Live means live:
no silent Legacy fallback. Recovery preserves context; if it fails, say why
and offer an explicit Legacy call. Legacy remains a selected mode. A transport
drop holds the same call and thread for 20 seconds for the same authenticated
device, then follows hang-up, including finishing accepted work.

`work_on_it(words, action)` admits or steers one call-thread occupant;
`action: "stop"` drops its work. The whole call is its brief. The live model
keeps conversation and lookups, uses first-person acknowledgements, waits
through incomplete dictation, and reads a draft back as a summary unless the
person requests the full text. Nothing is sent without the person's instruction.

Conversation is recorded as spoken. Concrete written results may warrant a
chat pointer, at most once in three caller turns. Hang-up posts only the turn
then in flight automatically, unless the call already delivered a result or
file to chat. One closing note follows after two quiet minutes and idle queues;
a new call to the same teammate cancels the timer and joins that note. The note
links every source thread. Replies to posts return to their source thread;
the home agent receives posts and the note and can read the full call for
missing detail.

Cards are spoken once at a break. Voice answers core-owned session
collaboration approvals and yes/no questions, including a teammate asking
approval of its own plan (amended 2026-10-21 to match the scenario deck);
opaque driver approvals, credentials, 2FA, payments, deletions and screen
actions wait for the desk. A cut
notice records generated text and playback evidence, not an invented last
heard word. The desk lead answers roster lookups and routes named work directly;
its implicit local routing grant lasts only for that live desk call.

These decisions amend ADR 0005. The [deck](../design/voice-scenarios.html)
remains the acceptance set; its [pass record](../design/voice-scenario-pass.md)
distinguishes automated evidence from physical checks still owed. A file written
but not sent is not automatically attached; task-253 tracks that observed gap.

**A call is a thread whose agent is the teammate.** The `Call` policy row
becomes a work thread's in what it reaches (the teammate's tools, plus
`post_to_chat`, less the chapter moves; `Lease::Independent`; the computer
through the lease; seeded with the DM's tail; resumed by its binding) and
keeps its own lifecycle (parked two minutes after hang-up once no turn is in flight, one per teammate).
It is built by `Room::thread_agent` and driven by `Room::run_queue`, as a
work thread is. On a harness teammate it is an ACP session of the harness's
own, so Claude Code's edits and Codex's shell do the call's work; ADR 0005's
open question about lending a harness's tools to a call goes away. On a live
voice the live model is the call's voice and the thread's agent is the clone
that does its work (below); on Legacy voice the thread's agent is spoken to
directly.

**Speech in, speech out (Legacy voice).** The call's ear transcribes (the `Speech`
engines, or the device's own text, `voice.text`) and each utterance is a
line on the call thread's queue; a second utterance steers a turn in
flight, as it does on the DM. The call's mouth says the reply's spoken
version as it streams, cleaned for speech (`spoken::CONTRACT`,
`speech_text`), and the turn writes both versions to the call's thread. The
first thing said is the agent's own first sentence, before its tools, which
is where epic-17's acknowledgements ("Let me look at the voice code") come
from; a soft sound covers a turn that says nothing first.

**Hanging up detaches the modality; it does not end the turn.** A turn in
flight at hang-up finishes, and its reply is posted to the chat instead of
said unless a result or file from the call is already there, which replaces today's follow-up of an unanswered question
(`duplex.rs:292`, `spoken::ENDED_NOTE`). When the call is over, two minutes after hang-up once
no turn is in flight (a turn still running at hang-up finishes first), its
closing note, the same summariser a work thread's close uses, is posted to
the chat as the call's summary, and the thread parks (George, 2026-10-19: ten
minutes was too long). Parking closes nothing: the thread can still be
continued by text or picked up by a new call, and if it is, the next hang-up
posts a note covering what is new since the last one. The five-minute
summaries and the front's mechanical `Digest` (`voice/record.rs:116-207`)
go: on a long call the person sees the transcript on the call card, and what
matters is posted as it happens.

**Two ways to talk, one rule: voice changes how you talk to the
teammate, never who does the work (George, 2026-10-19).** The work a call
asks for is done by the teammate's own model and harness, exactly as if the
person had typed it. Voice never quietly swaps in another model or another
set of tools because the person is on a call.

- **Live voice (Grok Voice, GPT Realtime, GPT-Live).** The live model is
  the call's voice: it talks, keeps the conversation, and does lookups
  itself with the teammate's desk-side tools (its history, chapters,
  schedules, web search) at the speed of its own thinking, under the call
  thread's lease. Anything that writes or changes something (a doc, code, a
  command, a file, a decision) it sends to one tool that runs a clone of the
  teammate (§0) on the teammate's own model and harness, focused on that
  task, on the call's thread. The tool returns at once; the clone works in
  the background, the call goes on, and its result comes back into the call
  to be said, while anything it produced is posted to the chat. The home
  agent is never interrupted. This is the same front for every teammate,
  Hotline Agent and ACP alike: a Hotline Agent teammate on Grok 4.7 does its
  real work on Grok 4.7, not on the voice model. It keeps ADR 0005's front
  and replaces where its work goes: today's `send_to_teammate` into the DM,
  the relay (`hand_off`, `CALL_ORIGIN`) and the call assistant's delegation
  loop (`dispatcher::answer_delegation`) go; GPT-Live's delegation is
  answered by the same tool.
- **Legacy voice.** Speech in and out around the teammate itself: the call's
  ear transcribes, each utterance is a line on the call thread, and the
  teammate's own model answers, its reply said as it streams. This is the
  only path where small talk is answered at the agent's speed; the agent's
  own first sentence, a soft sound, streamed speech and interrupting at any
  time soften it, and a teammate that should be quick on calls runs on a
  fast model.

**The work tool never sounds like a hand-off (George, 2026-10-19).** A
front given a delegation tool narrates it ("handing that off", "passing that
on"), which is what the desk call does today. So:

- the tool is named and described as the teammate's own action, in the
  first person (working on it, writing it up), never as sending, passing,
  relaying or a teammate;
- the front's prompt says it is the teammate, with no one behind it to
  mention; it gives no stock acknowledgements to copy, only what a good one
  is (a few words naming what was asked: "Let me write that up") and what
  never to say ("handing that off", "passing that on", "let me check that
  for you", a repeat);
- the call's last few acknowledgements are fed back to the front as already
  said, so it cannot loop on one;
- the scripted-front tests carry a regression check: over a fixed set of
  requests, no relay phrasing in what the front says, and no acknowledgement
  repeated within a call. A speech-to-speech model speaks audio the desk
  cannot filter first, so the prompt, the tool's framing and the check are
  the enforcement.

**A call goes on as text, and a new call can pick it up (George, 2026-10-19).**
A required feature, not a later UI choice. A call thread keeps its binding
when the person hangs up, so it stays an open thread: back at the desk they
keep talking to the same agent in it by text, with the call's whole context,
and from there they can start another call on that same thread, attaching
the voice modality to it again. Hanging up detaches the voice and closes
nothing. The window and the phone both offer it from the call's thread.

**A call can start on any thread (George, 2026-10-19).** The same feature
in reverse: a call can be placed on a thread already under way, a work
thread or an earlier call, and the voice modality attaches to that thread
and its agent instead of opening a new call thread. Whatever is said lands
in that thread, and posts go to the chat as from any call. A call on a
thread whose agent is mid-turn waits or interrupts as a typed line would.

**Desk calls.** A desk call opens the team lead's call thread. The lead
answers roster questions from `list_teammates`, briefly naming teammates and
current work, and uses `message_teammate` with `handoff` for named work.
No dispatcher runs for that route. Without a lead, the fallback assistant
knows the person's name and roster and uses bounded named tools. Neither
path writes a new `voice-dispatcher` tape or exposes `desk_command`; the
fallback transcript belongs to its call.

**epic-19 and task-213.** The engines' move (task-212) is unaffected: the
`Speech` engines are the modality's ear and mouth. task-213 inventories the
room's side of a call today, and its recommendation should be sized against
this target, where that side is: open and close a call thread, queue a heard
line on it, take the agent's spoken stream back, post to the chat, and be
told of a card. That is a handful of methods, and the reach George's test
counts against (`front_reach`, `start` and `prompt` into the DM,
`call_posted`, `voice_spoken`, and the dispatcher's command table) is what
slices 5 to 7 delete or reshape. George reversed the order on 2026-10-20: task-214 (S0) moves the calls
first, before the voice slices. The runtime now lives in `hotline-voice`;
`hotline-core::voice::room` implements its single `CallRoom` interface and
`voice::connected` reads the vault for the engines. The interface keeps the
operations today's calls still need, explicitly marked S5, S6 or task-203
where those slices remove or reshape them. This move changes ownership,
not call behavior; the later slices still change the call's thread and reach.

### 6. Migration

Each slice lands alone, keeps every test green, and says what it removes.

1. **`Room::post`, one door to the chat.** `call_posted`, the quiet run's
   follow-up and `send_file` from a thread write through it; the agent event
   gains `from` and `scheduled`; a quiet run's note is posted as written.
   *Removes* `Room::escalate`'s follow-up turn, `escalation::follow_up`,
   `pending_calls` as its own field, the `call:<id>:` id and "From the
   call: " prefix. *Proved by* a headless harness: a quiet run that posts,
   one that does not, and a call's post, each read off the wire.
2. **`post_to_chat` on the desk's MCP server, for both drivers.** The
   handler's gate (kind, modality, once a turn, lease). *Removes* the
   `Escalate` trait, `Driver::escalate_next`, the Rig-only `tell_person`
   (`driver/rig/tool_output.rs`) and the per-turn arming in
   `Session::begin`. *Proved by* the security rows above, an ACP quiet run
   that escalates, and the stale "Sixteen tools" and `Escalate` comments
   corrected.
3. **Artifacts land in the chat.** `send_file` and `generate_image` from a
   work thread, a pair or a call post to the DM; a quiet run's file is its
   post. *Removes* the quiet refusal and its kept-copy cleanup in
   `session/files.rs`.
4. **Pairs on the one path.** `peer_session` builds through
   `Room::thread_agent` and drives through `Threads::drive`. *Removes*
   `peer_session`'s own builder and the pair's use of `runner::drive`, and
   the stale comment in `Policy::of`.
5. **A call has an agent.** The `Call` row as above; a `LiveCall` occupant
   on `Room::run_queue`; the pipeline (Legacy voice) feeds the call thread
   instead of the DM; hang-up detaches; the closing note is posted. Fronts
   still run when Settings picks one. *Removes* the pipeline's relay into
   the DM (`hand_off`, a direct call's `CALL_ORIGIN`, `Origin::ended`,
   `ENDED_NOTE`, `voice_spoken` on DM replies) and the call's `Tools::None`.
6. **The front's work goes to a clone**, after the proving call on slice 5.
   The front keeps its voice and lookups; its work tool runs a clone of the
   teammate on the call's thread (see §5), framed in the first person, with
   the relay-phrasing check in its tests. *Removes* `send_to_teammate`, the
   relay into the DM, `answer_delegation`, `Digest`, and `front_reach`'s
   reach into the DM's session. ADR 0005 is marked amended.
7. **Desk calls are the lead's** (epic-17's routing task). *Removes* the
   dispatcher's desk role, the `voice-dispatcher` tape and `desk_command`'s
   reach into the wire's command table.

Slices 1 and 2 stand alone and are what George asked for first; 3 and 4 are
independent of voice; 5 to 7 are the voice path, in order.

### 7. Jobs are subagents on a schedule (George, 2026-10-19)

A background job is the teammate doing a recurring task outside the home
thread and reporting back: status when the person wants it, and anything of
significance. It is not a mode of the home thread. So jobs and subagents are
one thing with one schema and one runtime:

| | Trigger | Report |
|---|---|---|
| Subagent | now | to whoever asked (the home agent, usually) |
| One-off job ("do X at 9") | at a time | to whoever asked (the person, usually) |
| Recurring job ("check every 30 min") | every interval | to whoever asked, when something is worth saying |

- **One schema:** the task, the trigger (`now`, `at`, `every`), the report
  policy (who asked; status on a cadence, or only on significance), and an
  optional end (a goal, a date, a count). The `schedule`/`loop` tools and the
  subagent tool write it; today's quiet flag becomes the report policy.
- **Its own thread.** Each job is an arm with a thread under the home thread,
  listed with the person's threads in a Jobs group with its next run. Each
  firing is a turn on that thread, never the home thread, so the home agent's
  context holds none of it. The person can open the thread and talk to it
  ("skip the next check", "also watch CI").
- **Same agent, a clone with a focus** (§0). It runs on the home agent's
  model and workspace with the home thread's permission set, starts from its
  task and running note rather than the home thread, and reaches into the
  home thread's history, chapters and threads with the same tools when the
  work needs it. A slice of this ADR inventories what today's subagent runs
  are given (their lease is scoped narrower than the home thread's today)
  and brings them to this.
- **Parked between firings**, its agent released and reopened from its
  binding at the next one, as a work thread parks.
- **A running note, not a growing context.** Each firing starts from a short
  state note the job rewrites every time, plus its last few firings, so a
  loop that runs for days stays small.
- **A firing still running when the next is due** is skipped, the skip is
  said on the job's thread, and the job suggests an interval that fits the
  time its work takes, as a teammate would. A job that keeps overrunning
  says so to the person once.
- **Ends** when the person cancels it or the job meets its goal and cancels
  itself, with a final post saying what came of it. Its thread stays
  readable.
- **A plain reminder** ("remind me at 9 to call Sam") does no work: it fires
  as one post to the home thread, with no arm.

Migration: one more slice after posting works everywhere (slice 2): the
schema and runtime shared by subagents and jobs, the job thread and its
note, then today's quiet-run path in the home thread removed.

## Amended 2026-12-07: a live call is a layer on the main conversation

George, 2026-12-07: "All live calls should act like a layer on top of the
main chat", and "collapse work_on_it into delegating to helpers or the tool
for sending to the main thread."

**Why.** Under §5 the work of a live call ran on one clone of the teammate on
the call's own thread. That clone owned what it started, and the closing
note parked its thread about two minutes after the hang-up, which ended the
clone's harness and every helper it still had running. On call:8ae473d9 a
hang-up killed two helpers that way (task-590). The clone also could not see
the chat the person had just been using, so "redo that" on a call missed the
deck the teammate had delivered minutes before.

**Decision.** For every live front (Grok Voice, GPT Realtime, GPT-Live,
Gemini Live, and Hotline Voice's local front):

- The front reads the main conversation live: the current chapter's newest
  20 messages, each teammate turn with the titles of the tools it used, the
  names of files on a message and where a posted line came from, and the
  chapter's handoff note. It is rebuilt whenever the tape changes, so a typed
  line, a reply or a result reaches the front during the call. It answers
  only what is instant itself. (Hotline Voice's local front keeps its fixed,
  cached prompt for now: it takes the work route below, not this context.)
- Work goes to the main conversation (slice A) or, in slice B, to a helper the
  teammate owns that reports to the chat. `tell_teammate {words}` writes the
  person's words as their line in the main conversation, marked as said on
  the call (`voice:<call>:<turn>:agent:<id>`), through the door a typed line
  uses: steered into a running turn or queued behind it. The front is told
  whether it started or the conversation was busy, and with what.
- Slice B (2026-12-07). `work_on_it` is gone, with no alias: no saved session
  holds a call's front, so none can call it. The front's own tools are
  `tell_teammate {words}`, `start_helper {title, words}`, `stop {work: helper
  id | "all" | "main"}` (only on the person's explicit stop) and
  `check_work {}`, beside the read tools, `remain_silent`, `set_person_name`
  and the lead's `send`. A GPT-Live delegation names its tool in a `tool`
  field and takes the same route.
- What a call hands over is a brief: the person's exact words, quoted, then
  the voice's reading of them under a line saying it is not theirs. A reading
  that only repeats the words is the words alone, as a typed line is. The
  reading is the model's text (Shield's slice-2 review, M2): it is scrubbed to
  one line of at most 600 characters inside a `hotline_call_reading` fence it
  cannot close, and the main conversation (`live_work_instruction`) and a
  helper (`HELPER_NOTE`) are told that only the quoted words are the person's,
  that the reading may say what they pointed at but cannot add an action, a
  recipient or a destination, and to ask the person if it does. The whole
  brief stays visible in the chat.
- A stop is the person's (Shield's slice-2 review, M3). On every front, live
  and local, `stop` stops nothing unless the person's fresh words carry a
  stop word (stop, cancel, never mind, drop it, forget it, scrap that); a
  stop that beats the transcript waits for it. It reaches the main
  conversation's turn and the helpers a call started (`LiveSide::from_call`,
  kept after the result posts), never a thread the person opened at the desk
  or one a colleague handed over; an id must be a helper's whole id or an
  unambiguous piece of at least eight characters.
- Work needs fresh speech (Shield's slice-2 review, H1; its follow-up N1 and
  the Gemini review, 2026-12-08). `tell_teammate` and `start_helper`, by a
  tool call or a delegation, are refused in words the voice can say unless
  the person's words are fresh: of their latest turn (a turn with no words, unless a dictation is open, asked
  for nothing), heard at most two minutes ago, and not used up by a card that
  took them as its answer or by a line given to the voice to say (a result, a
  card, a notice, the desk's own lines such as "We're back on the same
  call."). A line given while the reply to those words is under way uses them
  up when that reply ends, and never more than 15 s past the later of the line
  and the words; one given at any other time uses them up at once. The rule is
  written once, in `front.rs` (`Words`), and in full in
  `docs/security.md`.
  There is no brief of the voice's reading alone. A hand-off does not use
  the words up, so one request may start two pieces of work. A refused
  hand-off writes nothing and does not reset the runaway brakes
  (`heard_from_person`). Residual: text a lookup brings back, or a line
  given during the reply to the person's words, still reaches that reply
  with the words fresh, for at most 15 s; the fenced, clipped reading bounds
  what it can add.
- The front's context says what runs for the teammate now, from the room's
  state: the main conversation's turn with what it did last, and each helper
  by id and title. It is refreshed on the same change path as the chat, and
  `check_work` answers the same data fresh, with how long each has run.
- A helper is a work thread of the teammate's, counted against the three
  live threads; a full room is answered in words the voice can say. It
  outlives the hang-up, and nothing parks, sweeps or evicts it, or any work
  thread, while a turn of its agent's own runs. A helper or background command
  its agent left running holds the thread for at most the side idle (three
  hours) past its last turn (Shield's slice-2 review, M4); then it parks as an
  idle thread does, and a notice in the thread names what that ended (for a
  helper a call started, also one quiet line in the main chat), so a
  dev server left up cannot hold one of the three places for good. Its first finished turn posts its written result to the main
  chat once; a helper the person stopped posts nothing.
- One result path: a helper's result posted while the person is on the call
  is said there once, from its spoken version, and the post is quiet (no
  push); after the hang-up it is pushed once and nothing is said. Said or
  pushed, never neither (Shield's slice-2 review, M5): the post is written
  quiet only when a live call would say it (up, not held, its transport and
  voice connected, as for a card), and a result the call takes but does not
  say whole (a hang-up or a hold before its turn, its sentence cut) is made
  loud in the chat and pushed once (`Room::posted_unsaid`). The closing
  note is given such results as already in the chat: only those of helpers
  the calls started in its interval, never another work thread's post
  (Shield's slice-2 review, L6a). It names what still
  runs, from the room as it posts ("Still running: Boat count."). The note
  model is told never to say whether work is pending or running; its words
  are kept as written (Shield's slice-2 review, L6b: a filter that dropped
  any sentence holding "pending" also dropped true ones, "George approved
  the pending invoice."), so with nothing running the desk adds nothing.
- Turn by turn's `call-result:` post and the call-thread `work_result` for a
  front-origin turn stay: both are still reached (a Turn by turn reply that
  carries more than it says, and a line typed into a live call's thread).
- The turn's reply is said on the call once, at the end of the turn or when it
  waits on its helpers, through `Calls::delivery`, and its written result is
  kept whole in the chat. Whatever the main conversation does by itself while
  the call is up (a command coming back) is said on the call too:
  `Calls::on_call` holds from the start of the call.
- Hang-up ends the audio and the front only. The main conversation's turn and
  its helpers run on and report in the chat; the closing note stops nothing.
  The call's thread stays as the transcript of what was said.
- The front's tools, their descriptions, routes and answers are defined once,
  above the `Realtime` trait (`hotline-voice` `front.rs`). An adapter only
  translates the neutral list, calls and results to its wire. A model with no
  tools (GPT-Live) delegates; its adapter reports the delegation's text as
  `RealtimeEvent::Delegated` and the core routes it as the same tool call. The
  adapter contract is written in `realtime.rs` and pinned by one
  table-driven test (`realtime/socket/tests/contract.rs`): each front tool
  call reaches the call as the same tool and arguments, and each command
  (instructions, a line to say, text, a tool result) reaches the wire. A new
  provider is one row.

**What stays.** Turn by turn keeps the clone on the call's thread: there the
clone is the voice. A line typed into a live call's thread still wakes that
thread's agent. §5's spoken/written contract, cards on a call, the closing
note and the call thread as record are unchanged. The "never into the DM" of
the Amends line above no longer holds for live calls.

## Consequences

**Better**

- Every thread on either driver can reach the person, through one tool,
  one door and one set of safeguards; an ACP teammate's quiet run is no
  longer silent by accident.
- The chat holds everything an agent gave the person, stamped with where it
  came from, so searching the chat finds a file made on a call or in a work
  thread.
- The work a call asks for is done by the teammate's own model and harness,
  exactly as typed work would be; voice only changes the talking.
- The pair and the call stop being special at the builder and the loop, and
  the front's reach into the DM goes.

**Costs and risks**

- On Legacy voice, small talk waits for an agent's turn; on a live voice it
  does not. The proving call is where Legacy voice's wait is judged.
- A front given a work tool may narrate it; the tool's first-person framing,
  the prompt and the relay-phrasing check in the tests are what hold it, and
  a speech-to-speech model's audio cannot be filtered before it is heard.
- A teammate on a call and in its DM is two agents of the same teammate at
  once, as a work thread already is; the computer lease serialises them, and
  the posted summary, and the posts handed to the DM's next line, carry
  the call back to it.
- The agent event gains two optional fields, which the reference tree's
  importer must accept.
- Calls written before slice 5 have no binding and cannot be continued;
  they stay readable.

## Open questions

None left open: the last (a quiet job's own thread) is decided in §7.

## Alternatives considered

- **Attach the voice to the DM itself.** One agent, no second context. But
  every utterance and every "mm, yes" becomes a chat line, which is what ADR
  0005 was written to stop, and a call waits behind whatever the DM is
  doing.
- **Give the front the harness's own tools** (Claude Code's `claude mcp
  serve`, say). The live model would then write the code itself, skipping
  the harness's own loop and judgment and the lease checks Hotline enforces
  on an ACP session, a long command would hold the call, and it would work
  for one harness only. The work tool runs the harness itself instead, for
  every ACP agent, which is what Codex's own MCP server does too.
- **Drop the fronts and run every call through the speech pipeline.** The
  first draft of this ADR. Every utterance would wait on the agent, and the
  live models already answer conversation and lookups at their own speed;
  what mattered was only that they never do the teammate's work themselves.
- **Keep `tell_person` and add `post_to_chat` beside it.** Two doors with
  two sets of safeguards, and a model choosing between them.
- **Keep the follow-up turn for every post.** Each post would cost a DM
  turn and wait behind the person's queue; the posting thread's agent is
  already the teammate.
