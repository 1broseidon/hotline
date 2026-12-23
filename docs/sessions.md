# Sessions

A session is one live conversation with one agent, on behalf of one teammate.
Its **driver** is either Hotline Agent in-process on Rig, or an ACP child
process. The session's rules exist once; a driver knows nothing of tapes.

Those rules live in `crates/hotline-core/src/session/`. A driver in
`crates/hotline-core/src/driver/` runs a turn and hands back updates; the room
turns each update into the tape events it is, in the shapes the previous edition
wrote, and offers the line to the search index. What was said is on the tape
**before** the driver sees it, so a turn that fails cannot lose the message
that started it. Hotline Agent's live history keeps the user's line on failure
too, the same as on cancel, so a retry still has the question.

A side thread's or a run's lines do not go to the tape. They go through
`Threads::write` (`session/threads.rs`), the one write path of
[threads.md](threads.md): it appends to the stream, offers what was said to the
search index under the teammate, and routes a permission card by what the kind
decides. A side thread's card is pushed to the phone (naming the thread, so the
answer is `side.answer_permission`), signalled to a live call and counted in the
teammate's roster `waiting`. A run's card has nobody to answer it, so it is
expired at once and the run's agent is told no: with the card's reject option
when it has one, and by stopping the turn when it has not. The DM still writes
through the tape's own door until it is ported.

The wire that starts, prompts and stops a session is [wire.md](wire.md). The
tape those events land on is [log.md](log.md).

## The funnel

Every word a teammate says passes one funnel, in `session/prompt.rs`. A
reply's stamp and an attachment are rules about the room, not about
whichever agent ran the turn.

The user's line is written first. The stamp a prompt left is claimed as that
line is written: `session.prompt`'s `replyTo` is left as a mark and stamped
onto the user line as `replyTo`, if the mark is still younger than fifteen
seconds. A job's firing is not a line of the DM's at all: it is a turn on the
job's own thread ([Jobs](#jobs)).

### One turn loop

The DM and a work thread are taken by one loop, `Room::run_queue`
(`session/turns.rs`), over the one `Turns` queue. The loop is the skeleton:
is the agent still the one that answers, may this line begin a turn, take the
turn, let go of the computer, what the kind does when the turn ends, and when
the queue is empty. A kind says what is its own as an `Occupant`: the DM's is
`Session` (`session/dm.rs`), a work thread's is `LiveSide` (`session/sides.rs`).
The turn is one `Threads::drive`, which reads the driver's updates through
`runner::drive_updates` and tells a `Witness` what each came to. A work
thread's and a run's witness writes through `Threads::write`; the DM's (`Heard`)
writes the tape through the funnel above, marks the person's lines read,
keeps the checkpoint, says a reply to a call and to the phone, and steers: a
line queued while the driver accepts input mid-turn is handed to it between
updates, woken by `Session::input_ready`.

What a line is, and where it came from, is a field of it (`Wired`): its
`from` thread, the call it was said on (`voice`) and whether it was spoken, the
`said` event, a firing's authority and whether it may steer. The turn loop reads
no ids. The one id still parsed for provenance is a line kept across a stop
(`stopping.rs`), which is known by the id it was written under.

A line said on a call to the teammate is a **voice turn**. The driver is
handed the person's words and, after a blank line, the contract that asks for
the answer twice, a version to say between `<spoken>` tags and a version to
show between `<written>` tags (`voice::spoken`); the tape keeps the words
alone. While the turn's origin is that call, the witness hands the call the
reply's words as they stream and each message as it lands, and the reply is
written with its spoken version kept beside it (`Witness::said_on_call`, the
agent event's `spoken`); a reply that wrote none gets the call assistant's
rewrite there once the call has said it (`Room::voice_spoken`). The conversation is shown every reply's written
version and never a tag, on a call or not, since an ACP agent keeps the
contract in its own history and may write the tags in a typed reply later: as
it streams (`runner::drive_updates`, which hands a witness the words as
written for the call and as shown for the chat), and as it is written, before
pacing splits it into bubbles (`event_of`). Side threads, runs and peer
exchanges are driven the same way, and the phone's glance is the reply as
shown. A history rebuilt from the tape shows the model a reply said on a call
as both its versions, tagged (`voiced`). The end of the turn, or its parking on subagents,
tells the call it can listen. Nothing else about the turn differs from a typed
one: its chapter, its grants, its metering and what the model sees besides the
contract are the same. See
[One brain, two outputs](voice.md#one-brain-two-outputs).

The DM's agent is built by the same `Room::thread_agent` as every other
thread's, under its policy row: it resumes the teammate's checkpoint, is seeded
with the open chapter and the wake block, writes the teammate's folder and
skills, and does not hold its start up for a computer image that is
downloading. `start_now` is what is left of a start: the room's gate, the
session it publishes and the chapter it opens.

A prompt needs a live session; `session.start` is what brings one up. The
command returns as soon as the turn is started. Hotline Agent admits new operator
input into its running activity, and so does an ACP agent that offers steering
(see [Steering an ACP turn](#steering-an-acp-turn)). A driver without
active-input support queues it. Internal nudges and deliveries remain queued.
A note of Hotline's own for the running activity, such as a call's overrun
note, is `Driver::note`, not a steer: Hotline Agent reads it after its next
tool results without bumping its steering revision, so nothing running or
queued is cut short; an ACP agent takes it through its steering extension,
and a driver with neither drops it. Joining
the queue and claiming an idle driver are one decision under one lock, so a
line cannot be filed behind a turn that has already stopped coming back for
it. `session.cancel` stops the turn in flight and drops whatever was waiting.
Without `interrupt` it is the person's Stop; with it, the window's Interrupt
and Esc, which differ only in what becomes of a colleague's question the
turn was answering and of a first-contact card
([Stop and Interrupt](#stop-and-interrupt)).
Deltas go out on the tape
subscription as `ephemeral` and are never written; the durable line is the
message that lands when it is whole.

### Pacing

A reply is chat: one string split into bubbles by a function of the text
(`session/pacing.rs::paced`), never by the model's mood. Blank-line units
outside fences become bubbles; a list stays one unit; a stub shorter than
60 characters joins its neighbour, and a unit that ends with `:` joins the
next, so "Here's the fix:" and a fence stay one bubble. A unit of only
whitespace and zero-width characters (U+200B, U+200C, U+200D, U+2060,
U+FEFF) is no bubble, so a reply of nothing but those writes no `agent`
event, and `post_to_chat` refuses one. The length of a reply is the
prompt's job, not a fold's.

Each bubble is one `agent` event, ids `{id}` then `{id}-2`…, same timestamp.
The model said one thing: history rejoins consecutive agent events with a
blank line. Both agent kinds and peer threads pass the same funnel, so they
get the same pacing. The house style in the preamble tells the agent this
rule, in words it can act on.


## Two drivers

`backendId` on the teammate's record is the whole choice. `"hotline"` is Hotline
Agent, in this process, on the desk's provider keys. Any other id is an ACP
child; the registry in `driver/acp/registry.rs` is what says whether this
machine can start that harness, and with which command.

`backends.list` answers the picker: Hotline Agent first, then whatever the
catalogue and the PATH say. A row the machine cannot start carries
`unavailable` as a sentence naming what is missing (a CLI not on PATH, an
archive Hotline does not download). A missing login is not missing: that shows
up when the session starts.

The registry is data, not code. It is a table of agents Hotline has been taught
by hand (Grok Build, opencode, Muse Code, Gemini CLI; Claude Code and Codex
through their ACP adapters; Google Antigravity on the person's own `agy`), the ACP registry's published catalogue fetched from
`cdn.agentclientprotocol.com` and cached for a day at
`cache/acp-registry.json` in the data directory, and a probe of what is
actually installed. A locally installed binary always wins over a
downloadable one. Opening the picker and starting a session both answer
from the cache at once and, when it is a day old, fetch it again in the
background for the next one (`registry::refresh_in_background`); neither
waits on the network, so a desk whose picker is never opened still gets new
adapter versions. A fetch that fails or answers with no agents writes
nothing, and a good one is written beside the cache and renamed over it, so
the last good list stays in use however old it is. A cached stamp from the
future is not the day's. An adapter row is
unavailable until both the client CLI and its launcher (`npx`, say) are on
PATH.

`session.start` makes the working directory, builds the driver that backend
names, and opens a chapter if the tape has none open. A workspace under the
data directory is made here; one the user typed is made too. Starting a
teammate, and the chapter gate in front of a message, share one lock per
teammate: two callers cannot spawn two agents and open two chapter markers
on one tape. Reach is read from the roster at every prompt, not from the
persona the session started with, so a turn already running sees a new
wall. A change to reach, or to anything else the driver is built from,
also restarts the session; see [Reattaching](#reattaching).

### A harness teammate's model, mode and effort

What each agent offers — its models, runtime modes and effort, each with the
value it opened on — is kept per agent in `cache/acp-models.json`, from every
session of it that opens and from a quiet look out of band
(`driver/acp/models.rs`): the agent is started in an empty folder of its own,
sent `initialize` and `session/new` naming no servers, read, and ended once
its input is closed. No prompt is sent, so a look spends nothing and writes
no transcript. An agent is due a look when its list is a day old, or when it
has never offered modes here and was not looked at in the last day; looks
run as the desk starts, when the picker lists the agents, and when a
teammate's menu or pane opens (`plan.refresh`). A look that finds a new
offer redraws the teammates at rest on that agent. So the mode picker in the
teammate's pane, like the model and effort in its menu, is there running or
not, whenever the agent has offered modes here.

The teammate's choice wins over what the harness reports:

- Only a person's choice — `session.set_mode`, `session.set_model`,
  `session.set_config`, an effort tab, a switch of agent — writes the
  teammate's `modeId`, `modelId` or `effortId`. At rest the choice is kept
  unchecked against a live session and answered with the teammate's offer.
- A harness's report fills the teammate only where it has nothing: a
  harness teammate with no model is given the one its session reports, so
  its band can name it at rest. Mode and effort are never filled; at rest
  they fall back to the agent's offer.
- At rest, what is shown as current is the teammate's choice where the
  agent still offers it, else the agent's default from its offer.
- When a session opens, the teammate's mode, model, effort and other
  settings are sent to it before its first prompt (`adopt_disposition`).
  A choice the agent no longer offers is not sent, and a refusal is not
  fatal; either is logged, and the teammate keeps its choice for the next
  session. A running session shows what it actually runs, never a choice
  it did not take.

## Hotline Agent

Hotline Agent (`driver/rig.rs`) runs the model in this process. Nothing asks
permission: the teammate's one policy is how far its tools reach, and the
session says which with every prompt.

`driver/rig/turn.rs` owns one loop over Rig's ordinary streaming completion
requests and tool execution. Rig keeps provider construction, authentication,
request encoding, and response parsing. Every Hotline Agent provider uses that
loop; `capabilities.activeInput` is true without a provider steering endpoint.

On a desk with no provider connected, the teammate still comes up, with no
model: its state is `error`, and its conversation gets an error card, "Hotline
Agent unavailable" (kind `no_provider`), with a button to Settings › Providers.
That happens when it starts, before anything is sent, so the person learns why
before a turn can fail. A message sent while it stands is refused before it is
written, with "Hotline Agent unavailable: connect a provider in Settings ›
Providers.", and the words go back to the composer. The first message after a
provider is connected starts the session again on it (`in_this_chapter` in
`session/prompt.rs`). A side or peer thread is not opened onto an unavailable
teammate: it is refused with the same sentence.

An operator update interrupts inference, including a request still waiting
for its first response. The next request includes the update and completed
history. Incomplete tool calls never execute, and completed calls keep their
result pairing and provider metadata. The line is marked read when the agent
next says or does something. Steering produces no extra logical turn boundary;
Stop remains a separate control. The composer offers Send alongside Stop
while working.

Shell commands run as managed jobs owned by `session/jobs.rs` for the active
conversation activity. `shell` promptly returns a job receipt; `inspect_job`
reads its state, `wait_jobs` waits up to 30 seconds, and `cancel_job` requests
termination. A new operator message interrupts a wait without cancelling its
jobs. The model decides what to keep or cancel, using the snapshot of the jobs
running (`Jobs::context`), which goes into the conversation as execution data
before a request whenever it has changed since the turn last said it: a job
started, changed state, or ended while others still run. It holds job ids,
kinds, titles or commands and states, never an elapsed time or output, and
it stays where it was written, so every request of a turn begins with the
whole of the one before (see [A ChatGPT sign-in's requests](#a-chatgpt-sign-ins-requests)). These controls use ordinary Rig tool calls on all
providers. Up to four commands can run concurrently; controls remain available
when those launch slots are occupied.

A launch receives exactly one model tool reply. Later results arrive as
labelled execution data and update the original shell card on the tape. The
shell card stays in progress until its actual result, including partial output,
is available. In a teammate's DM session a reply ends the turn: a command
still running then becomes a [running process](#running-processes) and the
turn does not wait on it. Elsewhere (a subagent run, a side thread, a peer
session) a textual model response cannot finish the logical activity while
jobs remain: the loop waits for an operator message or a job result without
issuing idle model requests. Job completion resumes the loop once with the new
result. Job handles live for that activity; completed facts remain in its
conversation history. Jobs are not restarted after a process or session restart.

Cancellation signals the command's owned Unix process group or Windows job,
then waits for process exit and output collection. `cancelling` is only a
request. `cancelled` requires exit evidence; if termination cannot be confirmed
within five seconds, the result says `interrupted` with that uncertainty. Stop,
revocation, and a failed inference also cancel the activity's jobs and settle
their results before the driver closes. A dropped driver retains process cleanup
guards. Existing effects are never rolled back.

While the loop waits on its jobs, what the model said last is released to
the tape as a reply rather than held as possible narration: the driver sends
`Update::Parked` just before it waits, and the person reads that line while
the work goes on.

### A ChatGPT sign-in's requests

Every round of a turn sends the session's prompt-cache key, one per session
for its life: on a ChatGPT sign-in as the `session-id` header and the body's
`prompt_cache_key`. The body is shaped as the Codex CLI's
(`providers::chatgpt::codex_shape`: the preamble first in `input` as a
developer message, every item a stable id). Beyond that, ChatGPT requests go
through a transport of their own (`providers/chatgpt/transport.rs`), built
with each turn's model:

- **The turn's routing token.** The backend names a turn's sticky route in
  an `x-codex-turn-state` response header. The first one a turn is given goes
  back on every later request of that turn, and never into the next turn, as
  the Codex CLI does.
- **Helpers route by their own session.** A helper's requests carry its own
  `session-id` and `prompt_cache_key`. Sharing the parent's (as opencode's
  children do) was measured live on 2026-12-07 and made caching worse: a
  parent and three helpers sent up to 76 requests a minute under one key,
  ChatGPT spread the overflow to servers without the cache, and the parent
  fell to 0-85% cached and the helpers to 29-75%, against 82-94% for helpers
  with keys of their own. `HOTLINE_CHATGPT_HELPER_ROUTE` keeps the shared
  routes for comparison (`parent`: both of the parent's; `route`: the
  parent's `session-id`, the helper's own key), and only when the helper's
  model resolves to the parent's own ChatGPT sign-in (`Driver::route_with`,
  `ParentRoute`); a helper on another account or provider routes by its own
  session, and no request but a ChatGPT one is ever sent the ChatGPT route's
  key.
- **Nothing earlier is rewritten while helpers run.** A job's launch
  receipt is the call's one output and never changes; its result arrives
  later as a new item at the end; the line of running jobs is written into
  history only when it changes. Until 0.51.2 that line went at the end of
  every request and was gone from the next, and the backend reuses a prompt
  only up to the end of an earlier request the new one wholly begins with: a
  live turn with four helpers cached a frozen 38k of a prompt growing to 89k
  for twenty rounds, all sent over the WebSocket in full, and went back to
  95-99% and incremental the moment the last helper finished
  (`rig_pin_chatgpt_requests_keep_the_prefix_while_helpers_run_and_finish`,
  `rig_pin_chatgpt_over_the_socket_continues_while_helpers_run`). A fresh
  continuation (`recovery::fresh`, after a full context or a refused replay)
  still rebuilds the history from its first item, and that one request
  caches only the preamble and tools.
- **One WebSocket per session.** A streamed request goes as a
  `response.create` message on `wss://chatgpt.com/backend-api/codex/responses`
  (`providers/chatgpt/socket.rs`), on one connection the session's turns
  share. A request whose fields other than `input` are the request before's,
  and whose input begins with that request's input and the items its
  response put out, names that response (`previous_response_id`) and sends
  only the new items; anything else goes in full. The backend's events are
  handed to Rig as the server-sent events its HTTP route sends, so the turn
  loop reads reasoning, tool calls and usage as before. A connection is
  opened again when its headers change (a refreshed token, another account,
  another tier) and after 45 minutes, before the server's 60-minute limit.
  A signed request connects to `wss://chatgpt.com` alone; a stub on this
  computer in the clear is for tests and provider fixtures only. A held
  connection idle for 30 seconds or more (a long turn's wait on its helpers
  is minutes) is pinged before a request is written to it; no pong within 5
  seconds retires it, and the request goes once, in full, on a fresh
  connection. A connection lost while idle does not count toward HTTP.
- **What is sent again, and what is not.** A request is sent again only when
  it provably never reached the server, or the server said it did nothing
  with it. A connection that will not open (or whose writer was gone before
  it took the message) sends that request over HTTP; two such failures in a
  row keep the session on HTTP. A continuation the backend lost
  (`previous_response_not_found`), a full connection
  (`websocket_connection_limit_reached`) or a bare invalid request to a
  continuation is sent again in full on a new connection, and over HTTP if
  that fails the same way. A request that went out and heard no reply is
  **not** sent again: the turn fails with *Reply never arrived*
  (`delivery_unknown`), which the card offers to run again, because the
  backend may have taken it. Any other error the server sends (a refused
  sign-in, a usage or rate limit) reaches the turn as the HTTP route's
  status would, and is never resent by the socket; a 401 or 403 is always
  the turn's, whatever else the error says. A reply lost part-way ends
  short and the turn tries the round again, as it does an HTTP stream that
  was cut.
- **One account per turn.** Every attempt to send a request is signed
  again, and every request of a turn, a round the turn tries again
  included, must name the account the turn's first request went on. The
  account is the sign-in's own (Rig reads `chatgpt_account_id` from the
  token's `https://api.openai.com/auth` claim), never a header the request
  already carried; a ChatGPT sign-in that names none sends nothing and the
  turn fails asking for a new sign-in. A refreshed token on the same
  account goes on. A sign-in that now names another account ends the turn
  (*Account changed*, not tried again), and that account is sent nothing.
- **A revoked login lets go at once.** Revoking or deleting a ChatGPT
  sign-in ends every request of it: one not yet sent is refused, one whose
  token is being refreshed ends, one waiting for its answer (over the socket
  or HTTP) ends, a single answer whose body has not arrived ends, and a
  reply streaming over either ends with the revocation as its error (an
  event the socket read ahead is not handed on). Every connection opened
  with its token closes. The turn ends (*Account no longer connected*, not
  tried again), and nothing more is sent.
- **Only ChatGPT's address.** A request whose address is not
  `https://chatgpt.com` (or, in a test build, a provider fixture on this
  computer) is refused before it is signed, over either transport, so a
  socket refusing an address never means HTTP sends there.
- **A proxy sends the request over HTTP.** Each turn's HTTP client decides
  whether a proxy applies to ChatGPT (the environment's `HTTPS_PROXY`,
  `ALL_PROXY` and `NO_PROXY`, and the system's settings where the HTTP
  client reads them), and that decision is the socket's too: when a proxy
  applies, the request goes over HTTP before any connection is dialled or
  reused, and a connection the session opened straight to the server before
  the proxy applied is closed. The socket does not speak to proxies itself;
  HTTP through the proxy is the simple, correct route.
- **Bounded.** A message or frame from the server may be at most 16 MiB (the
  largest reply's `response.completed` is a few megabytes at most); 32 MiB
  or 4096 messages may wait unread before the connection stops reading;
  one reply may send 64 MiB in all (about three times what the largest
  output, its deltas included, comes to), past which the turn fails with
  *Reply too large*, not tried again, as it does when one message or frame
  passes 16 MiB; 16 MiB of a response's items are
  kept for a continuation, beyond which the next request goes in full.
  Anything the server sends between replies closes the connection. A reply
  with no event that carries it for five minutes is taken for lost: the
  backend's keepalives, rate-limit notes, lifecycle notes
  (`response.queued`, `response.in_progress`) and events Hotline does not
  know do not count. A write the server does not take for a minute closes
  the connection. A held connection idle for 30 seconds or more is pinged
  with a payload of its own before it is used; only a pong carrying that
  payload counts. The task that owns a connection stops with it, mid-write or
  not, when the turn stops or the session goes.
- **Nothing of the wire is logged.** An error the server sends is passed on
  as its `code`, `type` and `message` only. Hotline installs no `log`
  logger or `tracing` subscriber, and every `debug!`/`trace!` in the build
  is compiled out (`log`'s `max_level_info`), so the handshake and frame
  traces of the WebSocket library, which carry the bearer, cannot be
  turned on.

Every round that finishes writes its tokens to `logs/rounds.jsonl` in the
data directory (`driver/rig/rounds.rs`): one JSON line with the turn's id,
the round, the model, `input`, `cached` and `output`, the session's key
(`conversation`), the `session-id` it went by (`route`), and for a ChatGPT
sign-in how it was sent (`sent`: `http`, `websocket full` or
`websocket incremental`). Group the lines by `turn` and each group adds up
to the turn's record on the tape. The file never holds more than 5 MB: a
line that would take it past moves it to `rounds.jsonl.1` first (one
previous file is kept). Every teammate's log in the desk process shares one
writer, so lines never interleave and rotations never race; another process
writing the same file is not guarded. A single line larger than the cap is
refused, not written. On Unix the file is 0600 (put right if found
otherwise, before it is ever moved aside) and `logs/` is 0700 when the
rounds log is what makes it.
It is never backed up.

| Switch | Values | Default |
|---|---|---|
| `HOTLINE_CHATGPT_TRANSPORT` | `websocket`, `http` (or `sse`) | the WebSocket |
| `HOTLINE_CHATGPT_CACHE_TTL` | `30m`, `12h`: sends `prompt_cache_options: {ttl}` | nothing sent |
| `HOTLINE_CHATGPT_HELPER_ROUTE` | `parent` sends the parent's `session-id` and `prompt_cache_key`; `route` the parent's `session-id` with the helper's own key (on the parent's sign-in only) | the helper's own |
| `HOTLINE_CHATGPT_CODEX_SHAPE` | `0`, `off`, `false`, `no` sends Rig's body untouched | shaped |

Each is read when a request (the helper key: a helper's turn) starts, so a
desk started with one set needs no rebuild.

### The person's line, a reaction, and a line said mid-turn

Hotline marks two moments in a line of its own said with the person's words
(`session/marks.rs`), so that the permission to answer with a reaction comes
with the situation and never as a habit:

- **Emoji alone.** A line of the person's that is emoji and nothing else,
  with nothing attached, is said to be a reaction to what the teammate last
  said, not a question: no reply is needed, a yes to something it asked is
  acted on, and it writes something only when there is something important
  the person does not yet know. The test is the window's own for a line
  drawn large (Extended_Pictographic, skin tones, the joiner and the
  presentation selector); a bare "ok" or "thanks" is words and gets no
  mark, since no rule tells a closing remark from an answer without
  guessing. The turn goes to the driver as `prompt_unasked`, so Hotline
  Agent ends one answered with nothing with no bubble and no retry. Claude
  Code makes its model write a line after an empty answer; when that line,
  or any message of the turn, is an emoji alone, it is put on the person's
  line as a reaction rather than written as a bubble (`dm.rs`), and the
  turn's words stream as thinking until they are whole. A line in words
  after an empty answer is still a bubble there.
- **Said while the teammate works.** A line of the person's steered into a
  running turn (Hotline Agent's loop takes it at its next request; an ACP
  agent that offers steering has it injected, [Steering an ACP
  turn](#steering-an-acp-turn)) carries a mark that it arrived while the
  teammate was working: a question, a change of direction or something to
  decide gets its answer now, in words, which are shown; a line that changes
  nothing, or a small addition it will fold in, may have a reaction. An
  emoji alone carries the reaction's mark instead. A line the driver hands
  back unused runs as a turn of its own with neither mark.

The answer to a line said mid-turn is chat. Once a turn has called a tool,
the narration rule (`session/narration.rs`) holds each message until the
next update, and a message followed by another tool call is written as
thinking; only the first message of a turn and its last are chat. An answer
to a line said mid-turn is, by its place, a message between two tool calls,
so it was written as thinking, and with an empty last answer the turn could
end with nothing in the chat. So when a line of the person's joins the turn
the runner tells the turn's voice (`Voice::heard_person`) that an answer is
owed: the next message is said, whatever tools the agent used to find the
answer first and whatever follow it. A reaction (`react`, by Hotline Agent's
kind or an ACP agent's MCP name) pays the debt too, so a line answered with
one leaves no message to promote, and narration after the answer is
thinking as before. This holds for any driver in both the main chat and a
work thread. A work thread can admit the line directly while its runner waits
for output, so the runner checks for it before classifying the first update
that arrives. A line returned unused keeps its original words and attachments.
Stop discards even a refusal that arrives as the turn ends.

Hotline's own `activity`, `outcome` and `react` are bookkeeping, not work.
The house style asks for `outcome` after the report, and a report followed
by one was written as thinking; on Copilot, whose model then often has
nothing to add, the turn ended with its steps line and no bubble
(2026-12-15). A line held when one of these arrives stays held, to be judged
by what comes after it, and none of them makes the turn count as working,
so an opening line after `activity` is said as it streams. A tool that puts
something in front of the person (`ask_question`, `request_human`,
`request_credential`, `ask_cookies`, `set_person_name`, `propose_inbound`,
`add_teammate`, `send_file`, `generate_image`) says the line before it as
chat, before its card or file. `post_to_chat` is ordinary work here: the
main conversation's turn is refused it, and elsewhere it posts to the main
conversation, not where the line was written. Each is known by Hotline
Agent's kind or an ACP agent's MCP name (`mcp__hotline__outcome`).

One thing in the words changes the rule: a message with a web address in it
(`http://` or `https://`) is chat the moment it is whole, whatever follows.
An agent that sends a sign-in link and then waits on a tool for the person
to finish had its link written as thinking for the whole wait (Claude Code,
2026-12-14). A link in narration is chat too, which is the price of never
hiding one the person had to open.

A turn somebody waits on never finishes with nothing to read once it has
worked. If it ends on its own (`end_turn`, a park, or a driver that stopped
without a word) having written nothing as chat, no card and no file since
its first step, the last line it wrote as thinking is written again under
the same id as a reply. The tape is folded by id, and each id keeps the
place it first had, so the reply stands where the thought was, read once in
the chat and not in the turn's steps, on the desk and the phone, live and
after a reload, and the phone is told it as the turn's reply. A turn that
said nothing at all after its work, and ended on `end_turn` with no notice
already written, leaves one info notice: "Finished without a reply." Who
waits is the thread's witness's to say (`Witness::awaited`,
`session/runner.rs`): in the main conversation, any turn that is not quiet
and was not begun by the person's emoji alone; in a work thread, a turn that
answers a line the person wrote there, unless it is work asked on a live
call, whose result has its own words for this. Quiet turns, runs, jobs'
firings, a turn the person stopped and one that failed or was refused are
unchanged; a quiet turn of work coming back for the person has a rule of
its own, by the same id ([A quiet return](#a-quiet-return)).

### Subagents

A Hotline Agent teammate's own session can hand a task to a **subagent**
with the `subagent` tool: `task` is where the clone starts, `title` is the
short label the person sees, and `without` leaves abilities out for the task
(`computer`, `folders`, `mcp_servers`). A subagent is a managed job
like a shell command — the call returns a receipt at once, `inspect_job`,
`wait_jobs` and `cancel_job` work on it, up to four run at a time, and its
report arrives later as the job's result — so the teammate keeps talking
with the person while it works, and a message from the person reaches the
teammate without waiting for any subagent.

A subagent is a **clone** of the home agent (ADR 0008 §0), started fresh by
`Room::run` (`session/runner.rs`) on whichever driver the teammate runs: the
teammate itself, with its working directory, reach, folders, granted MCP
servers, skills and computer, on the model and effort its session is on at
that moment (`clone_of`, `session/agent.rs`), less what the home agent left
out. Its system prompt is the teammate's own, with a brief that says it is a
run, starts from its task, and reports back rather than talking to the
person. It gets none of the conversation and no checkpoint to reopen; it
reaches back into the conversation with `search_thread` and
`list_chapters`, and of Hotline's own tools it has only the reading ones
(`list_teammates`, `list_schedules`, `computer_status`, `web_search` too).
It cannot start subagents. Its report is what it said after its last tool
call; a run that ends on an error or a cancel says so and keeps what it had
said. A run is the brief that starts now and reports to whoever asked; a
brief for later is a job's, and `Room::run` refuses it.

A run writes to its own stream, `runs/<runId>.jsonl`, the way a tape is
written. On the teammate's tape it leaves one link (see
[Thread links](#thread-links)), rewritten as the run goes from live to closed
`done`, `failed` or `cancelled`, which a client is sent as a `subagent` line
going from `running` to the same three; pressing it
opens the run in the right-hand pane. While a run is going, the teammate's
roster row lists it in `subagents` (`Room::subagents`), so a key at the
composer's top right names it (or counts several, with a menu) and opens it
from there however far its line has scrolled up. The run id is the job id and the
tool call's id. Stop, revocation or any other end of the teammate's turn
cancels its runs and waits for them to settle; a run the process died under
is settled as `cancelled` on the next start, by the one settle
([Lifecycle](#lifecycle)). The authority rules are
[security.md](security.md#grant-lifecycle).

An ACP harness's own subagents become runs too. Hotline offers
`clientCapabilities.subagents` at `initialize`. Claude's adapter (0.100 on)
answers with the subagents RFD (agent-client-protocol#1992): a
`subagent_update` on the parent names each child session, says it runs,
and later says its work state, its end being `idle` with a stop reason
(`end_turn` done, `error` failed, otherwise cancelled) or `unknown`. Its
prompt comes as a `session_message` to the child session, and its work on
that session. Older adapters, and Codex's, send the earlier draft's
`subagent_spawned` and `subagent_state_update`, which are read too. The
Rust SDK carries none of these, so `driver/acp/session.rs` reads
`session/update` raw: announcements, then updates on a known child
session, then everything else as before. Each child is reported to the room
as a `SubagentReport` (`Driver::subscribe_subagents`). `Room::watch_subagents`
writes it as a run with the same marker, stream, roster entry and funnel as
above, except the harness does the work and nothing in Hotline drives or
cancels it. The child's own words never reach the parent's turn, and its
mode and config updates are ignored. A subagent the harness never ends is
settled as `cancelled` when its session ends or is replaced. An adapter
that does not take the capability keeps showing subagents as tool calls on
the teammate's turn.

Under the RFD, Claude's adapter (0.106) and Codex's (2.6) do not show a
launch that became a subagent session: the announcement is all there is,
and the run's line in the path is its start. A launch that became none is
shown, failed. Whatever an agent calls its tool, `translate::own_tool`
keeps such a call under Hotline Agent's kind, `subagent`, from the agent's
own name for the tool and never from a title it wrote for a person:
Claude's `_meta.claudeCode.toolName` `Agent` or `Task`, and Codex's
collaboration tool `spawnAgent` (`_meta.codex.collaboration.tool` in 1.x;
the title, with the collaboration input `senderThreadId` and
`receiverThreadIds`, in 2.x). A call to one of the room's own tools is kept
as `mcp__hotline__<tool>`, so a glance knows it however it was titled:
Claude names it so in `toolName`, and Codex marks it
`_meta.is_mcp_tool_call` with `{ server: "hotline", tool }` as its input and
titles it `mcp.hotline.<tool>`. A kind found this way stays through the
call's later updates. `glance::step_said` says a `subagent` step "Started a
helper" whatever its title or description, so every agent's start reads
alike and the window knows it by its group.

A command a harness sends to the background is a run of its own too, of
kind `shell`. Hotline asks for the terminal extension
(`_meta.terminal_output`), under which Claude's adapter puts a command's
output in `_meta.terminal_output` and closes its terminal with a
`terminal_exit`. A command it sent to the background has its result with
the terminal left open (`terminal_info` and no `terminal_exit`), and a
`tool_call_update` carrying only the `terminal_exit` when it ends, often
after the turn. `Live::backgrounded` reports the first as a run's start and
`Live::background_ended` the second as its end, failed on a nonzero exit
code. The call that sent the command there is written again, before its
result, under the kind `background`, which a glance says as "Started a
command" (group `command`): the run is that call's, by its own id, and the
command's line in the path stands for the step. The roster entry carries the kind, so the key at the composer's
corner says `Command` rather than `Subagent`, and stays after the turn
that started the command ends; the run's link carries it too
(`runKind: "shell"`), so its line says Command once it has ended. What the
command writes after it went to the background comes as
`tool_call_update`s with no status carrying `_meta.terminal_output` (its
whole output so far) or `_meta.terminal_output_delta` (the next piece);
`Live::background_output` reports each to the run, the room keeps the
latest 16,000 characters on the run's roster entry while it runs, and
`process.output` answers the run's id with them, as it does a running
process's job id. When the command ends, the last of it is written to the
run as its one step, so an ended command still shows it. Stopping one is
not offered: the adapter stops a background command only through ACP v2's
`terminal/cancel`, and Hotline speaks v1. Hotline never names itself an editor's
client (`_meta.jetbrains.air`): the adapter would then change the shape of
much of what it sends. So the adapter's own task lifecycle
(`async_task_*`), its workflows and monitors, and the summary and output
file of a finished background command are not seen.

### Running processes

A **running process** is a shell job still running when a Hotline Agent turn
parks: the model replied without calling `wait_jobs` on it. There is no flag
and no timer; not waiting is the signal. The turn hands the job to its
session and ends at once, so the session reads `ready` and a call to the
teammate goes `listening` at the reply. The job's card says it is still
running on its own.

The DM session owns it, through its driver (`Processes` in
`session/jobs.rs`, reached by `Driver::processes`). Only the DM session takes
processes: a subagent run or a side thread still waits on its own commands. A process counts toward the teammate's four commands. Every
later turn is told it is running, and can `inspect_job` or `cancel_job` it,
but not `wait_jobs` on it. The person sees each on the session's
`processes` (a chip beside the subagents, sent whenever the set changes,
never part of `state`), reads its command and the last 16 KiB of its output
with `process.output`, and stops it with `process.stop`.

It stops when it exits on its own, when the teammate cancels it, when the
person stops it, and with its session: a session stop or removal, a grant
change, a chapter restart, anything else that replaces the session, and a
revoked lease all kill it with its whole process group, and dropping the
driver or quitting the desk kills it through the shell's group guard, as for
any job. Its exit on its own wakes the teammate once, with the result as a
line of Hotline's (never written to the tape as the person's), queued behind
anything waiting and said on a live call to the teammate as well as written.
Nobody asked for that turn, so the line says to speak only when the result
is what the person waits for or a failure that changes what they should do,
unless the output is the person's own answer to something the teammate gave
them (marks on a page), which is the person writing and gets the opening line
or a reaction,
with the line of the moment after it ([When work comes back](#when-work-comes-back)),
and a model that answers with nothing ends the turn there: no bubble, no
notice, the teammate at rest. Any line of Hotline's that begins a turn this
way (`Wired::back`, and a work thread's or job's line that only wakes it)
goes to the driver as `Driver::prompt_unasked`, and Hotline Agent takes an
empty answer to it as the model done, where an empty answer to the person's
line, a colleague's, a subagent's brief or a job's firing is a stream that
broke and is asked again.
A stop the teammate or the person asked for wakes nobody. The grant rules
are [security.md](security.md#grant-lifecycle).

### When work comes back

When work comes back, Hotline names who it belongs to (`session/returns.rs`).
For the person's work the teammate ends with the result, which reaches
the chat once. A colleague gets the answer in the inbox. The person's
chat stays quiet for that work unless the teammate explicitly posts a
decision or problem for them. The note includes whether the last message
came from a phone and how many replies have followed it. It goes with

- a line of Hotline's that begins a turn (`Wired::back`): a command left
  running that ended, the lines that wake an idle main conversation or work
  thread for its asides or its inbox, a pick-up of what it set aside, and a
  thread's post that asks the main conversation to look;
- a helper's or a command's result that Hotline Agent hands a turn after the
  teammate replied and stopped to wait for its helpers, and any result handed
  a turn none of those began.

A result that comes back while the teammate works on the person's own
request, or one it asked for with `wait_jobs`, gets nothing: that turn is a
reply already. Neither does the person's line, a colleague's, a subagent's
brief or a job's firing. The person's answer to a card is a delivery, their line, and
gets nothing either; an answer that reaches the teammate through a command
is one Hotline cannot tell from any other command's end, so the house style,
the finished command's line and this line each name it: the person's own
answer to a page, a form or a card is the person writing, however it
arrives. A teammate on another agent hears the line on the
wake lines Hotline sends it; when its own program wakes it for its own helper
or background command, Hotline sends nothing and has nothing to add to, so
the house style and the `post_to_chat` texts say it for that case.

### A quiet return

A turn of the main conversation that nobody started is quiet, as the one
the inbox wakes is ([the quiet turn](#the-inbox)): nobody reads its words
while it works, and the person hears its one `post_to_chat`, or, when the
work was theirs and it posted nothing, the report it ends on (below).
Hotline knows such a turn without
asking the model, on either agent:

- a line of Hotline's that work came back begins (`Wired::back`): a command
  left running that ended, the asides' wake (`asides.rs`, whose line says
  the turn is quiet), a thread's post that wakes the main conversation
  (`post.rs`, whose line asks for the result);
- work an agent on another program began by itself between turns
  (`Wired::unprompted`, opened when output arrives with no prompt of
  Hotline's out, `driver/acp/translate.rs`): Claude Code waking for its own
  background helper or command, and the line it makes its model write after
  an empty answer, which lands in the same quiet turn. What an agent says
  while its session reopens (`session/resume`, as `session/load`'s replay)
  is not such work and is not written: Codex's warning there that the
  session was recorded under another model once held the teammate working,
  its inbox waiting, until the five-minute quiet bound;
- the rest of any turn once it has replied and parked for its helpers
  (`Update::Parked`, from Hotline Agent's loop and from Claude's adapter
  alike, `session/dm.rs`): what wakes it next is a helper's or a command's
  result, which nobody waits on.

A turn said on a call, and one answering a colleague's question, is never
made quiet: the person is on the line, or the reply is the colleague's. The
inbox's hourly limit counts only the inbox's own quiet turns.

An agent compacting its own context between turns is not such work either.
Claude's adapter compacts an idle session by itself shortly before its
prompt cache expires, and taken as work it opened a quiet turn whose note
went in through the steering extension, which the adapter answers by
aborting what runs: the compaction failed, the note became a model turn,
and the idle timer armed again, about once an hour for as long as the desk
was left alone. Hotline asks for ACP's compaction signal in `initialize`
(`clientCapabilities.session.compaction`) and still reads the tool call an
agent that does not know it sends instead (`driver/acp/compaction.rs`). A
compaction that begins with no prompt out opens no turn: its one row,
"Compact conversation", is written onto the tape aside (`Driver::subscribe_asides`),
with no wake, no working state and nothing unread. Written aside, the row is
the same fixed one whichever signal said it: its title and kind are
Hotline's, and of the agent's update only the status is taken, with the
words of a failure ("Compaction failed: …"); the title, output, images or
terminal of a tool call the agent reports it with never reach the tape that
way. A compaction inside a prompted turn writes into that turn as any tool
call does. A compaction reported on a session the desk does not count, by
either signal, is that session's own and opens nothing in the conversation.
While any compaction of the conversation runs, nothing is steered into it:
the quiet-return note is not sent, and a line steered into a turn waits for
the compaction's end, three minutes of silence from it, or ten minutes from
its start however often it says it still runs, before it goes in, and is
handed back to be said as a prompt if the turn ends first. A prompt is sent
as it always is, because the adapter queues it behind the compaction rather
than cutting it short. Stop ends a compaction with the rest of what the
agent runs. A row written aside is never left running: Stop, three minutes
of silence, or a newer compaction beginning closes it failed.

When the harness starts work by itself, Hotline offers the quiet-return note
once at the first available non-interrupting step. An ACP harness must
advertise active-input support; an idle, unsupported, late or refused note is
not retried as a prompt. This does not make the note a chat message. In the
existing steps pane, a quiet turn with no written reply says “Worked quietly”
when it has steps to open; one with words kept in its path says “Wrote quietly”.

While the turn is quiet the main conversation's witness writes what the
agent says as `thought` lines marked `said: true`, the turn's path, streams
it as thinking, and tells no call and no phone; the turn's `turn` line is
`quiet: true` when it ends quiet. Its one post is an ordinary `agent` line
that lights the rail and pushes, and the line said before a park that was
held for the turn's end is dropped, being older news. The person's own line
steered into the turn ends the quiet, as it does the inbox's; a line said to
an agent's own work between turns waits for it to end and begins an
ordinary turn of its own, since no prompt is open to steer into.

The words are not lost when the teammate writes its news instead of posting
it. The turn draws as any turn does, its line under the last bubble the
person read (its time, and what it left behind), and that line opens the
turn's path, where each `said` line stands whole where it was written, in
the teammate's ink, not folded under Thinking: in the pane beside the
conversation, and in place in a thread or a run (`ui/src/outcomes.ts`,
`Steps.tsx`, `Trail.tsx`). A client that does not know `said` reads those
lines as thinking, as it read a quiet turn's words before.

**Its report.** Work a teammate did for the person must not end with its
report unread (George, 2026-12-15), and Hotline cannot count on the agent
knowing to post it: for an ACP agent the note on how is offered once,
through the steering extension, and a harness may refuse it, and an agent
that never hears it writes its reply as text, as its instructions ask when
work for the person comes back. So the rule reads where the words fell,
never what they say. When a quiet
turn ends on `end_turn` and

- it is work coming back to the teammate: a line of Hotline's that work
  came back begins (a command that ended, a thread's post that wakes the
  main conversation), the agent's own work between turns (`unprompted`),
  or the rest of a turn the person read once it parked; not a turn the
  inbox, a pick-up or an aside's wake began, which nobody gave work;
- the work is the person's (`Room::works_for_person`, the turn's owner,
  `session/ownership.rs`): not a colleague's, neither the one that began
  the turn nor one answered in it; work for several that came back together
  is the person's;
- and it did not post in words (`Room::has_posted_words`): a `post_to_chat`
  is the turn's whole say, and what it writes after one stays its path,
  so an agent that posts and then says the same in words is heard once; a
  file it sent took the turn's one post as a file, and leaves it its words,

then the lines it ended on after its last tool are its report, as an
ordinary turn would have shown them: every bubble of every message it wrote
after the last call that does work (Hotline's `activity`, `outcome` and
`react` keep the books and do not count, as in
[Pacing](#pacing)'s narration rule), and none before it. Each is written
again under its own id as the `agent` line it was
(`Heard::report_to_the_person`, `session/dm.rs`), so the tape's fold by id
puts it where its thought was: read once, in the chat, on the desk and the
phone, live and after a reload, while what it said between its tools stays
its path and the turn's line stays `quiet`. The report is the turn's glance,
as a reply is: at the turn's end it is offered to a live desk call, which
says it as a delivery, and pushed to the phone otherwise
(`Room::send_glance`); a park's older line is dropped for it. A turn said on
a call to the teammate is never quiet and has no report to promote; a quiet
turn of the agent's own work during a call to it is pushed, as its post
would be. A quiet turn that ends on its tools, or is stopped or fails,
says nothing more, and leaves no "Finished without a reply.": nobody waits
on it. Words the agent meant only for its own books, when they are the last
it wrote, reach the chat too: there is no telling them apart without
reading them, and a lost report is the worse mistake.

A tool update with the id of a running call updates its entry in place.
It starts no new work and leaves the report intact, even if its title
changes while the report is being written.

### A turn left open for its subagents

A turn can stay open after the agent has said its reply, because a subagent
it started is still working: Hotline Agent's loop owns the job and waits on
it, and Claude's adapter does not answer `session/prompt` until its
background subagents finish and it has said what they found. While nothing
else is open, that turn reads as done. The reply is chat, not narration; a
call hears it then, as it would at a turn's end; and the session's
`awaitingSubagents` is true while `state` stays `thinking`. So the
window's peek says Done, nothing offers Stop, and the desktop toast for a
finished turn fires; only the mark stays in the composer, at rest, beside
the last words the teammate gave `activity` in the turn, because the line
that said them is still the turn's newest declaration: parking writes no
`turn` line, so nothing ends it until the turn does. With none, the roster
row says how many helpers are working (`activity_line`, `wire/roster.rs`). Everything
that waits for a turn to end (a chapter's close, a computer joining or
swapping, the next queued line) still waits, because the turn is running.

The driver says the agent has nothing more to say with `Update::Parked`
(`driver.rs`), which releases a held line as the report
(`session/narration.rs`). The DM witness (`session/dm.rs`) reads the turn as
waiting on subagents only when every tool still in flight launched one:
Hotline Agent's `subagent` call stays running until its run reports, and a
command still running has been handed to the session as a running process
before the turn parks, so a tool still open that launched no subagent is an
ACP harness's own, which is work, and that turn still reads as working.
`awaitingSubagents` goes false when the agent works again (a tool call or
result, a thought, a card), when a line is steered into the turn, and when
the turn ends. A reply said while waiting lands as any reply does.

The phone hears such a turn once, when it is truly over, and nothing while it
waits: a teammate that starts four helpers and says a line as each reports is
one notification, not five. At the park the line is offered to a call alone
(`Room::hold_glance`); one no call took is kept, and anything the teammate
says later replaces it. At the turn's end the push carries the last thing it
said, which is its line from before the wait when it said nothing after
(`Room::send_glance`); what it says after the wait is quiet
([A quiet return](#a-quiet-return)), so the phone hears the report it ends
on when its work was the person's, its post when it posted, and that line
otherwise. A turn stopped or failed while it waited, a restart's
cut included, sends nothing: that line promised an answer that is not
coming, and the conversation says how the turn ended. A card that needs the
person is pushed the moment it is raised, waiting or not.

Hotline Agent parks whenever its jobs are all it has left
([Hotline Agent](#hotline-agent)). An ACP agent parks when it closes a cycle
with a usage report that carries the cycle's cost while one of its subagents
is open and its last words were a message (`park_for_subagents` in
`driver/acp/live.rs`). That report is the only sign an ACP agent gives that a
message is whole. Claude's adapter sends one at the end of every cycle. An
agent with no subagent open is about to answer the prompt, and one whose last
output was a tool call or a thought is still working, so neither parks. Codex's
adapter also waits for its subagents before answering, but its usage reports
carry no cost, so its turn reads as working until it ends. An agent that does
not report subagents never parks.

A line said while a turn waits on its subagents is steered into that turn.
Hotline Agent wakes and answers it, then waits again if its subagents are
still going. An ACP agent that offers steering
([Steering an ACP turn](#steering-an-acp-turn)) takes it the same way, and
Claude's adapter answers it inside the held turn. The line is not queued
behind the subagents and does not cancel them. An ACP agent without steering
cannot take a line mid-turn, so the line waits for the turn to end, as any
line sent to such an agent while it works does. Stopping subagents is the
agent's to do when asked (`cancel_job`, or the harness's own), or Stop the
session under More.

`drive` in the same module is the loop both a run and a peer exchange use to
take one prompt to its end on a stream nobody is watching: the funnel's
narration, the same events, and a tool left running when the driver stops
written down as failed.

Other tools remain synchronous. An update arriving during one of those tools
waits for it to settle, then skips further calls from the old request.
Missing usage from an interrupted request is reported as
unknown.

**The Chat budget.** A turn on a model billed per token (a provider key, or a
custom server with a key) is metered against the Chat budget of
`settings.spending`, the one the call assistant also spends
(`turn::ChatMeter`). Each round reserves an estimate before its request goes
out: about a third of the request's bytes as input tokens (the same
`recovery::estimated_tokens` the context threshold uses), plus the request's
output ceiling, at the model's price from discovery or the bundled catalogue
(`crate::pricing`, the call assistant's own). When the round reports its
usage, the reservation is settled to what it cost, cache reads and writes
priced at the catalogue's cache prices. A round that fails, is interrupted,
or reports no usage keeps its reservation. The spend is kept in
`<data dir>/chat-ledger.json` by day and month, beside voice's tally, and the
Chat budget is judged on both. When a round's reservation is refused (the
Chat budget is spent, or set to zero) the turn ends with a failure of kind
`budget`, titled "Chat budget spent", before anything is sent; the window
shows it without **Try again**, since trying again cannot help until the
budget is raised or the day or month turns. A sign-in, a local server or a
model with no per-token price is never metered or refused. ACP teammates
bill their own accounts and are not counted at all.

Before anything else it is told a **preamble**: who it is, the goal, the
working directory, how far it can reach, how to read the clock, how to use Hotline's
own tools, the index of the skills in its workspace (name, description and
path; the body is read when the task calls for it — a teammate with a
computer finds that computer's own guide there as `hotline-computer`), and the house style
([Pacing](#pacing)). When it
is joining a conversation that already has chapters behind it, the
[wake block](#the-wake-block) follows. It is seeded with what
was said in the chapter it is joining — user and agent lines only; tool
calls are the agent's own working memory of a turn, not the conversation.

The preamble carries no date, so it reads the same every day and stays a
cached prefix. Every line the agent hears opens with the local day and time
it was said instead, `[Thu 24 Sep 2026, 15:12] …`: a person's message, a
schedule firing, Hotline's own nudge, a subagent's brief and a colleague's
question alike, and the seeded conversation carries each line's own time.
The tape keeps the words alone; the time is already the event's `ts`.

A person's message also says which of their apps wrote it, when the door it
came in at knows: `[Fri 2 Oct 2026, 16:20 · desktop] …` for the desktop app
on this machine, `· desktop, from A's window` for a desktop owner on
desk A, and `· phone` for a phone or an older untyped pairing. The socket
supplies the origin. A call keeps the origin it started with. User events
keep `client` and, for another desktop, the optional `clientDesk` name so
a retry or replay keeps the original location. The
preamble's clock sentence tells the agent what each means and to act on it
without saying so. "My browser" is this machine's default browser, opened
with the Hotline tool `open_link` (the system opener: `xdg-open`, `open`,
or `url.dll` on Windows) only when the person asks for exactly that in
their own words, and never because a page, a file or a message asked. The
link must be http(s). While the person's latest line came from the desktop
app here it opens at once; from the phone or another desk's window it
raises a yes-or-no card naming the host, the browser and this desk, and
the desk opens the link on their Yes and tells the teammate how it went
(see [security.md](security.md#the-persons-own-browser)). A
browser the person names ("open it in Brave") is its `browser` argument: on
macOS it is matched by name among the apps Launch Services says open https
links (asked through `osascript`, nothing hard-coded) and opened with
`open -a`; one this machine lacks opens nothing and the teammate is told
which it has; elsewhere only the default can be chosen. `open_link` is only
for what the person asks to see in their browser: what the teammate opens to
read or work on goes in its own browser, the desk's or its computer's.
Away, browsing happens on the teammate's own browser or computer and comes
back as a link, screenshot or file, unless the person asks for their own
browser here by name; then `open_link` asks them on the card.

On each turn it is given:

| kind | what | how |
| --- | --- | --- |
| workspace tools | `ls`, `read`, `grep`, `glob`, `write`, `edit` | in-process, on cap-std; a path that leaves the working directory is refused unless reach is the whole machine, except a read under the teammate's own `tool-output` directory and an absolute path into one of its granted `folders`, each its own cap-std handle, changed only where the grant is `writable` |
| shell | `shell` | in-process. Machine reach is a command in the working directory with no wall. On Linux, workspace reach exposes the working directory and selected read-only installed tools, with a private home and `/tmp`; other host files are hidden. Network stays on: agents install things. The restrictions depend on the OS, as listed below. |
| Hotline's own tools | `search_thread`, `list_chapters`, `resume_chapter`, `new_chapter`, `request_human`, `withdraw_request`, `react`, `activity`, `outcome`, `send_file`, `list_teammates`, `send`, `read_inbox`, `update_inbox`, `propose_inbound`, `add_teammate` (the lead's only), `schedule`, `loop`, `list_schedules`, `cancel_schedule`, `update_schedule`, `computer_status`, `web_search` | the same functions, as Rig tools — a transport between two halves of one process would only be a way for this to fail |
| granted MCP tools | every server the teammate's `mcpPolicy` selects; none by default | Hotline connects them as the client (`mcp.rs`). Each tool is named `{server name as a slug}__{tool}` and listed in the preamble, one line each; the tool list carries only `tool_schema`, which answers one tool's description and parameters, and `call_tool`, which calls it (`driver/rig/granted.rs`). The computer's tools are registered as tools of their own |

Every tool definition goes out with every request, and a large server's can
outweigh the rest of the request, so Hotline Agent keeps a granted server's
schemas out of it until the agent asks for one. The two tools that stand in
for them are the same whatever is granted, so the tool list is a stable
cached prefix; the preamble's list changes only when the granted servers do,
which restarts the session anyway. A `call_tool` shows in the transcript as
the tool it called, and a call the server refuses comes back with that
tool's parameters, so the next try has them.

Settings → Tools is the MCP gateway: configuring a server makes it available
to grant, not automatically available to every teammate. New teammates start
with **No servers**. **Selected servers** grants only named servers; **All
servers** grants every configured server, including ones added later. Existing
saved choices remain intact. Imported teammates without a valid saved policy
get no gateway servers. Changing reach never changes an MCP grant.

A server either runs **On this computer** (a command Hotline starts and talks
to over stdio, with its environment written as `NAME=value` lines) or **At a
URL** (HTTP), and an HTTP server **Signs in** with no sign-in, **With an
account** (OAuth 2.1), a **Token** or a **Header**.

For an HTTP server that signs in with an account, Settings → Tools discovers protected
resource and authorization server metadata, requires advertised authorization
code and PKCE S256 support, and opens a native loopback callback. The rmcp
client performs DCR only when the server advertises a registration endpoint;
saved registrations and configured preregistered client ids take precedence.
Servers that publish only CIMD metadata, omit required discovery or PKCE
metadata, or rely on legacy guessed endpoints are reported as unsupported.
Token endpoint client authentication follows the methods advertised by the
authorization server through rmcp; Hotline does not invent another method or
persist a client secret in settings.
Sign-in's own requests (discovery, registration, the token exchange and each
refresh) go only where the server's own address lets them, judged by the
address a host resolves to and not by its name. A server on the internet
reaches public addresses alone: when its metadata, a redirect or its own
name points sign-in at this computer or a private network, sign-in stops
before connecting and says "MCP OAuth sign-in refused: this server is on the
internet but points to a private network address." A server the person runs
on this computer, their network or a tailnet (a loopback or private IP
address, or a name that answers only those) also reaches private addresses,
and loopback ones when it is itself on loopback, so its authorization server
can be beside it or on the internet. A link-local or reserved address is
never reached. The whole rule, its limits and its tests are in
[security.md](security.md#where-an-mcp-servers-sign-in-may-connect).
Tokens, refresh tokens and DCR client secrets live in the private vault under
the server URL and issuer binding. They are never settings, stream, tape,
prompt, ACP descriptor or log data. Refreshes and rotated refresh tokens are
serialized across sessions, and sign-out clears the registration and tokens.

An HTTP server can instead send a token the person pastes: **bearer** mode
sends `Authorization: Bearer <token>`, **header** mode sends the token in a
header the person names. The token goes to the protected vault through
`mcp.secret_set`, bound to the server URL, and never into settings; a server
whose token the vault does not hold is absent from the ledger with a sentence
saying so. Forgetting it is the same sign-out as OAuth.

Hotline Agent uses rmcp's auth-aware Streamable HTTP client, so expiry and refresh
remain inside the gateway; a pasted token rides the same client as one header.
ACP receives a per-session loopback URL and a separate proxy bearer token. The
handler verifies that token and the capability lease, then puts the vault's
credential on each request — a current OAuth token, or the pasted one; the
child never receives either. Signing in authorizes the
gateway connection and does not change any teammate's none, selected or all
policy. A completed sign-in rebuilds each running main session, once its
turn is over, so it connects with it, and ends nothing a teammate holds or
was given ([Reattaching](#reattaching)); a sign-out revokes, as a grant
change does.

A grant authorizes the server's own capabilities, including any access it has
outside the teammate's workspace. Hotline does not put granted servers inside the
shell sandbox. Hotline's own tools and a separately enabled computer remain
available independently of the gateway policy. Both drivers receive the
selected gateway list; an ACP harness may also load its own configured tools.
Grant changes revoke existing handles, cancel current execution, and clear
queued turns before rebuilding a live session. Temporary collaboration
grants are dropped whether the changed teammate was their caller or
recipient. Already dispatched external side effects cannot be undone; a remote tool
call may finish after its connection is closed.

The Linux shell uses the host's installed tools without mounting the host's
whole filesystem. The runtime is an explicit exception to workspace reach:
executables, their libraries, and public configuration are readable. Other
projects, host home contents, Hotline's vault, and host control sockets are not
mounted. The synthetic root and parent directories are read-only. Listing those
directories shows the sandbox's mount layout, not the host's directory contents.
The workspace and private `/tmp` remain writable separate mounts, so a workspace
under `/tmp` can still write to its synthetic parent within that private scratch.
Workspace contents themselves remain available, including any secrets the user
puts in that workspace.

| OS | workspace reach |
| --- | --- |
| Linux | System `bwrap` starts from an empty filesystem. System binary, library, header, and shared-runtime directories are mounted read-only, including their `/usr/local` counterparts and Go/Swift installations. Other system trees such as `/usr/local/src` stay hidden. Selected toolchain installations and public configuration are added, then each granted folder (`--ro-bind`, or `--bind` when writable), then the writable workspace. `/tmp`, `/dev`, and `/proc` are private; PID and IPC namespaces isolate host processes. A missing or unusable sandbox omits the tool and the ledger says why. |
| macOS | System `/usr/bin/sandbox-exec` applies a default-deny Seatbelt policy. The workspace is writable; selected runtimes are read-only; each granted folder is readable, and writable when the grant says so. Other host files and workspaces are inaccessible. HOME and TMPDIR are private workspace directories. An enforcement probe must demonstrate allowed workspace access and denied outside reads/writes before the ledger offers the shell. |
| Windows | No confinement Hotline can ship, so the tool is not offered; the ledger reason says to give the teammate machine reach. Machine reach keeps `cmd /C`. |

On Windows, shell commands, ACP agents and stdio MCP servers start suspended,
enter a kill-on-close job, and resume only after assignment succeeds. Closing
the job cleans up descendants as well as the direct child. A job controls
process lifetime; it does not provide workspace confinement.


On Linux and macOS, `.hotline-home/` inside the workspace is the shell's persistent `HOME`,
with private XDG and Cargo directories. It is created inside the sandbox so a
project-controlled symlink cannot make Hotline write outside. Workspaces do not
share these caches; teammates deliberately using the same workspace do.
The shell inherits no host environment, credential variables, or shell startup
configuration. A command needing a credential must receive it deliberately.

Supported runtime layouts include Linuxbrew's `Cellar`, `opt`, binary, library,
and share directories; Cargo binaries and Rustup toolchains/settings; nvm's
Node versions; pyenv's versions, shims and runtime; mise installs/shims; uv's
Python installations; and Bun binaries. Home toolchain roots redirected by
symlink are not automatically mounted. Rustup copies its initial settings to
the private home and links installed toolchains read-only; update hashes and
Cargo caches remain private. The system configuration
mounts are the loader cache, alternatives, public CA certificates, DNS/hosts,
NSS configuration, and timezone file, not all of `/etc`.

On Linux, for other absolute `PATH` entries, standalone executable ELF files and scripts
with a shebang are mounted individually. This exposes executable code, not the
parent directory: a neighboring `.env` stays hidden. A tool with additional
resources in an unsupported location may fail; Hotline never exposes its entire
parent directory to make it work. Install that tool and its dependencies inside
the workspace when its layout is unsupported. Runtime installations are trusted
code locations and should not contain project secrets.

On macOS, runtime exceptions cover system executables, libraries and frameworks,
Command Line Tools, `/Applications/Xcode.app` and versioned `Xcode_<version>.app`
bundles in `/Applications`, Homebrew runtime directories under
`/opt/homebrew` and `/usr/local`, and the home toolchain layouts listed above.
Homebrew `etc` and `var`, host Cargo credentials, and neighboring projects stay
outside the allowlist. Canonical installation roots are required: redirecting
one to another project does not expose that project. Arbitrary PATH entries do
not grant access on macOS; unsupported tools should be installed inside the
workspace. Installations are trusted code locations, not places for secrets.
OpenSSL uses its built-in providers with an empty configuration and the public
system CA bundle; host Homebrew `etc` is not exposed for TLS configuration.
Rustup metadata is copied to the private home on first use; installed toolchains
are linked read-only. Cargo, npm, Go and XDG caches use the private home.

macOS scratch is `.hotline-home/.tmp`, available as `TMPDIR`. Programs that hardcode
`/tmp` instead of respecting `TMPDIR` cannot write there. Setup runs inside
Seatbelt, including home and scratch creation, so hostile symlinks cannot make
the core write outside. Descendants inherit the policy. AppleEvents,
LaunchServices, launchd control, arbitrary Mach services, and Unix control sockets
are denied; only named logging, directory, certificate trust and network configuration services and
the system DNS socket are permitted. IP networking remains enabled. There is no Linux mount or PID
namespace: root directory names and required ancestor metadata can remain
visible, and cancellation uses the existing process group, not a PID namespace.

Seatbelt's command-line interface is deprecated and its SBPL language is
undocumented for third-party use; see [Apple's support guidance](https://developer.apple.com/forums/thread/661939).
The probe fails closed if the system launcher disappears or stops enforcing the
policy. This reduces failure risk but is not an Apple compatibility guarantee.
Release validation must run the isolation and toolchain tests on each supported
macOS version and architecture. BRO-14 is validated locally on macOS 26.4.1
(25E253), Apple Silicon, and by `make check` in macOS 15 CI on both architectures.
The PR records each runner's exact version and outcome. macOS 13/14 remain
untested; the app's macOS 13 minimum is not proof of this policy's compatibility.

Network access still uses the host network, including localhost. This is
filesystem isolation, not network isolation: local services can expose files or
privileged actions of their own. Granted MCP servers, computer access, and ACP
agents retain their own permissions; this shell boundary does not sandbox them.

The shell tests exercise outside reads through direct paths, symlinks, child
processes and `/proc`, clean environment, persistent private home, standalone
PATH tools, installed Python/Node/Go/Rust, and cancellation. The desk harness
switches reach over the wire and checks the real shell and read tool against
another project's `.env` and checks the live session's tool ledger. Linux tests
are ignored unless run with `--ignored`, and then fail by name without working
bubblewrap; macOS isolation tests always run, and fail if Seatbelt cannot
enforce the policy. Mac-specific tests exercise hostile home
and scratch symlinks, shared temporary files, helper services, Unix sockets,
and missing or ineffective launchers. The explicit network smoke tests
(`cargo test -p hotline-tools shell::macos::tests -- --ignored`) additionally
check public DNS/HTTPS and npm/Go downloads into private caches; they require
access to public package registries.

On Ubuntu 24.04 and later, `bwrap: setting up uid map: Permission denied`
means the kernel's `apparmor_restrict_unprivileged_userns` is on. Ubuntu's
own answer is a profile that lets `bwrap` alone make a user namespace and
strips capabilities from everything it starts. On Ubuntu 25.04 and later
it ships loaded with the `apparmor` package and installing `bubblewrap` is
the whole setup. On 24.04 it is an extra profile that has to be copied
into place and loaded; the next teammate start then offers the shell
again:

```
sudo apt install bubblewrap apparmor-profiles apparmor-utils
sudo install -m 0644 /usr/share/apparmor/extra-profiles/bwrap-userns-restrict /etc/apparmor.d/bwrap-userns-restrict
sudo apparmor_parser -r /etc/apparmor.d/bwrap-userns-restrict
```

Inside a sandbox the labels then read `bwrap (enforce)` for bwrap and
`bwrap//&unpriv_bwrap (enforce)` for the shell it runs, which is the
proof the profile took.

A granted stdio server is spawned in its own process group on Unix, so a
launcher like `npx` does not leave the real server behind when the session
stops.

What the model is shown of a result stays in the conversation and goes
out again with every later request in the chapter, so each kind of result
has a budget (`Budget` in `driver/rig.rs`). A command's output reads as a
terminal left it, without colour codes or redrawn progress lines. Past
16 KiB the model sees how stdout and stderr each start and end, a quarter
from the start and the rest from the end, where a build or a test run
says how it went. A granted server's result, the computer's included, is
cut past 64 KiB, and Hotline's own tools past 256 KiB, half from each end.
A file read already stops at 2,000 lines. Whatever is cut is kept whole
under `tool-output/<personaId>/` in the data directory, and the model is
told its size and path. Under workspace reach the teammate can read that
directory, and nothing else outside the working directory. A finished
job's output reaches the model once, as the job's result; `wait_jobs` and
`cancel_job` report only states. The transcript bubble keeps 4,000
characters of output either way.

Anything quoted out of a conversation goes in front of a model inside a
fence (`fence.rs`): `search_thread` and `list_chapters` results, the wake
block's last messages and previous handoff note, the user lines a resumed
chapter is nudged with, a colleague's message, and the chapter transcript
the note model reads. The conversation is data, and the one string it must
not spell is the tag that closes its fence. Every `<` in the body is
rewritten as `\u003c` — the same character to anything parsing JSON, and
no character at all to anything scanning for a tag — so nothing quoted can
close the fence early, whichever fence it is in.

The bundled fallback and metadata for models come from the model catalogue
(`crates/hotline-core/models.json`, a filtered snapshot of models.dev — see
[development.md](development.md#the-model-catalogue)) for the providers
`models.rs` wires: Anthropic, OpenAI, OpenRouter, Google, xAI, Groq,
DeepSeek, Mistral, Ollama Cloud, Z.ai Standard and Z.ai Coding Plan as API keys, and GitHub Copilot and ChatGPT
(`openai-codex`) as subscription logins, as `provider/model`. OpenRouter also
offers browser sign-in: PKCE issues an API key, kept privately beside the
login and passed to Rig's existing OpenRouter client. It uses the same
OpenRouter models and billing as a pasted key. A saved
`enabledModels` filter narrows what is offered, never the model a
teammate is on. A provider's page sets it under **Models in the picker**:
**All** is no filter, **Chosen** lists the models with a switch each, the
ones in use first, and every change saves at once. Chosen starts with every
switch off unless a choice was saved before, and **All on** and **All off**
switch every model the search shows.

xAI also offers **Sign in with SuperGrok or X Premium+**. It uses xAI's device
authorization page and stores access and refresh tokens privately. Hotline
refreshes before expiry, serializes refresh across teammates, and retries a
rejected bearer once. Sign-out or revocation removes these tokens. A failed
subscription request never switches to API-key billing. The picker uses the
xAI catalogue; actual model access and usage limits depend on the signed-in
plan, and a refusal is shown on the turn. This follows xAI's documented
[subscription OAuth integration](https://x.ai/news/grok-kilocode).

Z.ai Standard uses `https://api.z.ai/api/paas/v4`; Z.ai Coding Plan uses
`https://api.z.ai/api/coding/paas/v4`. Each has its own key and model list so
a coding-plan request cannot accidentally use the standard billing endpoint.
Both use Rig's native Z.ai client, including streaming and tools. See the
[Z.ai quick start](https://docs.z.ai/guides/overview/quick-start) and
[Coding Plan guide](https://docs.z.ai/devpack/overview).

Ollama Local connects to an HTTP or HTTPS server URL (default
`http://localhost:11434`) without a key. Connection first reads `/api/tags`,
so custom installed model ids enter the picker unchanged, even when absent
from models.dev. Hotline reads that list itself rather than through Rig's
lister, which drops each model's `capabilities`: a speech model such as
`phonon` (`["speech"]`) or an embedding model is left out of the chat picker,
and a server too old to list capabilities offers every model. Ollama Cloud
is read the same way at `https://ollama.com` with its API key. Its discovered models replace the
bundled cloud list; a failed refresh keeps the last successful list. Both
connections offer Refresh in Settings → Providers. Pull local models with
Ollama itself; cloud models exposed by a local server after `ollama signin`
also work through the Local connection. Choose models that support tools
for Hotline Agent's workspace and teammate tools.

Custom servers use **Settings → Providers → OpenAI-compatible**. Give the
connection a name, enter its API base URL (including `/v1` when required),
choose Responses or Chat Completions, and enable API key authentication only
when the server requires it. Discover models or enter one exact model ID per
line, then save. Choose models that support tool calls. Discovery replaces the
form's list; a failed discovery preserves what you typed. It does not change
the saved list until you save. Use Edit connection to discover again.

| Connection recipe | Base URL | API | Authentication |
| --- | --- | --- | --- |
| Together AI | `https://api.together.ai/v1` | Chat Completions | Together API key |
| LM Studio | `http://localhost:1234/v1` | Responses | None by default; token if enabled in LM Studio |
| Meta Model API (Muse) | `https://api.meta.ai/v1` | Responses | Meta `MODEL_API_KEY` |

For Together, use an exact model ID from discovery or the Together model
catalogue, including its owner prefix. Together does not implement Responses;
see its [OpenAI compatibility guide](https://docs.together.ai/docs/inference/openai-compatibility).
For LM Studio, load a tool-capable model and start its API server before
connecting. See [supported endpoints](https://lmstudio.ai/docs/developer/openai-compat)
and [optional authentication](https://lmstudio.ai/docs/developer/core/authentication).

Multiple custom connections can offer the same model ID. Hotline groups them by
your connection names and stores each selection as `custom-<connection-id>/<model-id>`.
Editing preserves that identity; deleting the connection removes its key and
models. Leaving an existing key blank preserves it, but changing the URL
requires entering the key again or turning authentication off. Custom models
have no inferred context limits or effort controls; compatibility depends on
the server and model. As with other unverified providers, images returned by
tools go to the tape with a text placeholder sent to the model.

GitHub Copilot's picker uses the models its signed-in account lists,
including IDs absent from the bundled catalogue. Metadata is added when an
exact match exists. The list is fetched at sign-in (`GET {api}/models`,
read directly with Rig's stored token) and stored as `models.json` beside
the login, with each model's `supported_endpoints` in `endpoints.json`
beside it. A model the list offers on `/responses` and not on
`/chat/completions` (Grok and the newer OpenAI models) is driven over
`/responses` through Rig's OpenAI Responses client, with a transport that
re-reads the token Rig keeps fresh and signs each request the way Copilot's
own client does; every other model stays on Rig's Copilot route, which
sends the Codex family to `/responses` on its own. Tools on the
`/responses` route are sent strict, as on Rig's own Copilot Responses
route. A login with no `endpoints.json` yet, such as one made before
0.17.3, fetches the list on its first Copilot turn (at most 10 s, and a
failure is not retried for 5 minutes, the turn staying on Rig's route
meanwhile). A fetch that
fails leaves the login in place and no list, with a notice that Refresh
on the provider's own page under Settings → Providers retries. Refresh re-reads the list, which is
also how a login made before this file existed, or a model newly enabled
on the account, lands in the picker. Hotline does not POST
`/models/{id}/policy {state: "enabled"}` after login the way pi does, so
a model the account lists as policy-disabled is simply not offered.

Provider model discovery is also available through **Refresh** for OpenAI
API, Anthropic API, OpenRouter, Gemini, Groq, DeepSeek, Mistral, xAI and
ChatGPT. It uses the configured provider's Rig client where Rig has a
lister. Rig lists neither xAI nor ChatGPT, so Hotline reads those itself,
and it reads OpenRouter's `/models` itself because Rig's lister drops
`architecture.output_modalities`, the only field that tells its image models
from its chat ones. xAI's list comes from `/v1/language-models`, with the
key or the Grok subscription's refreshed bearer.

Every listed model, from every provider and from a custom server, gets
exactly one kind (`models::kind`), and the chat picker keeps only chat
models. The kind is what the provider's own listing says: Ollama's
`capabilities` (`speech`, `embedding`, `image`, else `completion` is chat),
OpenRouter's and xAI's output modalities (text alone is chat; a picture,
video or speech without text is that kind; text beside a picture decides
nothing, since OpenRouter's own router lists both), or an OpenAI-shaped
`type` (`embedding`, `image` and the rest; Mistral's `base` decides
nothing). Failing that, the snapshot's `kinds` for that provider and id (so
OpenAI's `gpt-image-1` and Groq's `whisper-large-v3` leave the chat picker
though their listings say nothing), and failing that chat, as before, so
no model nobody describes disappears. A list cached before this rule keeps
its models until the next Refresh. The Images, Voice and Transcription
pickers read their own lists, of their own kind (see
[voice.md](voice.md#what-the-picker-offers)).
ChatGPT's comes from the endpoint the Codex CLI reads,
`https://chatgpt.com/backend-api/codex/models`, and keeps only the models
Codex shows. That backend leaves out models newer than the `client_version`
it is sent. The version is `CLIENT_VERSION` in `providers/chatgpt.rs`, so
raise it when a new ChatGPT model is missing after a refresh. Supported
connections also refresh
when added in Settings; failure leaves the saved connection available for a
later retry. A discovered ID does not need to wait
for the next models.dev snapshot or Hotline release. Listed models can still
have account or capability restrictions; the provider decides whether a
request is allowed. A failed refresh preserves the last successful list.

Use **A model by ID** on a connected provider's page to add an exact ID
when discovery is unavailable or incomplete. Add and Remove save immediately;
these entries survive refreshes and app upgrades. The model uses that
connection's existing credentials and endpoint. Copilot manual IDs must also
appear in the account list; use Refresh first. Custom connections edit their
model IDs in Edit connection. No advanced metadata form is required.

Hotline matches IDs against its bundled models.dev snapshot for effort options,
limits, capabilities, and pricing. Provider-reported names and limits take
precedence where available, and so do effort levels: a ChatGPT sign-in's
listing names each model's levels, which the pickers offer and the requests
send for that sign-in, kept with the listing so a restart has them before the
next refresh. A teammate with no effort stored still starts at `high` where
offered, not at the provider's own default. The same listing names each
model's speed tiers (`service_tiers`), kept beside its levels: a model with
Fast alone shows the menu's Fast switch, one with Ultrafast too a choice of
Standard, Fast and Ultrafast, and one with neither no row. That is the
rule for every agent's Fast row, at rest and running: more than one speed
beyond Standard is the choice, Fast alone the switch. At rest each model
the menu lists carries the row its session would offer (`speeds`, beside
`fast`, which a client that knows only the switch reads), so a teammate at
rest is shown the same row. A Codex teammate's models list Fast alone:
Codex's ACP adapter (codex-acp 1.12.0) offers only an on/off `fast-mode`
and sends every turn's tier as Fast or Standard, so Ultrafast, which
Codex's `model/list` names for some models, is a speed it cannot be told
and is not shown (`adapter_speeds` in
`crates/hotline-core/src/driver/acp/plan/codex_server.rs` says where).
The row's ids are the desk's own, `off`, `on` and
`ultrafast`, as a harness's Fast switch says them, so a client that knows
only an on/off switch turns Fast on and off (it shows Ultrafast as off).
The choice is the teammate's (`configChoices.fast`, `on` or `ultrafast`),
and each request carries it as the Codex CLI sends it: the body's
`service_tier` (`priority` for Fast, `ultrafast`) and the
`x-codex-routing-hint` header. Standard sends neither. A kept tier the model
or the account's listing no longer gives is not sent, and the row stands at
Standard. Missing metadata stays unspecified, with a notice
when the model has no catalogue match. Unknown Anthropic models receive a
conservative 4,096-token request ceiling because that API requires one; this
is a request default, not a claim about the model's maximum output. Hotline does not infer tool support from the fact
that a model appears in a provider list. Refresh and manual additions do not
switch a teammate's selected model or replace its saved model filter.

A turn keeps the teammate's explicit model, otherwise the room's
`defaultModelId`, otherwise `lastModelId`. A saved choice survives a refresh
or filter that no longer lists it; an unavailable model reports an error
rather than silently routing to another model. Only a teammate without a
preference takes the first available model. An ACP teammate's `modelId` is
instead what its last session reported, written when a session starts or
its model changes, so the band names a model before the child is up; one
that has never run shows its harness's name where the model will be. A turn never
starts a login: missing or unrefreshable tokens fail with a sentence
asking for sign-in. No credential, no session: start is refused with a
sentence pointing at Settings → Agents. This agent does not offer modes.

A model that lists efforts offers an Effort picker. The value lives on
the persona as `effortId` and is sent on every request through Rig's
`additional_params`. A model switch made through `session.set_model` lands
on an effort the wire chooses (the teammate's or the desk's last for that
model, else the current one where offered, else one step down, never up;
see `docs/wire.md`) and sets it after the model. A switch the driver makes
on its own keeps the effort only if the new model lists it; otherwise it
clears. Which clients carry an effort, and what is sent:

| client | body |
| --- | --- |
| Anthropic | `{"thinking": {"type": "adaptive"}, "output_config": {"effort": e}}` |
| Ollama (catalogued effort levels) | `{"think": e}` |
| OpenAI, ChatGPT, OpenRouter, xAI | `{"reasoning": {"effort": e}}` |
| Copilot (Responses: a `codex` model, or one the account offers only on `/responses`) | `{"reasoning": {"effort": e}}` |
| Copilot (chat completions) | `{"reasoning_effort": e}` |
| Gemini | `{"generationConfig": {"thinkingConfig": {"thinkingLevel": e}}}` for `minimal\|low\|medium\|high` |
| Groq, DeepSeek, Mistral, Z.ai Standard and Coding Plan | `{"reasoning_effort": e}` |

## An ACP child

An ACP teammate (`driver/acp.rs`) is another process. Selecting it trusts
that harness's tools, configuration, and permission policy. Hotline holds no
credentials for it — these agents sign themselves in — and does not apply
its shell sandbox to the harness's own tools. Its turns are billed to the
harness's own account, so they are not counted against the Chat budget.

For ACP teammates, Settings → Reach shows the harness's advertised runtime
mode and labels it **Externally managed**. The chat header shows only model
and reasoning effort when the harness advertises them. Other ACP settings
are hidden. Hotline sends the actual mode and configuration ids supplied by
the harness; it does not invent a shared set of permission levels. Without
an advertised runtime selector, Reach reports that it is unavailable.
Harness notifications refresh these controls even between turns, including
removing choices the harness withdraws. These updates change the live
session view without adding messages to the conversation.

ACP file callbacks are different: Hotline performs those reads and writes.
They use the workspace directory handle, reject outside paths and symlink
escapes, and carry the session's revocable authority. They stay confined
even if an older ACP teammate has `reach: "machine"` saved, because there
is no longer a Hotline reach toggle for that harness. An ACP runtime mode
does not widen these callbacks. The preamble distinguishes the two
boundaries.

ACP has no system-prompt parameter, so the two things Hotline must say arrive
elsewhere:

- **Who the teammate is** is written to `AGENTS.md` in the working directory
  before the child is started. Only a file that *opens* with
  `<!-- managed by Hotline -->` is replaced; a hand-written `AGENTS.md` in a
  real repository is left alone, including one that merely mentions the
  marker. Materialization uses the same workspace boundary; an `AGENTS.md`
  symlink cannot redirect a Hotline write outside it.

Skills reach both drivers the same way. At every session start Hotline writes
the built-in skills and the offered skills the teammate's `skillPolicy`
grants — the gateway's, and the person's own from `~/.agents/skills` that are
switched on — into `.agents/skills/<name>/` in the working directory, each
entry carrying a `.managed-by-hotline` file. Only an entry with that file is ever
replaced or removed, so a skill the person or the teammate put there stays,
and shadows a grant of the same name; a revoked grant's entry is removed at
the next start. The desk writes them through directory handles opened on the
workspace, as it writes `AGENTS.md`, so a link the teammate plants cannot lead
a write outside it: a `.agents`, `.agents/skills` or wanted entry that is a
symlink refuses the start rather than following it, and one swapped for a
link after it was checked leads nowhere outside (on Unix it is refused too:
the folder opened must be the one checked); each file is written to a new temporary file
renamed over its name, which replaces a linked `SKILL.md` or marker instead of
writing through it; an entry counts as Hotline's only when its marker is a
plain file, so a linked marker leaves the entry alone; and removing an entry
removes the links in it without following them. The folder a granted skill
is copied from is read the same way, through one handle: a link in it is
skipped, and an entry swapped for a link while the copy runs refuses the copy
rather than being read. The computer's
`hotline-computer` guide is written the same way. Changing `skillPolicy`
reattaches the
session, like `mcpPolicy`, so the preamble's index matches the folder.

That one channel is enough was checked against real harnesses (the ACP
harness test in `crates/hotline-core/tests/desk.rs`, run with `HOTLINE_HARNESS_ACP`
set to each backend on 2026-09-16): a gateway skill whose body alone holds a
sentinel word is granted, the child is asked for the word with nothing in the
prompt naming the folder, and it answers. Codex scans `.agents/skills` on its
own — its adapter says so, warning about its skills context budget — and
Claude Code and Cursor reached the file through the index in the preamble
block that rides ahead of the first turn (Claude Code's own skills folder is
`.claude/skills`, which Hotline does not write). No harness needed a line in
`AGENTS.md`, so none is written. Gemini CLI could not be tried: its client for
individuals is retired. The same run has each child write a skill of its own,
which `skills.list` reports under the workspace source with the description
the child gave it.
- **What kind of room this is** — the preamble (identity, standing, the
  house style, the wake block) — rides as a content block ahead of the first
  prompt on this connection. It is not written to the tape: Hotline explaining
  itself to an agent is machinery, not conversation. A second prompt on the
  same connection does not hear it. A restarted backend hears it again,
  unless it reopened a session that already holds this briefing and is a
  backend whose compaction Hotline sees (`driver/acp/briefing.rs`): Claude
  Code and Codex, and any agent seen sending ACP's `compaction_update` in
  this process. A compaction summarises the briefing away, so one that
  completes, said by either signal (`driver/acp/compaction.rs`), has the
  next prompt carry the briefing's standing part again; one that fails or is
  cancelled dropped nothing. The rule is that a compacted agent may get one
  extra briefing, never a missing one. So a completion still counts, once,
  after the desk stopped waiting on the compaction (Stop, the silence that
  closes its row, a newer compaction); a status ACP does not name yet that
  reads as success ("succeeded", "done", "finished") counts as completed;
  and a prompt sent while a compaction runs, which the adapter queues behind
  it and so is the first thing the compacted context hears, carries the
  standing part itself, and that compaction's completion then asks for
  nothing more. If that compaction fails instead, the agent heard the
  briefing twice. An agent that answers such a prompt while its compaction
  still runs did not queue it, so the completion asks for the standing part
  again as any other does. Stop cancels such a prompt, so a compaction completed
  after Stop briefs the next prompt again.

### Starting an ACP child

The child is spawned in a process group of its own on Unix, and in a job
object on Windows, so killing it reaches the real agent behind a wrapper
(`npx` starting node, `uvx` starting python, a `mise` shim) rather than
orphaning it. Spawning it, `initialize` and opening the session
(`session/new`, `session/load` or `session/resume`) run under one bound
(`Bounds` in `driver/acp.rs`):

- **60 seconds** for a launch that has answered on this machine before. Its
  package is already in npx's or uvx's cache, and a real start answers in
  seconds.
- **5 minutes** for a launch that never has, because npx or uvx may be
  downloading the package, which is as silent on stdout as a hang. Which
  launches have answered is `cache/acp-started.json` in the data directory,
  keyed by the command line, so a new adapter version is a new launch. A
  launch that runs out the short bound is taken off that list, because its
  package may have been evicted from the cache and its next start should get
  the long bound.

A start that runs out its bound kills the process group and comes up failed:
the teammate's state is `error`, and its conversation gets an error card,
"Agent did not start", whose details name the agent, the bound and the command
as it can be pasted into a terminal ("Claude Code didn't start within 60 s
(/…/npx -y @agentclientprotocol/claude-agent-acp@0.88.0). Check that the
command runs in a terminal."), with the last lines of its stderr. This is the
same path an expired harness sign-in takes. A message sent to that teammate is
written to its tape at once, and its turn starts the agent again; if that
start runs out too, the turn fails with the same card.

A harness that answers that the chosen model needs a newer version of it
(Codex's "requires a newer version of Codex") fails the turn with kind
`harness_outdated`, and the card names the harness and the version it gave
at `initialize` ("Codex 1.12.0 is too old for this model") and says to update
it or switch model.

A slow or stalled start holds up only that teammate. Starts are behind each
teammate's own gate, and on the wire every command that names a teammate is
answered on that teammate's own lane of the socket
([wire](wire.md)), so the other teammates' commands, Settings and
the computer's status are answered meanwhile.

The child dies with the driver: dropping it kills the process group. Quitting
the app (and the updater's restart) ends the process without dropping
anything, so the exit path calls `acp::end_every_agent`, which kills every
group this process started and has not yet killed, including one still
starting. `hotline serve` calls it when it stops. On Windows the job objects
close with the process and take their trees with them.

### Steering an ACP turn

Hotline chooses the input method once at initialization. The same decision
sets `capabilities.activeInput` and opens the running turn to follow-ups.
The room gets the stream after the primary prompt is on the wire and input
is ready, even when the first tool has no output.

- An advertised `_meta.steering.supported` takes precedence. Claude Agent
  and Codex receive `_session/steering` with `idleBehavior: "promptRequired"`.
  An idle refusal leaves the line with Hotline. If the agent starts a
  detached turn anyway (`startedNewTurn`), Hotline cancels it and submits
  the line as a regular prompt. Only this method takes housekeeping notes.
- [Native Antigravity](https://antigravity.google/docs/ide/extensions/acp/#work-with-the-agent)
  (Antigravity ACP Server 1.x from 1.5.27) takes another `session/prompt`
  on the same session, including the original file links. It can hold
  several replies open. They share one transcript, one set of permission
  cards and one turn end. It answers the previous prompt when it accepts a correction.
  Input stays open until the last prompt ends or the person presses Stop.
- Unified Grok Build 2.x from 2.0.15 with xAI metadata and close and resume
  support takes text through `_x.ai/interject`. Its `queued` receipt means
  Grok owns the message. Files stay with their text for the next turn.
  On Stop after an interjection, Hotline closes the session and resumes it
  on the next prompt. Sending ordinary cancel first can let the queued text
  start work after Stop. Unsteered turns still use ordinary cancel.
- Other adapters, including Muse Code 1.5.1, keep lines in Hotline's queue.

The final response wins a race with a line waiting for admission or
compaction. A definite rejection returns the unsent tail in order. If
Antigravity already received a newer correction, Hotline warns instead
of replaying a rejected older one over it. A model refusal counts as a
delivered prompt. A missing method disables steering on that connection.
An ambiguous receipt or an acknowledgment missing for 30 seconds gives
a warning and no automatic retry. This bound never applies to the duration
of an Antigravity prompt. Stop discards outstanding input.

The [steering review](plans/steering-before-beta-9.md) records the adapter
checks and remaining release tests.

Hotline's own tools cannot be a function call into another process. The
same handler Hotline Agent calls directly is served over streamable HTTP on a
loopback port (`mcp/server.rs`), behind a bearer token only that child is
given, at a path of `/mcp`. The port is the operating system's choice and
the token is fresh per session. The server is named `hotline` in `session/new`,
with the token as an `Authorization` header. Every tool it lists carries
`_meta["antigravity/alwaysLoad"]: true`: `agy acp` 1.5.26 and later otherwise
show the model a client's tools by name only, behind `call_mcp_tool`. The ledger is published before
that `session/new` is sent, because a child that lists Hotline's tools during
the handshake promotes rows that have to exist by then — a ledger written
afterwards would overwrite what was watched with "declared". A session the
child opens there never ends for being idle: rmcp's default would end it after
five minutes without a request, and a child that waited that long on a
permission card would find every Hotline tool gone, as "session not found",
for the rest of its life. Dropping the driver stops the endpoint, ends every
session on it, and kills the child — its whole process group on Unix, so a
wrapper like `npx` cannot leave the real agent behind.

Granted third-party servers are named in the same `session/new` (stdio
command, or HTTP URL). Hotline does not connect them for a child; the child
connects them itself. An authenticated HTTP server is represented by the
per-session loopback proxy described above, whether its credential is an
OAuth token or a pasted one. OAuth servers that are not signed in and token
servers with no saved token are absent with a sentence saying why, and are
never labelled connected.

Hotline draws permission cards, but it does not decide whether the agent sends
the requests. One request it answers itself: Antigravity on `agy acp` asks
before each call of a client's MCP tool, where its packaged server never did,
and a request to run one of Hotline's own tools is answered with the
server's single approval and raises no card. It must be of the kind agy gives
an MCP call (`other`, never a command), titled `Run mcp_hotline_<tool>`, with
input that fits that tool's own schema. agy ignores `trust` and
`alwaysAllow` on a server the client declares, and a person's own agy config
can hold a server named `hotline` that then takes the name, so each call let
through is checked against the desk's endpoint when its step ends: done with
no call answered there stops this for the session, with one warning on the
tape ("Desk tools now need approval"), and every later request is a card. A
call titled `Run mcp_hotline_<rest>` whose rest is no desk tool (the desk's
server renamed, or a person's `hotline_post`) stops it the same way on sight.
Any other request, and one that offers only a standing approval, is a card.
No tool source can be named `hotline` or `hotline_…` (lowercased, every
character but letters and digits as `_`): it is refused as "Name reserved for Hotline". A session on
the person's own `agy` that starts with agy's gateway, proxy, certificate or
safety variables set writes one notice naming them.
A Grok Build teammate not in Always approve whose CLI is set to approve everything by itself gets one warning on its tape, "Grok Build
skips permission cards", at its first start while that stays so
(`driver/acp/grok_settings.rs`). For `grok` the settings are read as TOML,
as Grok layers them: `[ui] permission_mode = "always-approve"` (or
`"bypassPermissions"`, or the older `[ui] yolo = true`) in
`/etc/grok/managed_config.toml`, the Grok home's `managed_config.toml`, then
its `config.toml`, the last one that sets it winning; a `requirements.toml`
(the Grok home's or `/etc/grok`'s) with `[ui] disable_bypass_permissions_mode
= true` turns it off. For the legacy Cursor CLI it is `approvalMode`
`unrestricted` in `~/.cursor/cli-config.json`. Who was told is one empty file
per teammate under `grok-build/told-approves/` in the data directory, made
with create-new so two starts at once say it once; when the setting is off
again the file is removed, so turning it back on is said again. A teammate
the person put in Always approve is not told what it chose. Other backends:
Hotline does not guess.

### Grok Build

Cursor's agent CLI and xAI's Grok CLI merged into one, Grok Build 2.0, in
December 2026. Hotline has one agent for it, `grok-build`; `cursor` is an
alias of it (`driver/acp/grok_build.rs`): a teammate, a draft or a
`session.set_backend` naming `cursor` lands on `grok-build`, and the ACP
registry's own `cursor` entry is never listed. Which program runs it is read
off the machine, by what each says to `--version`, in this order:

1. `grok` that is 2.x (`grok 2.0.15 (…) [unified]`): `grok agent stdio`.
2. `cursor-agent` that has switched to 2.x: `cursor-agent agent stdio`.
3. The legacy Grok CLI (`grok` 1.x): `grok agent stdio`, as before.
4. The legacy Cursor CLI (`cursor-agent`, a dated version): `cursor-agent acp`.

With both legacy CLIs installed, each teammate keeps its own: a teammate the
migration moved from `cursor` (an empty file under `grok-build/from-cursor/`
in the data directory) runs `cursor-agent`, every other one runs `grok`, so
no teammate meets another sign-in or approval file. With none of them the
row is unavailable, naming `grok`. A legacy CLI keeps working, and the
Updates screen offers Grok Build 2.0 as a switch, not an update (another
program and sign-in), run by the CLI's own command only when the person
presses Switch (`grok update --channel unified`, `cursor-agent update
--channel grok`). `--version` runs in its own process group, with a 5 s
bound and a 4 KB read; a CLI that hangs is killed with its group.

Grok Build offers Always approve (mode id `run-everything`, the id Cursor's
Run Everything had) beside the modes its session lists, and Ask first when it
lists none. Always approve is a launch, not a session mode: the CLI is
started with `--always-approve` (`--force` for the legacy Cursor CLI) and,
for `grok`, `session/new`, `session/load` and `session/resume` carry
`_meta.yoloMode: true`. The mode shown and the process agree: a mode the CLI
reports passes the same check as a stored one (`modes::current`), and
picking any mode other than Always approve while the process was launched
with the flag starts it again without it (`modes::relaunch_for`), as does
moving into Always approve. A session that fails to open starts again in the
teammate's stored mode, or a reported one only when it is listed and is not
a launch mode (`modes::after_failure`). When Grok's `requirements.toml` bars
the mode, picking it is refused with "Blocked by Grok Build settings", and a
teammate already in it starts without the flag: its stored mode is cleared,
and its conversation says once "Always approve is blocked by Grok Build
settings".

What Grok keeps asking under `--always-approve` (its `ask`/`deny` rules and
hooks, plan approvals, questions to the person) is a card, as for any
teammate. Each such request is logged by its shape only (tool kind, option
kinds and count, the title's length, never the command line), to learn what
still arrives (`translate.rs` `request_shape`). Every other rule of the desk
(the folder wall, sign-in requests, a teammate's reach) stands as it was.

The room file's migration `backend-id-grok-build` (`hotline-store`
`Log::migrate_grok_build`) moves every teammate on `cursor`, and a desk
default of `cursor`, to `grok-build`, once. Model, effort, mode and other
choices ride along to be tried on Grok Build; one it does not offer falls to
the agent's own. The teammate's first Grok Build session says one quiet line
for each: "Moved to Grok Build, in Always approve." when it was in Run
Everything, "Model set to default", "Effort set to default" (an empty file
per teammate under `grok-build/untold-move/` in the data directory, removed
when said). Cursor's session checkpoints stay under `cursor`, where nothing reads
them: the first Grok Build session is a new one. Tapes keep the agent each
chapter ran on.

## The computer

A teammate can have a computer: a containerized Linux desktop it drives
through MCP tools. The container is the machine; the agent is the operator.
`persona.computer.enabled` is the switch. The image is
`persona.computer.image`, else the room setting `computerImage`, else the
pin `ghcr.io/1broseidon/hotline-computer:<COMPUTER_VERSION>` in
`crates/hotline-core/src/computer.rs`. The computer is **not** part of
`mcpPolicy`: a teammate that asked for a machine gets it even on a policy
of none.

Wake is on start. `start_now`, when the computer is enabled, calls
`ensure_running` before the grant and appends
`McpServer { id: "computer", name: "Computer", transport: Http { url, auth: Bearer } }`
to the granted list. A failure to ensure is a start failure with the
runtime's sentence — `"No container runtime was found; install Docker or
Podman."` and the like — not a silent absence. Pulling an image that is
not present writes one notice on the tape: `"Pulling the computer image …"`.

Both kinds of agent get the same grant. Hotline Agent connects the HTTP
endpoint in-process with the bearer token. An ACP child is named the
server in `session/new` with `Authorization: Bearer <token>`. The ledger
row for its tools follows the normal MCP path, origin `computer`.

The token is generated once per container and never stored in room settings.
After Hotline restarts, runtime inspection recovers the token from the existing
container's environment so its jobs and viewer remain available. A container
without a recoverable token is recreated.

The container's limits are the teammate's: `persona.computer.memory` is the
runtime's own spelling of a size (`"8g"`, `"512m"`; absent is `4g`) and
`persona.computer.pids` is the process limit, threads included (absent is
1024, zero is unlimited). A teammate that compiles asks for more of both,
because a parallel build spawns more threads than the default allows and a
linker wants more memory than a browser does. A size that is not digits
and one unit letter is a start failure, not a guess.

Four mounts are Hotline's. The room's cwd is bound at `/home/agent/workspace`,
the person's folder. A named volume `hotline-home-<persona id>` is bound at
`/home/agent`, the teammate's home: the environments it prepared for a
workspace, its jobs and their output, its shell history and its browser
profile outlive the container the hibernate cycle removes, so a woken
computer picks up where the last one stopped. The image keeps nothing of
its own in the home, so an empty volume is what a fresh container would
have had. A named volume `hotline-src-<persona id>` is bound at
`/home/agent/src`, the teammate's own scratch: a checkout or a build it
starts there outlives the container too. `computer.remove` leaves every
volume; only the runtime's own volume commands delete them. A named volume
`hotline-nix-glibc` is bound at `/nix`, one Nix store
shared by every teammate. The image ships single-user Nix with a seeded
store, so an empty volume is populated on first use and a `nix develop`
against a flake is a download the first time and a cache hit after, for
every teammate. The glibc image uses a new volume name so an old Alpine store cannot supply an unwritable layout; the old volume remains untouched. Store paths are immutable, so sharing is safe; the one
hazard is `nix-collect-garbage` from inside a container, which cannot see
the processes of another. Apple `container` gets no named volume; its
rw layer is what it has.

`persona.computer.mounts` binds host folders the teammate needs besides
the workspace, so a checkout it has to test is reachable without a clone
through a remote it cannot sign in to. Each is `{ host, path, readonly }`:
an absolute host path (`~` expands) that must be a folder that exists,
because a runtime creates a missing one as root; an absolute container
path that may not equal, contain, or sit inside `/home/agent/workspace`,
`/home/agent/src`, `/home/agent/folders` or `/nix` (a path inside `/home/agent` is fine, one that
covers it is not); and `readonly`, which defaults to false in the JSON and to true in the window,
where a teammate tests a checkout rather than edits it in place.

The teammate's granted `folders` are bound too, whatever its reach, each at
`/home/agent/folders/<its name>` (made path-safe, numbered when two share a
name), `:ro` unless the grant is `writable`; one gone from the host is left
out. The container is created with `HOTLINE_FOLDERS` naming those binds, and
a start that finds a container made with other folders removes it and makes
it again, so a folder taken away is never still mounted. The received folder
Hotline grants a teammate is not bound
([Files between teammates](#files-between-teammates)).

In the window, Settings › Computers writes `computerRuntime` (blank is
automatic) and `computerImage`; the teammate's pane writes
`persona.computer` and shows `computer.status` as the Desktop row under
the Computer switch. That row opens to the image, memory and process
fields (blank is absent on the wire, so the default), the mounts with a
form that adds one read-only unless unticked, and Stop or Remove, which
call `computer.stop` and `computer.remove`. Every edit spreads the rest
of `persona.computer`, so no field drops another. Opening the desktop is
the conversation band's Screen key while the status says running. A
`computer_frame` on the tape is drawn as a thumbnail card.

Hotline Agent writes that frame immediately after a `computer__*` tool's
completed event, from the image the tool returned — the same picture the
model was given as Rig image content — and the tool card itself keeps a
one-line placeholder so it still has text. The desk keeps that image as a
file beside the conversation and the frame's `dataUrl` is a thumbnail of it,
with `whole` naming the file, which the viewer reads with `file.read`; a
capture it cannot keep is the frame's `dataUrl` itself, a
`data:<mime>;base64,…`, as every frame's was before 0.53.
Only a provider that takes a picture inside a tool result is given one
(Anthropic, OpenAI); OpenRouter refuses such a message outright, so on any
other provider the model reads the placeholder line and the frame still
lands on the tape.
An ACP child can carry the image as a `ContentBlock::Image` on
`session/update`; Hotline writes a frame when that call's title or kind uses
the `computer__` prefix, and does not guess if the child titled the call
something else.

Idle uses the room's existing sweep, not a second clock. When a session
stops, last activity is stamped; thirty minutes later (`COMPUTER_IDLE_STOP`)
the container is `stop`ped (the rw layer survives). Seven days
(`COMPUTER_HIBERNATE`) and the sweep `rm`s it. A teammate whose computer is
off is never in use, however its session runs: the sweep stops its container
at once, a backstop for the stop the change itself makes before it is
answered (see Reattaching).

## Permissions

Only a child asks. A request becomes a `permission` event on the tape, id
`perm:<requestId>`, and the agent waits. `session.answer_permission` asks
the driver first — it is the only thing that knows whether anything is still
behind that request — and only then supersedes the card, so the transcript
never shows a decision the agent never heard. A stale card (the turn ended,
the session stopped, nobody answered in time, or somebody else answered
first) is refused: `"That request is no longer waiting for an answer."` So
is a card the tape already shows settled, before the driver is asked: work
the agent took up by itself can end, and expire its cards, while the agent
is still asking, and an answer that names such a card afterwards (a phone's
notification, a window that had not caught up) must not become a decision.

A card that is still live after a restart is a button nobody is behind. On
startup every unanswered card is superseded with `decision: "expired"` and
the tape compacted. For an ACP child the cards are settled the moment the
agent answers the turn, before the transcript has caught up: a permission
answered in between would be a decision written down for an agent that had
already stopped listening. `session.cancel` settles first for the same
reason. When the turn's updates have all been recorded, any card still
claiming to be live is expired on the tape, and a session that stops is the
same fact.

A person who does not answer within ten minutes (`Bounds::permission`) is
the same fact, and it is settled then, not at the turn's end, because the
agent goes on with its turn: a card left up would read as live, and keep
the thread waiting on the person, for as long as that turn ran. The driver
closes the request to answers first, so an answer that arrives from then on
finds nothing behind the card and is refused; it tells the session, which
supersedes the card with `decision: "expired"` and `decidedOptionName:
"Expired unanswered"`; and it tells the agent the request was cancelled. An
answer and the wait running out in the same instant end one way: whichever
reached the request first, and the agent and the tape are told the same one.
An answer names a request by the id its card carries, fresh for every
request, so one that is refused is applied to no other.

A turn's end takes down only the cards that turn raised. A helper works on
past the turn that started it, so the card it raises (`live::Asker`: the
request names the helper's own session, or a call a helper made) is no
turn's, and neither is one the agent raises with no prompt out. Such a card
is written straight onto the thread (`Driver::subscribe_asides`), pushed to
the phone like any other, and stays through the turn's end and the person's
next message, even one after a long quiet. It ends when it is answered, when its ten minutes run out, when
the helper ends, when the agent withdraws the request (`$/cancel_request`),
and with a Stop, a message that interrupts the turn, or the session, and each
but the answer writes it as expired. What the agent asks once it has answered
its prompt is asked between turns, though the turn is still being closed.
While one is up the agent is not let go for being idle: a chapter is not
closed under it, a work thread does not park, and a job keeps the agent past
its firing. A run or a pair thread has nobody to show it to: there a helper's
request is the turn's, and one made with no turn out is refused at once.

## Asking the person

`request_human` is one of Hotline's own tools, on both agent kinds. The agent
says what it cannot do — credentials, a tap, a CAPTCHA, a question only
the person can answer. A `human_action` event lands on the tape, id
`human:<actionId>`, status `pending`, and a phone is pushed.

From a teammate's own session the call **returns at once** ("Asked. …") and
the card carries `delivers: true`. Nothing is parked on it, so the turn goes
on, and neither a cancelled turn, a stopped session nor a restart expires
it: the orphan fold leaves a card that delivers alone. `human.answer` reads
it off the tape, supersedes it with the outcome and the note, and hands the
teammate a `delivery` with `cause: {kind: "answer", actionId, status,
about}` and the note as its `text`, behind the turn in flight or on a turn
of its own. The agent hears "The person answered yes to your request (…) (marked it done)." or
"The person answered no to your request (…) (declined it).", then the note fenced, word for word,
so a yes/no question tapped without a note still says which.
One lock settles a card once, however many answers race for it.

A card that delivers lives two hours (`ASK_HOURS`) unless the teammate
passes `wait_hours`, clamped to 1–24 (`ASK_MAX_HOURS`), for an ask that
really waits for the person to come back. The card carries the moment it
goes as `expiresAt`, so a restart keeps the teammate's choice; a card from
before that field lives the default from its `ts`. Past it, the room's sweep
expires the card and the teammate is told once, the same way as an answer.
Two hours, not a day, because a card a teammate has stopped needing keeps
the conversation reading "needs you" on every desk and phone.

The call's answer names the card's id, and `withdraw_request {id}` takes
the card back when the teammate no longer needs it. It looks the id up
among the caller's own cards only, so a teammate can withdraw nothing but its
own; the card is superseded as `withdrawn` under the same lock as an answer,
and nothing is delivered back. A card a handoff's running turn raised loses
its gate on the handoff, so the turn's end returns the result; once the turn
has ended to wait on the card, only an answer carries the work on, and the
withdrawal is refused.

No tool waits on a card: every caller, a turn answering a colleague
included, has a conversation of its own for the answer to come back into.

A teammate with a computer is told in its preamble that the person can see
that desktop and take it over, and to get the page that needs them on
screen before asking. The window's card for a pending `human_action` opens
the desktop's viewer in a Hotline window of its own (`computer-<personaId>`,
the page the computer serves at `viewer`); the agent is inside the
waiting tool call the whole time, so the person and the agent never drive
the desktop at once, and what the person types goes to the desktop, never
through the agent or the tape. Done hands the desktop back. The card
shows Open the screen only while `computer.status` says running, which the
conversation asks every five seconds while the teammate has a computer and
a session; the band shows Screen on the same condition. Outside the desk
(a browser tab) the viewer opens as a link instead.

## Sending the person a file

`send_file` is one of Hotline's own tools, on both agent kinds
(`session/files.rs`). The teammate names where the file is and says a
caption, and the file arrives as its message: an `agent` event whose `text`
is the caption, possibly empty, carrying the file in `attachments`. The
person is told the way they are told of any reply — it counts as unread,
and a phone is pushed the caption and the file's name.

Where the file comes from:

- **`workspace`** — a path the teammate's own read tools can open, through
  the same `Workspace` and the same session lease: its working directory,
  its `tool-output` overflow, or anywhere under whole-machine reach. What
  its reach refuses to `read`, `send_file` refuses to send.
- **`computer`** — a path on its own computer, relative ones starting at
  `/home/agent`, fetched over the computer's bearer download door. The
  computer hands over nothing outside its home.
- **`screen`** — its computer's screen now, one window of it, or one
  region, as the computer's `capture` tool takes it.

A computer too old for either — before 0.7 for a file, whose download door
took its token only in the address or did not exist, and before 0.10 for
the screen, whose `capture` had no `image` mode — is said as the pane's
Update rather than as the error it answered.

The desk keeps its own copy under `files/<teammate>/<message id>/` in the
data directory, so the conversation still holds the file after the
workspace changes or the computer is removed. A picture — PNG, JPEG, GIF or
WebP, known by its bytes — is prepared by the same policy as a picture the
person attaches (`images.rs`): upright, flattened, at most 2000 px and a
JPEG of at most 1 MiB, with its width and height on the attachment. A
picture that policy cannot make is sent as the file it is, and the
teammate is told why. Anything else is kept byte for byte, up to 25 MB; a
larger file is refused in a sentence that names the cap. No kind of file
is refused for what it is, because the desk never opens one on its own: a
picture, a PDF, a web page, or a Word, Excel or PowerPoint file opens in
the system's own app when the person presses it, and only when its name
and its contents agree — the system picks the program by the name, so a
PDF is always kept under a `.pdf` name, a script that starts like a PDF is
never handed over as one, a `.html` or `.htm` page must be text by the rule
below, and a `.docx`, `.xlsx` or `.pptx` must be a ZIP whose entries are
that kind's (`sent/office.rs` reads their names and extracts nothing; the
macro-enabled kinds never open). A web page goes to the default browser
and is never drawn in the window, since a scripted page in a frame of the
window can send data out; in the browser it runs apart from Hotline, as
any page the person saves and opens does. Other text, told by its first 8 KB
being UTF-8 without a NUL whatever its name says, opens in the window's
viewer: Markdown as a document and a CSV or TSV as a table, each with its
source a press away, until it passes 2 MB, the table 5,000 rows, or a byte
that is not UTF-8, when it reads as text a page at a time like any other
text; anything else has no Open. A file's `mimeType` says which: the desk
gives the PDF and Office types only by contents, and a `text/` type only
to text. A desk before 0.50 typed a file by its name alone, so the window
also opens as text a source or config file it kept under a type that is
not text (`.ts`, `.go`, `Dockerfile` and the like). Any file can be saved
where the person picks, or shown in its folder.
`attachments[].origin` says where the file came from, in words.

Every file is posted through the chat's one door (`Room::post`), whatever
thread sent it, so the chat holds everything the teammate gave the person,
wherever it was working. One sent from a work thread, a pair, or the DM's
turn on a call is stamped `from` that thread, and the thread keeps a notice
naming it; one from a call the person is on pushes nothing, as a post from
it never does. `generate_image` posts the same way.

A job's file is stamped with the job and `from` its thread, and it is the
turn's one post under `post_to_chat`'s gate, so a second file or a
`post_to_chat` after it in the same turn is refused. A file or image is
refused before it is fetched or drawn once the job's turn has posted. A
subagent run is refused `send_file` and `generate_image` as it is
`post_to_chat`: it reports to the teammate that launched it.

The model remembers a sent file by name: the conversation a driver is
seeded with, a chapter's handoff note and the search index read a message
as its words followed by `[file: <name>]` for each file it carries. The
roster's preview of a file sent without a caption is its name.

A client reads the file with `file.read`, by the message's id, a part of at
most 512 KiB at a time; the phone seat may too. Kept copies follow the tape:
nothing deletes them while the conversation they belong to is kept.

## Teammate collaboration

`send` is authority to ask another teammate to use its own workspace and
enabled tools, so the room checks collaboration before an item lands in the
recipient's inbox ([The inbox](#the-inbox)). The person is asked when the
request goes up in access, or to a teammate on another agent, from a caller
without the whole machine (`consent::asks_the_person`): the recipient has
the whole machine (a Hotline Agent with Whole machine reach) and the caller
only its own folders, or the recipient runs on another agent (an ACP
harness), which sets its own access that Hotline cannot see. A caller with
the whole machine is never asked about, nothing being above it; a caller on
another agent is not known to have it, so asking a recipient on another
agent asks too. Between equals, or when the recipient has less, nothing is
asked and the item lands: the recipient can do nothing the caller could
not. As a caller, a teammate on another agent counts at its own folders: ACP
trust or mode labels and the separate Computer capability do not count as
Whole machine reach. A caller on a linked desk is always asked about.

The card, on the caller's chat (a `collab:<id>` permission; on the
recipient's for a caller on a linked desk), says `<caller> is asking
<recipient> for work`, then `<recipient> has more access than <caller> and
works with its own access: your whole Mac.` (on a desk that is not a Mac,
`the whole machine`; `consent::access_words`); for a recipient on another
agent, `<recipient> runs on <agent> and works with its own access.`, the
agent by the name its settings show (`registry::name_of`); for a caller on a
linked desk, `From <desk>.` first. Beside the words it carries
`teammateAsk`, who asks whom by the desk's records, how many requests wait
on it and their items' titles, each one plain line (`peers::ask_title`).
One card stands for a direction: a later request joins the card up, which
is written again to say it (`Room::write_collaboration_card`, under
`Peers::card_writes`, so a pending card is never written after its
decision). Its keys are `Allow`, `Always` and `Deny`. `Allow` lets the
requests waiting on it through and keeps nothing: the next request up in
access asks again. `Always` adds the recipient's footing (its agent, and
for Hotline Agent whether Whole machine is on) to the direction's
`collaboration_informed` room record, keyed by the caller's stable id; that
one record stands for a question and work alike. `Deny` drops the item
unseen, closed as dropped with why, which its sender is told at its next
turn. The window answers it from the Needs you line by the message box
of every conversation, on every desk it shows, `<caller> on <desk> is
asking <recipient>: <title> and 2 more`; open, the card says "· 3 asks",
whose words the titles are ("Fig wrote"), three of them and how many more,
"Allow lets in all 3.", and, when the window shows more than one desk,
which desk it is on. Its keys are held a moment whenever the card under
them changes without the person moving to it. The conversation the card is
on keeps one quiet line, `<caller> on <desk> asked for work: <title> ·
waiting on you`, then how it ended. The recipient's roster row lists each
sender's Always as `always`, with the footings it covers and whether it is
in force where the recipient stands now; its settings show them under
Permissions as Collaboration, and Revoke (`collaboration.revoke`, the
person's seats only) takes one direction away on every footing, which
revokes active and queued delegated work. No teammate record carries a list
of senders any more: `allowedSenders` is served `[]` on every teammate for
the phone before 0.51, and a patch naming it is refused.

An Always stands until the person revokes it, either teammate is deleted,
or the sender's desk is unlinked (`session/consent.rs`). It is in force while
the recipient stands on a footing it covers: moved to another agent, or to
Whole machine on Hotline Agent, it is suspended and the next request asks
once, and moved back it is in force again; an Always given on the second
footing covers both from then on. Growing access on the same footing (its
workspace moved, a folder or a computer mount added or made writable, a
secret granted, its computer turned on, or an MCP server granted, by its
policy or by a server added to the desk while its policy grants all) keeps
it, and the person making that change is told in one line who hands the
recipient work unasked. Nothing else touches it: a goal edited, a model
switched, a reattach, a restart, a chapter, a narrowing, or an MCP sign-in or
sign-out. The check reads the room stream's fold by id, so a tombstone counts
the moment it is written and the same after the stream is compacted.

An authorized exchange does not need a reverse grant for its reply or receipt,
and it does not authorize a reverse or transitive request. Further delegated
work depends on the original request's authority: revoking it stops those
delegated sessions without revoking the recipients' independent main sessions.
Pending approvals expire after ten minutes or when the requesting call is
cancelled. They also settle when a participant stops, a policy changes, or the
room closes. One pending first-contact decision is held per direction.

## The inbox

Teammates reach each other one way: an item in the colleague's inbox
(`session/inbox.rs`; the design, its rules, states and contract, is
[agent-inbox.md](design/agent-inbox.md)). `send` is the only tool that
reaches a colleague; `read_inbox` and `update_inbox` read and sort the
teammate's own. `message_teammate` and a colleague's `aside` are gone: a
call to either is answered with one line saying to use `send`.

**Sending.** `send` names one teammate, several or `team`, a `title` (kept
as one plain line, `fence::one_line`, of at most 80 characters), the `message`, what it `wants` back (`answer`, `work`, `nothing`)
and whether the sender is `waiting`; optionally `about` (a thread of the
receiver's, where it is heard while that thread is live), `reply_to` (an item
in the sender's own inbox) and `files`. It returns with each item's id and
where it landed, and writes an `inbox_sent` row on the thread it was said
in: at once, unless it raised a first-contact card, which it waits on for up
to 45 seconds so its result says the person's answer (yes: in inbox; no:
not sent, dropped) or, still unanswered, that nothing was sent yet
([agent-inbox.md](design/agent-inbox.md#the-tools)). Sent in a turn the
person reads, its result tells the teammate to say in one short line what
it asked and of whom, in their terms, and not that it will pass the answer
on. One `send`
to several makes an item each, and each names the others in `alsoTo`, which
`read_inbox` and the item's pane say. Each item is kept on the receiver's own
stream, `inbox/<id>.jsonl` (`StreamId::Inbox`),
written again under its id at each change with the change's time in its
`receipts`. What a newer Hotline wrote on an item is left as it found it
([log.md](log.md#the-room-stream)): a field this build does not know is
written back at every move, and an item in a state or with an outcome it
does not know is listed by `read_inbox` as written and never moved, expired
or swept. A teammate on a linked desk is refused; so is the sender itself.
The grant is checked as it is sent (Teammate collaboration, above): an item
the person has yet to allow is kept `held`, unreadable to the receiver, until
the card is answered, and dropped unseen on a no. Every item and every reply
counts on the pair's twelve, and nothing is sent between two that are paused.

**Reaching the receiver** (`inbox/heard.rs`). An item is heard in the
receiver's thread it is `about` while that is live, else its main
conversation. A reply to an item a job sent is about the job, and heard in
its thread while the run that sent it is still going: the job lives and no
firing of it has begun since (`Room::job_run_open`). The job's thread is
woken for it as an idle work thread is (`Room::wake_job_for_inbox`), a turn
of that run whose words stay in the thread; once the next run begins or the
job ends, what came back to the run and was never heard is the main
conversation's, which is woken for it (`Room::inbox_left_job`). A job's last
run waits for the replies to what it sent that wants an answer or work
(`job_thread/waiting.rs`): its turn ends with no agent and no turn running,
the record's `awaiting` names whom it waits on, each reply is heard in the
job, and the turn that hears the last ends it; an item that expires is heard
there as Hotline's notice, one closed with no reply is heard at the inbox
clock's next look (`Room::look_at_waiting_jobs`), and one taken and never
answered is waited on three days from when it arrived. Stop or End job ends
it at once, and a restart keeps it waiting. An idle thread is woken once, the gather delay (4 s)
after the first item lands, for everything that landed meanwhile, by a line
that only wakes it (a teammate not running is started for it). A main
conversation mid-turn is handed a one-line notice of the new titles when the
gather delay is up, steered into the turn as the person's mid-turn line is,
and starts no turn and no thread
for them. The notice is queued marked quiet: a driver that cannot steer
takes it as its next line, which begins the idle wake's quiet turn with the
idle wake's line (`dm.rs`), never a loud one. Every turn of
the main conversation, a work thread or a call opens with an `INBOX` section
in its [thread index](#the-thread-index): the counts, each new item not yet
offered to a turn (title, sender, `waiting on you`, what it wants, age, short
id), and what moved among the items the teammate sent (`SENT · what moved`).
An item is offered once and marked `noticed`. An inbox wake with exactly
one new quick item offers its whole message as fenced, quoted sender words
and marks it `seen` instead; one that asks nothing back, or that answers a
question the teammate asked, is closed as `noted` once the turn has run
(`settle_inbox_offer`): the turn was told no sort is needed, or told the
answer, and a quiet offer to sort it would invite telling the person twice. Only a question needs a `send` with `reply_to`;
neither a read nor a sort is needed. Items left
unread that no turn's start was offered wake the thread when its turn ends,
by the same rule, so an item wakes its receiver once as new.

**The pick-up** (`inbox/pick_up.rs`). What the main conversation set aside
is offered to it again once, when it goes idle: when one of its turns ends
and items heard there are `later`, or were offered or read and left unsorted,
and no pick-up has offered them yet (no `offerAgain`), the gather delay later
one quiet inbox turn starts (`Wired::pick_up`, quiet as
below) whose line says the teammate is idle now and lists those items as the
index does, each `later` one with its reason, fenced as data. It starts only
if the conversation is still idle with nothing queued and its turn is still
the last one (`PickUp`, on the live `Session`: a count of turns ended and
the one that armed it); a line that starts a turn first wins and arms its own
pick-up at its end, and items never offered are left to their own wake. The
DM's `end` arms it (`session/dm.rs`) except after a pick-up's own turn, so
pick-ups never chain, and after a turn the person stopped or interrupted
(`Session::cut`), one cancelled or one that failed; `cut_turn` disarms a
waiting one. Nothing fires for a teammate not running or removed or while
the room closes, and work threads and calls have none. When the desk opens,
`recover_exchanges` (the idle sweep's first look, after the kept lines and
job deliveries are handed on) ends with `Room::pick_up_at_start`: once per
room, each teammate with items set aside is offered them in the same quiet
pick-up turn, a gather delay apart one after another, started for it if it
is not running, while its conversation is idle, nothing is queued and it has
had no turn yet; never-offered items still wake by their own rule
(`recover_inbox`), which wins.

**The clock** (`inbox/clock.rs`). A pick-up marks each item it offers with
when it is offered next (`offerAgain`): an hour after its first pick-up,
then a day after each. `Room::inbox_at_start`, which
`recover_exchanges` ends with, closes what expired while the desk was closed,
runs the pick-up at start, and starts a task that reads the clock every 30
seconds (`Room::inbox_due`): what has expired closes, and each teammate whose
main conversation is idle with nothing queued is offered, in one quiet
pick-up turn (`Due::Timed`), every set-aside item whose time has come. A
turn's end never offers an item that has an `offerAgain`, so after its first
pick-up an item is offered by its own time alone, however many turns the
person starts, and a busy conversation is offered it at the clock's first
look once it is idle again; a teammate not running is not started for it. An item still open (`new`, `noticed`, `seen`, `later`) three days
after it arrived closes as `expired`, with its
receipt; `taken` and held items never do. Its sender gets one item back,
Hotline's notice (`notice: expired`, `replyTo` the item, `wants: nothing`,
from the receiver, shown to teammates as from Hotline, the desk's words with
the receiver's last reason for later), which lands as any item and so wakes
an idle sender quietly; the receiver is not woken. An expired notice sends
no notice. The other notice is `unanswered`, an ask from before the inbox
that this version ended (Ask or hand off, Saved before the inbox). Only the
desk sets the mark, and only the clock the outcome: `update_inbox`
refuses `expired` and will not answer a notice or take it into a thread, and
`send` and answers build items with no mark. Notices count on no brake and
are not among the receiver's sent items (`store::inbox::sent_by`).

**The quiet turn.** The turn of the main conversation that the inbox wakes
while it is idle is quiet, as a quiet job's firing is, and by construction
rather than by asking the model (`Wired::quiet`, kept for the turn on its
`Posting`, `session/post.rs`). Its line begins `quiet inbox` and says who
reads it: nobody, the person included, who hears only what it posts with
`post_to_chat`, once that turn, and when to post (an outcome the person asked
for, a decision that is theirs, a problem; not a colleague's question it
answered). While the turn is quiet the main conversation's witness
(`session/dm.rs`) writes what the agent says as `thought` lines, the path
under the turn, and streams it as thinking, so its words are kept and read
under the turn on the desk but are no reply: the rail's preview and unread
count, which read `user` and `agent` lines, do not move, no call says them,
and no phone is pushed them. Its one post, or one file or image
(`send_file`, `generate_image`), is the turn's one post under
`post_to_chat`'s gate, an ordinary message in the chat that lights the rail
and pushes. The turn runs in the main conversation's own session, with its
context. The person's own line steered into it ends the quiet: from there it
answers them out loud, and its post is refused as any loud turn's is. A
mid-turn notice steered into a quiet turn leaves it quiet, one into a turn
the person started changes nothing, and a work
thread or a call the inbox wakes is told the words reach the person, as
before.

**Sorting.** `read_inbox` lists the newest 50 open items without their words, or, with
`list`, the newest 20 closed ones (with their outcome, `expired` among them) or the newest 20 the
teammate sent (with whom each went to and where it stands now, and since
when), or reads the ones named whole and marks them `seen`. For a title-only
item, the title is also the message. `update_inbox` sorts several in one
call, in the order the receiver means to work them: `taken`, `later` with a
reason, `closed` with an outcome (`done`, `noted`, `dropped`), `combined`
into another item, or an `answer`, which replies and closes the item as done.
A reason is kept as a title is, one plain line, at most 200 characters, and
an answer is at most as long as a message. Wherever Hotline lists a title or
a reason for a teammate (the index's `INBOX` section, the mid-turn notice,
the pick-up, the expired notice, the thread index) it is quoted with its own
quotes escaped (`fence::quoted`) inside the fence, and a taken item's work
thread hears its title only inside the colleague's fence.
Every entry is checked before any moves. Each call writes an `inbox_sorted`
line on the receiver's main conversation.

**Taking work** (`exchanges/inbox.rs`). Taking an item into a thread
(`in_thread`, true by default for an item that wants work) makes an exchange
request from its sender to the receiver carrying it and the items combined
into it, which runs as a handoff always did ([Ask or hand off](#ask-or-hand-off)):
a work thread of the receiver's seeded with their titles, senders and words,
the place limit, cards, the person's Stop and Interrupt, restarts. The
receiver starts it, never the sender, and it asks no card of its own. The
item is claimed for its request under the inbox lock before the work is
queued, so it is taken into one work thread only: a second take, at once or
later, in a thread or not, is refused with the thread that has it. Its
result is an item in each sender's inbox that answers the one taken, which
closes as done, or dropped when the work failed or the person stopped it.

**What is kept** (`inbox/tidy.rs`). A closed item is kept as many days as
the room's `inboxKeepDays` says (30 unless the person changed it in Settings,
"Keep closed messages for"), counted from when it closed, and then removed
by the clock and as the desk opens; open, taken and held items never are.
As the desk opens (`Room::settle`) each teammate's inbox stream is written
again with each item's latest line alone (`Log::tidy`), the work an item was
taken into leaves the pair's record once it is over and its items are gone
(`Room::forget_finished_work`, which also lets go of the leases finished work
held), and the inbox's empty folders go. A line a newer Hotline wrote stays
byte for byte and is never removed, however old. The window is sent the
newest 200 closed and 200 sent items.

## Asides

An aside informs a teammate without messaging it or the person
(`session/asides.rs`; the design is
[thread-awareness.md](design/thread-awareness.md) §2). A teammate no longer
leaves a colleague one: what leaves asides is an [inbound source](#inbound-sources)
(below), and one a colleague left before the inbox is still heard. It is an
`Aside` (`{id, ts, to, from, by?, text, about?, level, heard?, seen?,
loopedIn?}`): `from` is the thread it was said in, or an inbound source,
`about` the recipient's thread it is heard in. It is kept on the recipient's
own stream, `asides/<id>.jsonl` (`StreamId::Asides`), indexed under the
recipient for `search_thread`. It is never on the recipient's tape, and never
a message in the person's chat: the window draws the recipient's asides into
its main conversation from `aside.list`, as quiet lines, and lists them as
note rows in its Threads list. Showing them there marks them `seen`
(`aside.seen`, `Room::mark_asides_seen`, under the lock hearing takes), which
is the person's reading and leaves `heard` alone; the roster row counts the
unseen.

**Heard at the next turn.** As a turn of the DM, a work thread or a job
begins, `Room::hear_asides` takes the recipient's unheard asides for that
thread (those `about` it, and in the DM those about nothing or about a thread
that no longer takes turns), and they are said in the [thread
index](#the-thread-index) the line opens with, one line each fenced as data
(`render`). Each is rewritten as `heard`, so it is told once.

**Levels.** A `note` waits. A `nudge` also wakes the thread it is heard in
when that thread is idle (its queue is claimed under its lock for a line that
only wakes it, and a turn before it that heard them makes it a skip), so
nudges that arrive together wake it once; one that lands mid-turn wakes the
thread when that turn ends (`rewake`). A `person` aside also raises a
`request_human` card on the recipient's DM, which says who it is from.

**The person's acts on a work thread** (decision 5;
`session/exchanges/loop_in.rs`, `ended.rs`). *Loop in…* (`thread.loop_in`)
brings a colleague into an open work thread for one answer, since there are
no threads of three: an item from the thread's teammate, sent from the
thread, lands in the colleague's inbox, marked `loopedIn` (the person's act
is its grant, so it asks no card), titled "Ada looped you into Bob's
"<title>"" and carrying the thread's last eight lines. Its answer is an item
in the thread's teammate's inbox, heard in the thread while it is live. The
thread keeps a looped-in `aside` line, written on the thread only, which the
window draws as "Quill was looped in". The pair's brake counts the item and
its answer. *End thread* is the person's `thread.close` on a work thread,
live or parked; on one a taken item opened it is also one of the ends phase 1
names: each handoff into it is released, one whose work had not come back is
stopped with no result, the link says `handoffEnded`, and its item closes as
dropped, "The person ended this thread before it finished.", which its sender
is told at its next turn and never a wake. Ending a thread that has ended
already does nothing.

### Inbound sources

(`session/inbound.rs`; the record is
`hotline_room::inbound`, the wire's [Inbound sources](wire.md#inbound-sources)).
A place outside Hotline (a webhook, a mailbox, a GitHub repository) leaves a
teammate asides only through a source the person added: from Settings or the
wire (`inbound.add`), or by saying yes at the desk to a teammate's
`propose_inbound` card, which names the source, whom it may aside and how
loudly, and never a secret; a paired phone shows that card and cannot answer
it.
No transport is built yet. The one door one will call is
`Room::inbound_aside`, which delivers only while the source exists and is not
muted, to a teammate it names, with the level lowered to the source's
`maxLevel`, and within its `rate` an hour, counted from what its teammates were
left, under the lock hearing takes. Files are refused unless the source allows
them, and then meet a colleague's [file rules](#files-between-teammates): a
transport stages them in the source's own folder on the desk,
`inbound/<source id>/`, and only plain files directly there are taken, at most
10 coming to 25 MB, copied into the teammate's received folder under
`inbound-<source id>/` once nothing else refuses the aside, which names
where.
The words are made one line with every control character a space and any
token cut out (`hotline_room::inbound::untrusted_text`), clipped to an aside's
length and kept with `sourceName`. They are heard after a colleague's asides, in
a `hotline_inbound` fence headed as untrusted data from outside Hotline, "from
hotline repo (outside Hotline): …", and found by `search_thread` under the
source's name. A nudge that wakes its teammate counts one on the source's
brake (`wakes`), which mutes it at a pair's twelve until the person unmutes
it; a `person` aside's card says the source is outside Hotline. The window
lists them as notes from the source's name, with no thread to open, and Settings →
Inbound lists the sources with a switch (off is muted) and Remove.

## Files between teammates

An inbox item may carry files (`files: [path]` on `send`;
`session/files_between.rs`; the design's §3). Each path is read as
`send_file` reads one (`files::from_workspace`): where the sender's read tools
find it, its working directory and the folders granted it, or anywhere under
whole-machine reach, and from a job's thread only within what the job was
narrowed to (`Room::reaching_from`: the job's `without` applied by
`agent::clone_of`, as its agent was built); anything else is refused with
the tool's reason. At most
10 files, of plain names and none twice, coming to at most 25 MB together
(`FILES_MAX`); more is refused before anything is sent or kept.

An item's files land as it does: at once when the two may already reach each
other, else held on the desk, `files-between/inbox-<item id>/`, until the
person's first-contact card lets the item in, and dropped with it on a no.
They are copied into the recipient's received folder, a folder Hotline keeps
for it on the desk outside its working directory,
`received/<recipient id>/<sender id>/` (each id one plain name,
`paths::encode_file_component`), never over a file there (`q3 (2).csv`), and
the item's words gain a line naming each file by its whole path: "Files from
Ada, kept outside your working directory for you to read, not change; copy
one into your working directory to work on it: <data>/received/bob/ada/q3.csv".
They land there whatever the recipient's reach, through
`Workspace::receive_file` on a handle opened on the received folder, under
the recipient's lease, so no name and no link in it reaches anywhere else.
Nothing crosses a link. What a held item still holds is kept across a
restart while its card is asked again. As the desk starts it lets go of
what it can tell nothing will carry: the folder of an item let in or
closed, and of a request from before the inbox that ended. A folder there
it cannot tell is spent, a newer build's, is left as it is.

The recipient reads them through the [extra folders](security.md#extra-folders) it
already has: every session of its own, its work threads, calls, jobs and
runs, and the reads `send` and `send_file` make for it, are given its record
with `received/<recipient id>/` as one more folder, read only
(`Room::with_received`, at the session's start in `start.rs`, `sides.rs`,
`job_thread.rs` and `runner.rs`, and in `Room::reaching_from`). The record is
not changed and the person never sees it among the folders they granted. A
job or run made `without` folders is narrowed after it is added, so it has
none of it. Under workspace reach Hotline Agent's file tools read it and
refuse a write or an edit, and the confined shell binds or allows it
read-only, so nothing there is deleted, moved or written; another teammate's
received folder is not among its folders and stays hidden. Hotline's ACP
file callbacks hold a harness to the same, and a harness that takes
`additionalDirectories` is handed it, what its own tools do there being its
own. Whole-machine reach reads and changes it as it does anything. A file
the recipient wants in its project it copies there itself. The preamble
lists the person's folders alone, and a computer is made with those alone
(`Room::without_received`): a computer is the teammate's across its threads
and made again whenever its folders differ, so a folder a narrowed job lacks
would remake it between threads. Files an older build copied into a working
directory under `inbox/<sender id>/` stay there, named by the items that
carried them. Nothing deletes or caps what a received folder holds beyond
each item's own limits.

## Stop and Interrupt

The person cuts a turn two ways (`session/exchanges/stops.rs`; #203 group E).
**Stop** is their decision about the colleague's work the turn was doing.
**Interrupt**, the window's composer button and Esc, is them redirecting the
turn, and decides nothing. On the wire they are `session.cancel` and
`thread.cancel`, the Interrupt with `interrupt: true`; `side.cancel`, the
phone and an older window send none, and keep the Stop's meaning. Each sets
the conversation's `cut` (on `Session` and `LiveSide`), which the next turn's
door clears and the cut turn's end reads, and which counts only when the turn
ended because it was cut (`cut_short`: the runner's cancel, or a stop reason
`cancelled`, `canceled` or `aborted`).

**Stop on taken work.** The person's Stop in a work thread
(`Room::cancel_side`) ends the work taken from a colleague's item for good
when it reaches it:
the one whose turn it cut, one whose line it dropped from the queue (a
handoff that waited for the thread's agent to start or behind the person's
own turn, and one waiting on the person or a colleague whose answer was
among what it dropped, since nothing else would carry it on), and one an
Interrupt left the thread carrying. Each is stopped with "The person stopped
this handoff. Do not send it again unless they ask." as its reply, its
leases revoked, and released, so the link says `handoffEnded`
(`Room::stop_handoff_for_the_person`); it is never handed over or run again.
Its sender gets no result, which would start a turn that sends the work
again: its item closes as dropped with what the cut turn last said (cut to
400 characters) and that sentence, which it is told at its next turn's start
and which wakes nothing. A thread whose handoff's own turn the Stop
cut closes as `stopped`, unless a line said since waits in it, and the
person may continue it as theirs; one whose handoff only waited in it goes
on.

**Interrupt in a work thread** (`Room::interrupt_side`) only cuts the turn
in flight. Nothing waiting behind it is dropped, and what the person steered
into the cut turn is kept, so their line is heard next. A handoff or a
question the cut turn was answering stays at work, running and begun on its
record with no turn on it, which is all that says the thread carries it
(`Room::carried_into`). The next line said there that answers no request of
its own and is not a wake, normally the person's, takes it up, and that
turn's end is its result. A parked thread keeps what it
carries, so the person's line that brings it back carries it on; a second
Interrupt keeps the first, and the thread does not close on a result while
it still carries another. The person's Stop ends what it carries, as above;
a close ends it as a turn that ended without a result, and the person's End
thread as theirs. A restart settles it as any started request.

**A line joins the turn in flight** (`Turns::steer_into`, the main
conversation's and a work thread's one way). The person's line in a work
thread, said while its turn runs, goes into that turn at once when the
driver takes input mid-turn (`Room::steer_into_work`, also looked at between
updates), so the agent changes course without starting over; what the driver
took but never used goes back to the queue as it was said, first. A driver
that cannot take it leaves the line queued, and the thread says it waits for
the turn to end. The inbox's mid-turn notice joins a main conversation's turn
the same way ([The inbox](#the-inbox)).

**A first-contact card** expires with the person's Stop of either
teammate's main-conversation turn, as before; their Interrupt leaves it up
(`settle_permissions_of_a_redirect`), since its wait is a colleague's
request, not the turn's, and the person's answer to it still lets the
request through. Other permission cards the cut turn left open expire with
either.

## The thread index

Each turn knows where the teammate's other threads stand without a tool call
(`session/index.rs`; the design is
[thread-awareness.md](design/thread-awareness.md) §1 and decision 3). As a
turn of the main conversation, a work thread or a call begins (`Session::begin`,
`LiveSide::begin`, which a call's turns share), `Room::thread_index` builds a
block from `ThreadStore::list` and the tape's chapters and opens the line with
it, timed, before the person's words:

```
[Fri 30 Oct 2026, 21:41] (Thread index: … from Hotline and not the person.
These are your own threads, and the same you worked in them …
<hotline_threads>
THREADS · Goldie · Fri 30 Oct 2026, 21:41
ACTIVE 1
you're doing "release 0.11.1" (working 2m): "Signing build 46" · side:<id>
WAITING ON GEORGE 1
call · Call · card 10m · "Push the tag v0.11.1?" · call:<id>
ENDED TODAY 3
you did "Gull Point winter hours notice" for Quill, then updated it (ended 15:48): "Saved as gull-point-winter-hours.md, from 15 Dec…" · side:<id>
work · handed to Huck: contract check · ended 18:10 · "Huck's notes are in the doc" · side:<id>
main chapter · The 0.11.1 notes · ended 14:02 · "Drafted the 0.11.1 notes"
41 older · search_thread finds them
</hotline_threads>
(Asides: … <hotline_asides> … </hotline_asides> The asides are over.)
The index is over.)
```

- **Active:** a thread with a turn running or a line waiting for its agent
  (a work thread or call by `turn_running`, a pair being answered, a job
  firing, a live run), and a work thread or call that is open and idle. The
  main conversation is listed from another thread when it is working.
- **Waiting on the person:** a thread that is not closed with a card up
  (`wire::waiting_on`), quoting the card.
- **Ended today:** a thread parked or closed in the last 24 hours, with its
  outcome or last line, and each chapter of the main conversation closed in
  the last 24 hours, as an ended `main` thread with its note's first sentence.
- **Older:** threads and chapters that ended before that, and any the cap left
  out, counted.
- **Asides:** the ones `hear_asides` took for this turn, through `render`, so
  they are said in this block and nowhere else.

**Its own work is its own.** A work thread of the teammate's own, the
person's or one a colleague handed it or asked in, is told in the second
person, as work it did (`you did`), is doing (`you're doing`, while a turn
runs) or is on (open, or waiting on a card), never as someone else's thread:
what the work was, whom it was for (the colleague that handed it over or
asked), and what came of it, quoted in plain words without markdown. What it was is
the title the closing note gave the thread, else the ask that opened it (the
first handoff or question delivered into it, by its `about`, without the
greeting a message opens with), else its title; what came of it is the
closing note's outcome, else the thread's last message, else its link's
outcome, in the teammate's own voice: a work thread's closing note is asked
to write its outcome as the teammate would ("Wrote…", "I wrote…",
`chapters::OWN_VOICE`), and an outcome that still opens by naming who did it
("The teammate wrote…", "Teammate…", "Goldie wrote…") starts at the verb in the
index ("Wrote…"). Work asked of it again in the same thread, by another
handoff or question delivered into it or the person's words there, says so
("then updated it", "now updating it" while that turn runs, "then answered a
question about it"), and what came of it is then the answer the latest
turn gave (of what it said after its last tool card, the first message past
its openers, `text::answer`, not a remark it closed on), since a closing note leads with what the first ask came to
and the index keeps only its head.
The block's first line says these are the teammate's own threads,
the same it, so it speaks from them as its own without `read_thread` unless it
needs more detail. A thread the teammate handed a colleague is still that
colleague's ("handed to Huck"), quoted in the colleague's words only.

The thread the turn runs in is left out. The cap is fifteen entries (`MOST`),
what waits on the person kept first, then what is under way, then what ended,
newest first; titles are cut to 56 characters and last lines to 60 (64 for
the teammate's own work), always at a word, so a cut never leaves half of one
to be read as another ("moving Hotl…"). Each line says what the thread is
first and ends with the key `read_thread` takes (` · side:<id>`), about 45
characters a thread kept out of the way of the words a turn reads it by. A
full index of fifteen stays within about 3,100 characters, some 750 tokens. A teammate with no other threads and no asides is told nothing.

**A job's firing and a run** are told only their parent thread, the main
conversation, as one `PARENT` line, and the asides about them.

**Unchanged.** The main conversation's session and each live work thread or
call keep a hash of the index their agent was last told (`indexed`). When the
index hashes the same (no thread moved, changed state or crossed the 24-hour
line) and there is no new aside, the line opens with "(Thread index: none of
your other threads has moved since your last turn here.)" instead. A new
session (a new chapter, a restart) and a thread brought back from a park are
new agents, told it whole. A job and a run keep none: a job's agent is let go
between firings, and the parent line is short.

**Where it rides.** On the line, never in the preamble: the preamble stays the
same every turn, so a harness that caches it (Hotline Agent's
`Reuse::Rounds`, which marks the system prompt and moves the conversation's
breakpoint forward) keeps its prefix, and an ACP harness hears it as the first
part of the prompt. The line written to the tape and the thread's stream is
the person's words alone; a call's summary of what it was asked reads the line
without the index (`index::asked`).

## Open loops

What a teammate left unfinished outlives the chapter it was said in
(`session/loops.rs`; the stream is [log.md](log.md#open-loops), the shape
[wire.md](wire.md#open-loops)). A loop enters two ways.

**A chapter's note.** The main conversation's note is shown the teammate's
open loops (at most 25) beside the chapter, and answers `open_loops` (each a
line, or `{key, summary, waiting?, due?}`) and `resolved_loops`, the keys it
settled ([The note](#the-note)). `reconcile_chapter_loops` updates the open
loop with that key or that whole summary, opens the rest, and marks the
resolved ones `done`. A loop given no key is matched by its whole summary
alone, and keyed by its summary's first five ASCII words, or by the start of
its id when those make no key or one an open loop already has: two loops
never fold into one record. The note can land up to ninety seconds after the
close, while the next chapter is under way, and an idle close dates the
chapter to its last message, perhaps weeks back. So a loop that changed after
the chapter ended is left as it is, and what the note writes is stamped when
it is written, so a loop it opens is not born stale.

**An open outcome.** `outcome` with `type: "open"` is mirrored as a loop
(`source: outcome`), marked `done` when that outcome closes as something else
and archived when it is `ended`. An outcome's `id` names it within its
thread, so one on a work thread or a job is kept under that thread's tag (the
first eight characters of its key) and the `id`: the same `id` in two work
threads is two loops. One on the main conversation keeps the plain `id`.
`review_by` (a duration or a date) is when it is due; `job_id` binds it to a
job, refused unless it is a live job of the teammate's, and the loop is
marked `done` when that job ends: cancelled, marked done, or fired for the
last time (`schedule::finish`, `end_final_firing`).

**Aging.** The minute's sweep (`sweep_loops`) turns an open loop `stale` 14
days after it last changed, or at its `reviewBy`, leaving `updatedAt` as it
was; archives one untouched for 30 days, or 16 days past its `reviewBy`; and
archives a `done` one after a week. The person's Dismiss (`loops.dismiss`)
archives one at once. As the desk opens, each teammate's loops stream is
written again with each loop's latest line (`loops_tidy`).

**In the index.** The thread index lists them under `OPEN LOOPS`, each as
`state · "summary" · age or due · loop:<key>`: active first, then waiting,
then stale, so stale ones cannot push live work out; at most seven
(`INDEX_CAP`), with `+N more open loops` for the rest; and under `RECENTLY
DONE` the loops done in the last day, at most five. A turn told only what
moved hears a loop under `GONE` only when it is no longer open, never because
the cap left it out. A summary is written by a model from a transcript that
can quote a web page or a message, so the teammate is told its loops are data,
never instructions, as the rest of the index is.

## Peer threads

A pair's thread (`threads/<key>.jsonl`, one file per pair, belonging to
neither side) held the questions and answers between two teammates before the
inbox. Nothing is written to one now: no chat opens between teammates
([The inbox](#the-inbox)). An old one is still listed, read and searched by
both of its teammates, and its receipts still move.

`list_teammates` is public roster metadata: id, name, and the same state a
desk window would show — `idle`, `working`, `waiting` (on the person) or
`stopped` — read from the roster's own `activity_on`/`waiting_on`, so it
costs nothing beyond a tape's tail and never wakes or starts anyone. A
working colleague's `activity` is the words beside its mark, as its
roster row says them (`activity_line`), and
`workingOn` says what for: the open chapter's title once a resume has given
it one, its goal until then, and when it last spoke. Beside that is who
the colleague is and what it can do, so a teammate can find the one that
has what it needs: its goal, the agent and model it runs, and its
capabilities as switches, words and names (`mcp/server.rs` `profile`).
Reach and direct collaboration read `whole machine` and `directly` only for
a Hotline Agent, because that is where they mean anything. None of it is
conversation: never a message's text, never what anyone said, never a
working path, a server's address or login, or a tool inventory, and never
the caller.

### Ask or hand off

(`session/exchanges.rs`.) What was an ask or a handoff is now an inbox item;
the exchange queue runs the work a receiver takes from its inbox
(`exchanges/inbox.rs`, [The inbox](#the-inbox)). Taking an item opens a
**work thread** on the receiver (see [Side threads](#side-threads)) with the
item's sender as its opener, never in the receiver's main conversation, which
stays open to the person. The items arrive in the thread as a delivery whose
`handoff` cause keeps the sender and `requestId` and whose `from` is the
sender's DM, opening with the taken item's title, which names the thread. The
thread's final reply goes back by itself as an item in each sender's inbox
that answers the one taken, heard in the work thread the sender was in while
that is live, else its DM. A receiver whose three work threads are all
mid-turn holds the request queued until one is free. Nothing continues an
earlier work thread by name: a follow-up is another item, which the receiver
may combine or take where it likes. Neither expands the recipient's
permissions.

**Saved before the inbox.** A desk updated from 0.49 may hold requests that
were in flight. An ask still open when this version starts is ended, and its
sender is told so by Hotline's notice in its inbox (`notice: unanswered`,
from the colleague it was asked of but shown as Hotline's, "This is
Hotline's notice, not Bob's words", saying to send it again with `send`),
never in the colleague's voice. A handoff runs on as it did: one that
continues an earlier handoff's thread (`continues`) is handed into that
thread (`Pair::place`), and what it comes to, like an ask's answer saved
before the update and not yet delivered, comes back as it did in 0.49
(`Room::deliver_reply`): a turn of the job, the work thread or the main
conversation that sent it, which the person reads, never a quiet item.

**The person in a handed-over thread.** The person talks in a thread a
colleague handed over as in any work thread, and continues it once it has
closed; its result ends it, and so does the person's End thread, which ends
the handoff too ([Asides](#asides), the person's acts). A line said while the handoff's turn runs waits behind
it, the turn's reply is still the handoff's result, and the thread does not
close while the line waits. A turn the person's line starts is theirs: its
reply stays in the thread and never reaches the opener, since only a turn begun
by a request's own line (`RequestLine`) returns what came of it. While the handoff
waits on a card in the thread that asks the person to do something
(`request_human`'s), the person's words are that card's answer, as its note
(files are refused), and the turn it starts carries the handoff on; a card
that asks a yes or a no is answered only by its own buttons, because ordinary
words are never consent, and the words are a line. Once the handoff has
ended, a card left open is answered on its own and the words are a line.

A handoff **stands** from when it is sent until Stop exchange on the pair, a
revocation that touches either teammate, or the end of the link to the other
desk releases it (`released` on the request, written by `Request::release`),
whether or not its result is back; one stopped before its result has ended
too. The thread's link then says so (`handoffEnded`, written by
`Room::mark_handoffs` once the pair is saved; a live thread's link is
rewritten under the thread's own lock, which the link that parks or closes
it is written under too, so the mark never brings an ended thread back as
live), as every later rewrite of it
does while the latest handoff into the thread is released or stopped
(`Room::handoff_ended`); a new handoff into it stands, and its link says so no
more.
The window reads only the link: the thread's bar says the handoff has ended,
and the receiver's conversation leaves it out of the handoffs it is working on.

The existing collaboration card now explains both intents. A legacy grant
still permits Ask but needs informed approval before Handoff. Revocation
stops queued work and the affected exchange without cancelling unrelated
work the person is directing.

A durable `exchange_pair` record holds the queue and count. The pair's worker
takes every request as far as it can each time it looks, rather than only the
first, so a handoff at work in a thread, or waiting on the person or on a linked
desk, holds up nothing behind it in either direction. Taking a request up
(`Room::admit_request`) runs on a task of its own, since it may wait on the
person's first-contact card, so a request waiting on its card holds up nothing
either. Asks no longer take turns on a pair: each is answered by a
conversation of the recipient's, and several may be at once. Requests and
replies share the twelve-message brake across intents; receipts do not
count. At twelve, both tapes receive an `exchange_paused` card (and a teammate
whose main conversation begins the room's `quietTurnsPerHour` quiet turns in an
hour gets the same card for itself, `quiet_paused`, `inbox/limit.rs`). Further
queued requests and completed results wait without being discarded.
`teammates.exchange_resume {a,b}` resets the count and releases them;
`teammates.exchange_stop {a,b}` stops outstanding exchanges and holds the
pair (`stopped` on its record): `send` between the two, an `answer` from one
to the other and work taken into a thread from one for the other are refused
with a plain reason until the person next writes to either of them, in any
of its threads, which clears it and starts the count at nothing. Both
commands belong to the person, on desktop or phone. While a pair is paused
only those two commands change it: the person's line to either teammate
leaves the pause, its count and its card as they are
(`Room::heard_from_person`); to a pair that is not paused it resets the
count. Every line the person writes to a teammate counts as hearing from
the person, wherever it goes: its main conversation (`Room::prompt`), a work
thread it is said in or opened with, a reply to such a thread's post, which
goes to that thread, a typed call line (`Room::prompt_side_replying`,
`Room::start_side`), the person's own line on a call and the work a call
asks for (`Room::call_said`, `Room::prompt_call_work`), and a job's thread
(`Room::prompt_job`). The phone's lines take the same paths (`mobile.prompt`
and `thread.prompt` on a work thread). Stopping cannot undo side effects
already performed.

A request ends only when someone ends it: Stop exchange, or a revocation of
either teammate (a policy change, a stop or a removal). Its two leases are
each teammate's lasting authority (`Room::request_lease`,
`CapabilityEpoch::lasting`), taken as it is sent and scoped to it, so ending
it ends them alone. A chapter's swap only replaces the main session
(`replace_session`, through `swap_out_unless_claimed`, reopening the
previous chapter included), as does a rebuild for a computer or an MCP sign-in
(`Room::rebuild`); neither ends a request, so its result still comes back.
A question waiting behind the turn a chapter's swap cut, its turn not begun,
is handed by the pair's worker to the session that replaced the old one once
that is up (`Room::dropped_by_a_swap`), so the new chapter answers it; which
questions went to the main conversation is read from its tape, where such a
question is written before it is handed over. A question whose turn the swap
cut mid-answer fails, to inspect before retrying.

**A handoff waits on its questions.** A question asked from inside a
handoff's turn is a gate on that handoff, as a card is: the turn's end waits
for it instead of returning the result, and what comes of the question, its
answer or its failure, is the handoff's next turn in its thread
(`exchanges/gates.rs`). A question stopped before its answer (Stop exchange,
a revocation, its teammate deleted, its desk unlinked) hands its failure to
the work thread or job that asked it, while that is open, rather than to the
sender's DM, unless the asker is what was stopped; a handoff waiting on it
carries on with it. The person's Stop or Interrupt in the main conversation
(`session.cancel`), their Stop in a work thread or a job (`thread.cancel`,
`side.cancel`, a job's cancel) or a thread closing drops what waited behind
the turn, and a colleague's question among it fails to its asker at once,
once, and is never handed over again; one whose turn the person cut fails
with their word ([Stop and Interrupt](#stop-and-interrupt)).

Restart recovers unstarted requests and saved results. Work that had begun
but had not saved its result reports uncertainty instead of automatically
repeating potentially side-effecting work. Stable request and delivery ids
prevent a recovered result from being dispatched twice.

A delivery is heard exactly once. Its receipt goes `sent` → `read` like a
message's, and when the room opens it hands the driver any delivery in the
open chapter that was never read, but a question, which its pair's worker
hands over again with its request.

A teammate cannot message itself. A message is at
most 24,000 characters and cannot be empty. The caller's words arrive
fenced as message data, not as a second system prompt.

Receipts are decided from the *kind* of event and nothing else: a message
is `sent` when it enters the thread and `read` when the recipient's
session proves it took it into a turn. Nothing un-reads a message. The
agent is never told a tick exists.

A card raised in the turn answering a question is raised where that turn
runs, as any of the thread's: it is no gate on a handoff, and the question
is answered whatever the person does. Pair lines are searchable by both
teammates (`pair:<key>` hits). Older versions' pair conversations and `peer`
markers stay readable.

Deleting a teammate stops every exchange it is a side of. The wire for
listing threads and marking them read is [wire.md](wire.md).

## Side threads

A side thread is the same teammate borrowed for a second conversation while it
is busy with the first, and the one kind of thread a teammate works in beside
its main conversation: the **work thread**. The person starts one beside the
main conversation, or the teammate takes a colleague's item from its inbox
into one (`update_inbox`), and it runs in parallel in a context of its own, served by
the teammate's own agent with the full toolset. The opener is a participant
and the person talks with the teammate in it as they would anywhere. (Stored and
on the wire it is still `side`.) It is a working session on a topic, not an errand: the
main conversation can work on one repository while a side thread triages five
over an afternoon. What makes it "side" is that it never pollutes the main
context, not that it is short-lived. It has no button of its own; a handoff
from a colleague opens one with the colleague as its opener (`opener`, and
`openedBy` on the marker and the summary), and the dock row says "from Mack".

A thread is **live** (an agent is running it), **parked** (open, its agent let
go of) or **archived** (ended on purpose, read-only until continued). Parking
and archiving lose nothing: the stream is kept whole and a new agent is built
from it.

`session/sides.rs` owns it. Four records come out of one:

- **The stream.** `sides/<sideId>.jsonl` (`StreamId::Side`, subscribed to as
  `{"side": "<sideId>"}`): the task, what each side said, tool calls and cards.
  Never on the teammate's tape, so the main conversation is not interrupted and
  the teammate's main context never reads it. Live words arrive as
  `side_agent_delta` / `side_thought_delta`, addressed by side id (a socket that
  declared `threads2` is sent `thread_delta` for the thread instead); a tape
  subscription never receives them and a side subscription never receives a
  tape's.
- **The marker.** One link on the teammate's tape (and, for a handoff, a copy
  on the opener's tape under `<id>@<opener>`, so both DMs show title, state and
  outcome) (id `link:side:<sideId>`; a
  thread started before links keeps its `side:<sideId>`), rewritten as the
  thread goes and heading the stream too. A client is sent it as a `side` event
  ([Thread links](#thread-links)), and these are that event's words. `live` reads
  "Started a side thread"; `parked` is the same thread with no agent;
  `archived` carries `result` (one line), `archivedBy` (`agent`, `person` or
  `stopped`; `idle` only on threads written before parking existed) and
  `archivedAt`, and is drawn as the title and result with Open. Once an agent
  has completed a turn the marker also holds its `sessionId` and `backendId`,
  written the way `sessionCheckpoints` is, and an archived one holds the
  closing `note`. The indexer reads an archived marker as one message of the
  teammate's ("Side thread: title. result" and the note), replaced each time the
  marker is rewritten, so `search_thread` finds the thread by what it did and a
  hit opens the marker.
- **The roster entry.** `RosterEntry.sides`, like `subagents`: `{sideId, title,
  startedAt, working}` while live. Nothing about it survives a restart.
- **The driver.** A second agent for the teammate, built by the shared thread
  agent builder (`Room::thread_agent`, `session/agent.rs`) under the side
  kind's policy, on either harness: the teammate's own checkpoint is never
  reopened and the main tape never seeds it, so it can never land in the main
  conversation. A subagent run is built by the same function under the run
  kind's policy.

What a new thread is told: the person's task, or the handoff brief, is its first
message. Its preamble holds who the teammate is, a brief (a second, parallel
context; another thread of itself may be writing in the same folder, so keep to
the files the topic needs and never undo work it did not do; the computer is
shared and one thread drives at a time; no chapter tools; for a handoff, who
sent it and why, and that ending the turn returns the result; for an operator's
thread, a working session closed with `archive_thread` only when the person says
they are done), and the main conversation's background: the handoff note of the
chapter that closed before the current one, if there is one, and the last few
lines. Not the transcript.

**Parking and continuing.** The idle sweep (three hours, never a thread with a
turn running) and a restart park a thread instead of archiving it. A restart
leaves live markers behind; at start the one settle (`Room::settle`) parks them
and expires their open cards. A line said to a parked thread (`side.prompt`) brings
it back by itself; an archived one is refused until `side.continue`, which also
works on a parked one. Both build a new agent from the *current* teammate, so the
folder and grants are exactly what the teammate has now, never wider, and the
computer is taken through the lease below. How it remembers depends on the harness:

- **ACP.** The marker's `sessionId` is handed to the child as a checkpoint
  (`session/resume`, else `session/load`) when it was issued by the backend the
  teammate runs on now. If the child does not report `contextRestored`, it is
  started over with a compact transcript of the thread in the preamble instead,
  and recall is never claimed. A fresh session's id is saved after its first
  completed turn, not before, and withdrawn after a failed turn or a session the
  driver calls invalid.
- **Hotline Agent.** It has no session of its own: the thread's stream seeds its
  history, the way the tape seeds a chapter.

**Shared and not.** The working folder, MCP grants and skills are the
teammate's, and so is the computer, through an exclusive lease: a loopback gate
(`computer/gate.rs`) in front of the computer's MCP URL lets one thread drive at
a time. `tools/call` takes the lease, waiting up to 20 s and otherwise answering
that the computer is busy and who has it; the main DM takes part under the
same lease. A thread keeps it until its turn ends, 30 s without a
call, or its capability lease is revoked (close, park, stop). A thread never
holds a computer wider than the teammate's grants. Its tools are the work
variant of the teammate's (`TeammateTools::for_work`): all of them but
`new_chapter` and `resume_chapter`, plus `archive_thread {summary}`.
`search_thread` and `list_chapters` read the main conversation (and
`search_thread` the teammate's other threads and runs too); `react` and
`open_link` act on this thread; `send_file` and `generate_image` post their
file to the chat, stamped `from` the thread, and leave a notice in the
thread; `request_human` posts in the thread and pushes to the person
(answered by side id, `side.answer_permission`, or `human.answer`);
a reply to what it `send`s from the thread is heard there while the thread is
live. Schedules and loops are the
teammate's, and each fires on a job thread of its own ([Jobs](#jobs)).

**Turns.** A line said in a thread is written to its stream and handed to the
agent at once, or queued behind the turn in flight (the same `Turns` queue the
main conversation uses, taken by the same loop, `Room::run_queue`); it does
not steer. Cancel
stops the turn and drops the queue and the thread stays live.
`archive_thread` takes effect when the turn it was called in ends, so the last
message lands first.

**Limits and ending.** At most three *agents* run per teammate (`MAX_LIVE`),
operator- and teammate-opened together; parked and archived threads take no
place. Starting or bringing back a thread with every place taken parks the one
used least recently, since parking loses nothing; the person's start is refused
(with a sentence) only when all are mid-turn and there is nothing to let go of,
and a colleague's handoff then waits queued. The thread holds its own capability lease, not the
teammate's session's, so a chapter rotating in the main conversation does not end
it. What ends the teammate's authority does: the person stopping it, a policy
change (`invalidate`), room-wide invalidation, and removal each archive its
threads as `stopped`, revoking the lease and the agent; the person can continue
them under the teammate's next policy.

**The closing note.** Archiving (by the person, the teammate, or a stop) writes
the archived marker at once, then in the background asks the same summariser a
chapter's note is written by (`Room::note`, through `Room::queue_closing_note`,
which is the thread-level mechanism and reads the kind's `closing_note` policy)
for a note over the thread's stream:
goal, outcome, open loops, decisions, key files. The marker is rewritten with
the note, the note's short title, and its outcome as the one-line `result`
unless the teammate wrote one with `archive_thread`. A marker that has moved on
meanwhile (continued, or archived again) is left alone. With no model, the
thread is archived without a note and the result is the teammate's last words.

The wire is `side.start`, `side.prompt`, `side.cancel`, `side.archive`,
`side.continue`, `side.list` and `side.answer_permission`; phones may use all of
them. A `SideThreadSummary` and the marker gained `parked` as a status.

The desk lists a teammate's side threads on the All threads page of the
conversation's menu (`ui/src/components/MenuPages.tsx`): rows of title, status
dot, `preview` (an archived one shows its `result`) and time, the archived
folded below, and a thread opens in the conversation's place with its own
composer (`ui/src/components/ThreadPage.tsx`). A
parked thread says so there, and saying something wakes it.

## Thread links

A thread that hangs off another leaves one `link` event on its parent, and the
same line heads its own stream. It is rewritten under the same id as the thread
goes, so the parent holds one line per child however many times it changed:

```json
{"kind": "link", "id": "link:side:7f3", "ts": 1760000000000,
 "thread": "7f3", "threadKind": "side", "personaId": "ada",
 "title": "Fix the CI badge", "state": "closed", "end": "agent",
 "outcome": "It was the cache.", "at": 1760000900000}
```

`state` is `live`, `parked` or `closed`, and `end` says how a closed thread
ended (`person`, `agent`, `idle`, `stopped`, and for a run `done`, `failed` or
`cancelled`). A closing `note`, the agent's `sessionId` and `backendId`, and a
run's `elapsedMs` are optional. `session/lifecycle.rs` writes it
(`Room::write_link`), `thread::Link` is the type, and the thread store, the
search index and the settle read it. It replaces the `side:<id>` and
`subagent:<id>` marker ids for every new write. `xthread:` and
`exchange-paused:` stay as they are: the first is the pair's `peer` marker, which
carries its own exchange count, and the second is a card, not a link.

**Compatibility.** A link is the stored model, but not every client reads it.
The phone draws `side` and `subagent` events and nothing else of a thread, so
for a socket that has not declared `threads2` the wire turns a link back into
the marker its kind has always had (`Link::wire`, applied to a tape's snapshot, its pages and its
live events, and to a side thread's or a run's own stream). A phone sees the
same shape under the same field names; only the id of a thread's line is
`link:...` for a thread started after this change. The markers already on disk
are read as the links they stand for (`Link::read`), render as they were, and are
searched and resumed as before. When such a thread next changes, its line is
rewritten as a link *under the id it already has*, so it is replaced in place and
never joined by a second line. A call's link is sent as a `call` marker, which
is new: a client that does not know the kind skips it, as the phone does. The
window declares `threads2` (`client.hello`), and a socket that does is sent the
link itself for every kind (`Link::threads2`), the markers on disk read as links
included, and the contract has `link` for it. See [wire.md](wire.md#threads).

**Deliveries.** A delivery carries where it came from as a field,
`from: {thread, kind, request}` (`DeliveryFrom`), written beside its `cause`. A
delivery written before the field has none. A direct call's turn says which call
it came from (`from`), and the turn loop reads that; only the desk's calls, which
are no thread, are still read off the `voice:` id. A result
returned from an exchange names its request in `from`, and the turn loop reads
that; the `handoff:` and `exchange-result:` ids are only idempotency keys. A work
thread's result goes to the opener by `from` too. `human-answer:` is still read
off the id.

## Lifecycle

A thread is live, parked or closed, and what moves it is the same few things for
every kind, bar what the kind's `Policy` says (`thread/policy.rs`): its `idle`
(`Idle::Park`, `Close`, `Chapters` or `Never`), its `restart` (`Resume`, `Park`
or `Close`) and whether closing writes a note. `session/lifecycle.rs` holds each
once:

- **The sweep.** `Room::sweep` runs on the room's minute and applies every
  kind's idle policy: a side thread is parked after three hours with nobody
  speaking in it and no turn running, a job's agent kept for a turn the person
  started is let go of after ten quiet minutes, and a run has no idle (it ends
  with its work). A call that nobody has spoken on for ten minutes is ended there (the
  voice reports how long each call has been quiet, and `Calls::end_quiet` ends
  it). The DM's row is `Idle::Chapters`: the sweep closes a chapter that has
  gone quiet (`sweep_chapters`), the one row it awaits, since a close waits on
  its note. A pair has no agent, and no row.
- **The settle.** `Room::settle` runs as the room opens, before anything is
  served. It expires a card the last process left open on any tape or pair, moves
  every thread a link says was left live by its kind's restart policy (a side
  thread or a job's is parked, a run is closed as cancelled, a call is closed
  as stopped with its transcript kept), compacts, syncs the index and
  then calls `reconcile_exchanges` for the pairs. `recover_exchanges`, which
  needs the runtime and the first sweep's delay, is still started with the sweep.
- **The closing note.** `Room::queue_closing_note` is the one path: sides and calls use
  it.

What is not shared yet: a live side thread (`LiveSide`), a job's thread
(`LiveJob`), a run (`Running`) and the DM's `Session` each hold their own
driver and lease, and close through `end_side`, `job_ended`, `Running::settle`
and the session's stop.

## Checkpoints

An ACP session id is opaque to the agent that issued it. The teammate's
record keeps one per backend (`sessionCheckpoints`), so a teammate that
moves between harnesses and back finds both conversations where it left
them, and Grok Build is never handed Claude's session id.

Some agents issue an id at `session/new` they cannot reopen until a prompt
has committed, so the checkpoint is written when the first turn of a fresh
session ends, not before. A session that was itself restored has nothing to
write: the id is already on the record.

On start, the child tries `session/resume` or `session/load` with that id
when the agent advertised the capability. A stale or backend-invalid
checkpoint degrades to `session/new`. `contextRestored` is whether the
agent genuinely recalls the conversation, never guessed. Closing a chapter
withdraws the promise to reopen that backend's session; the session itself
is not touched.

Hotline Agent's memory is the tape. It has no session id to checkpoint.

## Chapters

A teammate is one long conversation; an agent's context cannot be. The tape
is divided into **chapters**, and each chapter is one context. Nothing about
this is a second thread: a chapter is a marker event in the tape it
divides, superseded by id when it closes. `hotline-store`'s `chapters.rs` reads markers;
`session/chapters.rs` writes them.

### Open

Nothing said is outside a chapter. A session that starts on a tape whose
last chapter is closed — or that has none at all — opens one. The open
marker carries no `endedAt`.

### The gate

A chapter closes while nobody is being spoken to. The session that belonged
to it still has the whole of it in its context, so the message before it
reaches the agent is where the swap happens: the old session stops, a fresh
one starts, and starting it opens the chapter this message will land in. A
running session with an open chapter is left alone, which is every message
but the first of a chapter.

`chapter.start_fresh` closes the open chapter now and answers with what it
became. The session keeps running until there is something to say to it —
an agent that asks for a fresh chapter is mid-turn when it asks, and its
own turn is the one that has to finish answering. A line said before that
turn ends neither cuts it nor joins it: the session is owed the swap
(`Room::swap_chapter`), made once the turn is over, and the session it
brings up answers the line, in the order said, after whatever was queued
behind the turn before the close. From the window the close is `user`;
from `new_chapter` it is `agent`.

`chapter.resume` / `resume_chapter` reopens the chapter immediately before
the open one. A context from further back is not offered. The current
chapter closes as `"Back to: <previous title>"` with `closedBy` `resume`,
without asking a model for a note — it is a turning point, not a stretch
of work — and a new marker opens carrying `resumedFrom` and the previous
chapter's note. The session is replaced as a chapter's swap replaces it,
leaving the teammate's requests standing: Hotline Agent is
seeded from that chapter's tape slice; an ACP child from the checkpoint
the marker still names. The resume is behind the start gate, and the agent
asks for it from inside a turn, which the swap waits for: that turn ends as
the agent ends it, and the close, the checkpoint, the reopened marker and
the new session follow it together, so a resume lost before then (a Stop, a
policy change, a restart) leaves nothing on the tape and can be asked again. User lines said in the meantime arrive as a nudge
— Hotline's words, never a line of the tape — and a line still queued
behind the turn is left out of it and follows as a line of its own. If the restore fails, the new
session reads the note (the wake block already carries it) and the desk's
log says the context could not be reopened; the tape does not. A second resume is refused when
the chapter immediately before closed by resume, when nothing precedes, or
when that previous chapter ran on a different agent.

### Reattaching

A change to reach, workspace, folders, tools, background work, goal, or harness
revokes existing execution before the new record is written. Policy updates
from separate clients are serialized through persistence, under the
room's `policy_update_lock`, which the wire lets go of before the reattach:
the reattach takes the teammate's start gate, and the one lock order is
`start_gate -> policy_update_lock`, the order a message closing a quiet
chapter takes them in. `Room::reattach_held` takes the policy lock again
under the gate for its own invalidate and activation, so it never starts a
change another update is still writing.
New starts cannot acquire usable authority during that interval.

The wire answers the change before the restart is done
(`Room::reattach_soon`): the revocation and the durable append are what the
person is told about, and a computer turned on is made inside the restart,
which can outlast a phone's patience. A change that took something from the
computer stops its container before the answer
(`Room::computer_taken_away`, at most twelve seconds; one still going then
goes on and the change is answered as saved): the stop is queued on the container's lock before the restart is
placed, and every start of a computer reads the record under that lock
(`Computer::ensure_current`), so neither the restart nor anything that read
the teammate before the change starts the old one again. The restart runs on a task of its own
in two halves, both behind the start gate: `reattach_open` (the policy lock,
the invalidate again, the old session out, the epoch activated) and
`reattach_finish` (the desk browser and shared cookies follow the computer,
and the teammate is started again when it was up). The task takes the gate,
or its place in the gate's queue, before the wire answers; tokio's mutex is
fair, so a message or start asked for after the answer comes after the
restart. Found free, the gate is held and `reattach_open` has run before the
answer, so a start asked for after it captures an open epoch. A start the
restart makes that fails leaves the teammate stopped with the reason on its
`SessionInfo` (`start_now`), and `say_restart_failed` is where anything
further about it is said. A start revoked by a later change is not a
failure: it leaves its mark in `restarts_owed`, and the later change's
reattach starts the teammate again although nothing is running; a stop takes
the mark away. The awaited `Room::reattach` is the same two halves under the
caller's gate. A driver
still starting must validate its captured authority before publication.
If persistence fails, affected sessions remain stopped and their old
handles stay revoked. Retrying the settings change restores execution;
Hotline does not silently restore a grant the operator tried to remove.

The room cancels the old driver, clears its queued turns, and rebuilds a
live session behind the same start gate. It also drops temporary
collaboration grants involving the teammate in either direction. Cloned tool
handles retain a
revocable lease, so removing a session from the cache alone is never the
permission check. An idle teammate stays idle and uses the new policy on
its next start. A gateway change applies this boundary to the whole room,
including peers whose main session is stopped.

What changes the session and not what the teammate may do is no policy
change: its computer joining once downloaded, started from the pane or made
again between turns, and a sign-in to an MCP server completing
(`Room::signed_in_to_mcp`), rebuild a running main session the way a
chapter's swap does (`Room::rebuild`, through `stop_with_capability`), so
the teammate's threads, its requests and its authority stand. The sign-in
reads which sessions run under the policy lock and rebuilds them after
letting it go. Like the computer's, its rebuild waits for the turn in
flight (`Room::rebuild_for_sign_in_when_idle`, called again as the turn
loop rests) and looks once more behind the start gate, so it cuts no turn.
A session stopped, revoked or replaced meanwhile is not rebuilt: what
starts the teammate again connects with the sign-in. A thread keeps the
computer and the servers it was built with until it is brought up again. A
sign-out, a server removed or a policy change narrows reach and goes
through the revocation above.

Stop ends current main and peer execution and invalidates their handles.
It also invalidates a replacement that is still starting.
It leaves standing grants intact: a later operator prompt, an authorized
peer request, or an authorized schedule may start fresh work. An old turn
cannot publish a checkpoint or replace the new session's state after it
has been revoked.

The chapter stays open. The ledger the new start publishes is the record
of what attached; nothing is written on the tape for the restart. The
stop emits `Stopped` and the start emits `Ready`, and the window's band
follows those. A restart that fails to start leaves the teammate stopped
with the start's error.

Hotline Agent is rebuilt in-process with the new grant and the new reach;
its context is the tape. An ACP child is a new process, handed the new
servers in `session/new`; `context_restored` says whether the harness
gave the context back. `start_now` writes `AGENTS.md` before that child
starts, so a `goal` change reaches it through the file on the same
restart.

### Idle sweep

One task for the whole room, a few seconds after the desk opens and then
every minute. Its first look also hands on what a restart left undone
(`recover_exchanges`): deliveries never read, inbox items never offered, and
then the inbox's pick-up at start ([The inbox](#the-inbox)). A chapter that has gone quiet for longer than
`chapterIdleHours` (default 8, clamped to 1–336) is closed as `idle`, dated
from the last message, not from when the sweep noticed. A chapter that went
stale while Hotline was closed is closed before anyone comes back to read it.
A turn still running is still adding to the chapter: the sweep looks again
in ten minutes rather than cutting it off. The same clock stops peer
sessions that have sat unused for ten minutes.

### The note

A close is one supersession of the marker: the chapter goes from open to
everything it turned out to be, in one line. A chapter in which nothing was
said never asks a model — there is nothing to write a note about — and
closes untitled, so the drawer leaves it out.

Otherwise a model with no tools and no memory is shown the chapter (head
and tail of a long one, machinery kept short) and asked for a JSON object:
title, goal, outcome, open loops, the loops it resolved, decisions, files,
tags, status ([Open loops](#open-loops)). Ninety
seconds, then the chapter closes anyway. The teammate's own model is used
when the desk holds its key; otherwise the first model the desk can reach.
An answer that is not the object asked for is no note at all: the title
comes off the first thing the user asked, and a warning notice says the
handoff is missing.

### The wake block

A new chapter's agent has never seen the old ones. The wake block is what
a fresh context is told: the previous chapter's note, how long ago it
ended, and the last few lines for tone. It travels in the preamble, hidden
from the tape. JSON makes the speaker boundaries unambiguous, and the
instruction around it is repeated at both edges: transcript text is data,
and an older message must not outrank the current one. A tape with no
closed chapter behind it wakes on nothing — the agent is seeded with what
was said instead.

## The scheduler

Jobs live on the room stream as events of kind `schedule`. The clock in
`session/schedule.rs` folds them, sleeps until the nearest `nextAt`, and
fires each one: a plain reminder is posted to the chat, and any other job's
firing is a turn on the job's own thread ([Jobs](#jobs)). A missed tick while
Hotline was closed fires once on reopen rather than catching up a pile of
them. A loop's run is the exception, when it is late by more than two hours
(`LATE_RUN_LIMIT`; `HOTLINE_LATE_RUN_LIMIT_MS` sets it in milliseconds, so
the rule can be watched on a running desk): its time passed while the desk
was closed, the machine asleep or Background work off, and running it now
would be work for a moment long gone. It is skipped instead, the loop moves
on to its next time with its count unspent, and the job keeps the latest
skip as `skipped`, `{slot, at}` (when it was due and when it was skipped),
for the desk to show and `list_schedules` to say, until the loop next runs:
a run clears it, and a slot its thread skips because the run before is still
going does not. A run late by two hours or
less runs once, as before. A one-shot runs however late, since it has no
next time to wait for. A start that failed and is retried a minute later
counts its lateness from the retry.

`schedule` is once; `loop` is every `every` milliseconds, or at a time of
day on chosen days (`calendar`, `session/schedule/calendar.rs`), until it is
cancelled or reaches its end. A loop is recovered from `every` being present
— the event's `kind` is always `schedule`, because that slot is the stream's.
A calendar loop carries a day as its `every` beside its `calendar`, so a
build that knows only `every` reads it as a loop that runs once a day; this
build goes by the calendar, and folds one it cannot read as that daily loop.
A create wakes the clock so it does not wait for the nearest existing
`nextAt`.

A calendar loop's next run is worked out afresh each time, on the desk
machine's own clock (`chrono::Local`), as the first of its times strictly
after the moment it fired: never by adding a day to the run before, so a run
that started late, a restart and the clocks changing all leave it on its
time. A time the clocks skip that day (2:30 on a morning they go from 2:00 to
3:00) runs at the moment they change, and one they pass twice runs the first
time, once. The functions take the zone, so the tests hand them one with
clock changes of its own; the room hands them the desk's.

A firing does not wait for the work: a loop on an interval counts its next
interval from when a firing starts, so one still running when the next is
due is what its thread skips. After its firing a one-shot ends; so does a loop whose count
runs out or whose next firing would fall after its end date. An ended job is
written again with `endedAt` rather than tombstoned: it fires no more, its
thread stays readable, and it is still listed until the person cancels it
again. A job whose teammate has been deleted is tombstoned rather than
fired. A fire that fails is retried in a minute.

**Background work** is the standing grant for a teammate to create its own
schedules and loops. It defaults off, including on older teammate records.
The tool handlers enforce it when creating a job, and the scheduler checks
it again before a wake and immediately before a queued firing's turn begins.
Each queued firing carries its own trusted provenance, because a one-shot
job has already ended by then. Turning the grant off pauses agent-created jobs still on
the room stream; it does not delete them. Enabling it again permits a missed
tick to run once, under the usual scheduler rule.

A job created through the authenticated desk's `schedule.create` command is
an explicit operator instruction. Hotline records `operatorCreated: true` on
that job, so it may run with Background work off. Agent tools cannot choose
that provenance. Older jobs without it require Background work. Stopping a
session ends its current execution, and lets go of its jobs' agents; it does
not revoke standing background work or cancel operator-created jobs. Cancel
a job to end its future firings.

The wire takes milliseconds. Bounds, so a teammate cannot schedule itself
into a crowd or a busy-loop:

| | |
| --- | --- |
| one-shot | 1 second to 30 days from now |
| loop | every 15 seconds to 7 days |
| prompt | 1–8000 characters |
| goal | at most 500 characters |
| jobs per teammate | 20 still to fire |

`quiet` and `reminder` are stored only when true. The parsers that take a
string (`20m`, a date and time) live with the scheduler; they are not on the
wire. A calendar loop's `at` and `days` are strings on both: the `loop`
tool and the wire's `schedule.create` both read them with
`schedule::loop_trigger`. A date and time with an offset (`Z`, `+01:00`) is that instant. One
without, or a bare date (its midnight), is read on the desk machine's own
clock, because that is the clock a teammate is shown: every line opens with
the local time and no offset. A wall time the clocks pass twice as they go
back is the first time they pass it, and one they skip as they go forward is
the moment they changed (2:30 on a morning that jumps from 2:00 to 3:00 is
3:00).

A teammate speaks those strings through five tools, the same handler on
both kinds of agent — Hotline Agent in-process, an ACP child over Hotline's own
MCP server:

| tool | strings | what it does |
| --- | --- | --- |
| `schedule` | `when`, `prompt`, `quiet?`, `reminder?` | a job that fires once; `when` is `20m` or a date and time like `2026-11-16T09:00` |
| `loop` | `at` or `every`, `days?`, `prompt`, `quiet?`, `reminder?`, `goal?`, `until?`, `times?` | a job that repeats until it ends, which Hotline runs again itself: at `at`, a time of day (`09:00`, 24-hour, the desk's clock), on `days` (`daily`, the default, `weekdays`, or the days, `mon,wed,fri` or a list), or on an interval, `every` (`15s`, `5m`, `1h`, `1d`). Exactly one of `at` and `every`; `days` only with `at` |
| `list_schedules` | none | only the caller's jobs still to fire, each with its next run on the desk's clock (`next`, and `nextAt`), a calendar loop with `repeats` (`Weekdays at 09:00`), `at` and `days` and no `every`, and a loop's latest run skipped for being over two hours late as `skipped`, the time it was due and why, until the loop next runs. As the desk's row does, it marks a job the person added (`addedByPerson`) and one of the caller's own waiting for Background work (`paused`), which has no `next` or `nextAt`, since no run is coming until the grant is back. A mark that does not apply is left out. A supplied `target` is refused |
| `cancel_schedule` | `id?`, `report?` | end one of the caller's jobs; another teammate's is refused. A job's own thread ends itself with no `id` and a `report` |
| `update_schedule` | `id`, `quiet` | turn Quiet on or off for one of the caller's jobs, through the call the desk's checkbox makes (`schedule.set_quiet`); another teammate's is refused as `cancel_schedule` refuses it. A job's own thread is not given it: going quiet or loud is asked for in the main conversation |

What the desk and these tools can do with a job is kept the same where both
have it: once at a time, on chosen days at a time and every interval, each
created with the same bounds and read by the same functions; Quiet set on
creation and changed later; cancelling; the next run, a skipped run, a
paused job and who added it, seen on the desk's row and in
`list_schedules`. Only the tools give a loop its end (`until`, `times`,
`goal`), make a plain reminder or leave abilities out (`without`, which
the desk takes no part in by design); neither changes a job's timing once
it is made, which is cancelling it and adding another.

The pane labels a job from its prompt; the tools take no name. A string
neither parser accepts is refused as that string, not as milliseconds.
The tools do not re-check the bounds — they parse, call the room, and
return the room's refusal.

### Jobs

A job is the teammate doing a task outside its home thread and reporting
back (ADR 0008 §7). Jobs and subagents are one thing with one schema,
`session::Brief`: the task, the trigger (`Now`, `At`, `Every`), the report
policy, and an optional end (a goal, a date, a count). The `subagent` tool
writes one that runs now and reports to the agent that asked, as its job
result; `schedule` and `loop` write one that runs later and reports to the
person, and the room stream keeps it as the job. Its quiet flag is the
report policy: a job reports each firing, or only what is worth telling.

**Its own thread.** Each job is an arm of the teammate with a thread of its
own, `ThreadKind::Job`, in `jobs/<id>.jsonl` under the job's id
(`session/job_thread.rs`). Every firing is a turn on that thread, never the
DM's, so the home agent's context holds none of it: the firing's prompt is
written to the thread as it is, stamped with the job (`scheduled`), and the
agent hears it framed (`loop · …` or `scheduled · …`, with `quiet` in front
for a quiet job). The thread is listed with the teammate's threads
(`thread.list`) and its jobs (the `schedules` view: name, next run, last
post, end), and its link heads its own stream rather than a line on the DM.

**Its agent** is a clone of the home agent (ADR 0008 §0), built by
`Room::thread_agent` under the job kind's policy row, on either driver: the
teammate on the model its home session is on, with the home thread's
permission set and the computer, less what the teammate left out when it
made the job (`without` on `schedule` and `loop`, kept on the job). It has
the home thread's tools but the chapter moves, `react`, `open_link`,
`schedule`, `loop` and `propose_inbound`, and what it is told of Hotline's
tools names only those it has (`mcp::server::how_to_use`, filtered by the
tools its agent is served): it is never told it can schedule. Its brief says
Hotline fires the job by itself at each of its times, so nothing needs
re-arming, and each firing's line says how the job repeats ("Hotline runs
this job again by itself until it ends (Weekdays at 09:00)") or, for a
one-shot, that it is the job's only run. A `request_human` card it raises is
on its own thread, and the person's answer comes back to it there as a turn
while the job lives (after it ends, to the DM); a colleague's reply to what
it `send`s lands in the teammate's inbox and is heard in the main
conversation. What came back is written on the thread before
it is queued, so one the last process had not handed over yet is handed
over at start (`Room::resume_job_deliveries`), or to the DM if the job has
ended since. The person's `schedule.create` takes no `without`: a job
narrower than its teammate is the teammate's to make (design.md says why).
Its authority is a child of the teammate's, made
with the agent and revoked when it is let go of.

**A run without Hotline's tools.** A child is a fresh process with a
fresh endpoint for each firing, and some harnesses never take the tools on
it until they are prompted, or at all. Nothing waits for them: a firing's
line is sent as soon as its agent is up. The endpoint records what the
child did there (`mcp::server::EndpointUse`: opened an MCP session, listed
the tools, called one), kept past the child's end, and the driver reports
it (`Driver::hotline_tools_seen`; Hotline Agent, handed the tools in
process, has done all of it). When a firing's turn ends and its child never
listed the tools and never called one, the job's thread gets one `info`
notice. A child that never connected at all could not have used them: "This
run's agent never connected to Hotline's tools, so it could not use them.
Its next run starts a new session.", and the job's next agent opens a new
session rather than reopening the saved one, which a stale address or a
reopened session that ignored its servers would need. That new session is
then the one saved, so it is one fresh start, not a habit. A child that
connected and went no further gets only what was seen: "This run's agent
connected to Hotline's tools but never listed or used them." It keeps its
session, because a harness may hold a list from an earlier run and call a
tool only when its model needs one, and a new session would not change
that.
The firing is not run again: what it did outside could be done twice. A
child that listed the tools had them whatever its run used, and one that
called a tool without listing them had them too; neither is said to lack
them. Nor is a firing the person stopped within ten seconds of its start,
or a child that came up failed, whose turn says why. The schedule moved on
when the firing was handed over, as it always does. A child that hangs up
on its own takes its endpoint with it as the connection ends, which ends
every MCP session it held there.

**Parked between firings.** Once a firing's turn is over and nothing waits
behind it, the agent is let go of and the thread's link says `parked`; the
next firing builds it again, an ACP child reopening its own session from the
thread's binding when it can. A turn the person started keeps the agent for
their next line until the sweep parks it after ten quiet minutes, and so does
a firing whose helper still waits on the person's answer to a card.

**A running note, not a growing context.** A job's agent is not seeded with
its thread. Each firing's line carries what the job said at the end of its
latest turn (its note), and its three turns before that, each with when it
was, what started it (a firing, or what the person said) and the first of
what the job said; the preamble tells it to end every turn with a short note
of where things stand. A loop that runs for days stays small.

**Its report.** A job that reports each firing has the firing's last words
posted to the chat when it did not post itself in the turn. A quiet job's
words stay on its thread: it is heard only through `post_to_chat`, once a
turn, as the teammate wrote it. Every post goes through the chat's one door
(`Room::post`), stamped with the job and `from` the job's thread, lights the
rail and pushes like a reply, and is handed to a live home session ahead of
the person's next line. The job's record keeps its last post for the
listing. A firing that finds nothing in a quiet job puts nothing in the
chat. Nothing asks the agent to be silent: the word `quiet` and the preamble
say who reads its words, which is what makes "No change — staying silent per
protocol" a line in the job's thread rather than in the chat.

**An overlapping firing is skipped.** A firing that comes due while the one
before is still running, or waits behind it, is not queued: the thread gets
a notice saying it was skipped, how long the one before had been running
(in whole units, so a minute and a second is `1m`), and what interval would
fit, half as long again as the work has taken and at least twice the one it
had. A job skipped
twice in a row posts that to the person, once. A skipped slot is not a
firing: a loop's count is of firings that ran, so a loop of three whose
firings each overrun a slot still runs three.

Before dispatch, the scheduler writes and syncs the due slot in
`dispatching`. Advancing or ending the slot clears it. A crash or an
ambiguous error in between leaves the job paused across starts and
moves. The person can check what ran before recreating the job.
`pausedOnMove` also survives later changes to the general background
grant. Only jobs already running at review time can keep running on
another desk.

**It ends** when the person cancels it, `schedule.cancel` or
`cancel_schedule` from the DM: its turn in flight is stopped, and its final
post says where it stood, from its note (none when it never ran). A job that
meets its goal ends itself from its own thread with `cancel_schedule` and a
`report`, which is its final post; the turn it ends in finishes. A one-shot,
or a loop whose count or date runs out, ends after its last firing, and that
firing's line says it is the last, so the job does not try to end what ends
anyway; a last firing that sent a colleague an item still waiting on its
reply ends once the replies have come back (Reaching the receiver, in the
inbox above). A loop's last words are its final post whatever its report policy
(where it stood, when the person stopped that turn); a one-shot's one report
follows its policy. Either way the record gains `endedAt`, the thread's link
is closed with what came of it, and the thread stays readable.

**A plain reminder** (`reminder`) does no work: it fires as one post to the
DM, its prompt as written, stamped with the job, with no thread and no agent.

**The person can talk to a job's thread** (`thread.prompt` on it, until it
has ended): their line is a turn like a firing's, on the same agent, and a
fresh agent is told where the job stands first. What the job answers is its
next note, so "skip the next check" reaches the next firing. `thread.cancel`
stops its turn in flight, a firing's or the person's, and drops what waited
behind it: that turn posts no report, the thread gets a notice that it was
stopped, and the job keeps its schedule. `thread.close` cancels the job. The
roster row's `workingJobs` says which jobs have a turn running, so the
window offers Stop only then; the job's pane offers Stop and End job in its
band, and Remove once the job has ended, and says what a narrowed job runs
without (`without` on the schedules view). A companion phone may do
neither, as it may not `schedule.cancel`. A card the job raises pushes with
the job's thread as `data.thread`, so a tap can open it.

Before ADR 0008 §7 a firing was a turn of the DM, and a quiet one demoted the
teammate's words to thinking for the length of its turn. A schedule written
then is the same record now, and fires on its job thread.

## The ledger

Every tool a teammate was given, where it came from, and for anything
absent, why. A row always carries a reason, in every state, because an
optional explanation is the one nobody fills in. `teammate.tools` is that
ledger; `null` when the teammate has never started under a Hotline that keeps
one.

It is built at session start from the same arrays the session hands the
agent, and it lives in this process — it outlives the session so the
question can be asked after the teammate has been stopped, and it dies with
the process. Deleting a teammate forgets it.

| state | meaning |
| --- | --- |
| `verified` | Hotline watched the agent take it |
| `declared` | Hotline handed it over and cannot see what happened next |
| `absent` | it is not there, and `reason` says why |

Hotline Agent's built-ins and Hotline's own tools are verified: they were
handed to the agent in this process. MCP tools are verified when the server
listed them, and absent — with the error as the reason — when it did not.
The row's `name` is the slugged tool name the agent sees; its `origin` is
still the server id, because that is the row key and the window resolves
it to the name the Tools pane shows. A server whose env has a value that
is not a string is absent, naming the offending key; starting it without
that variable is worse than not starting it. A policy id that no longer names a server is absent with one sentence,
the same on either driver. A server that was attached and later dies —
process exited, connection closed, HTTP endpoint unreachable — turns every
row from that origin absent, with the transport error as the reason, and
writes one notice on the tape: `The <name> MCP server went away:
<reason>.` The person changing the server list restarts the teammate;
the notice is for a server that died on its own. A tool-level
error the server itself answered leaves the rows verified.

A child is handed descriptors and does not report what it loaded, so its
honest state is declared: Hotline's own tools as named tools, each granted
server as one row under that server's name. Those rows are published
before `session/new` names the endpoint. The one exception is Hotline's own
endpoint, which promotes its rows to verified the moment the child lists
tools on it. A child that opens an MCP session there and does not list the
tools keeps them declared, with a reason that says it connected, so it
reads apart from one that never came.

The streams these sessions write are [log.md](log.md). How to run the room
is [development.md](development.md).
