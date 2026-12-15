# Live calls

Calling the desk opens a call thread on its team lead, with that teammate's
own voice front, model and grants. The lead looks up the roster itself, answers
briefly with names and current work (or idle), and puts the person's words for a named teammate in its inbox with `send`,
`wants: work`, then says whose inbox it is in. That is all the front sends: its
`send` is described to it as a titled job alone, and a question, a note or a
check for a colleague goes through `tell_teammate` to the lead's own session,
which asks or tells them from its inbox. No dispatcher runs for that routing. A direct
call to the lead remains an ordinary teammate call, without the desk's routing
grant. Hanging up, holding or interrupting speech does not cancel work already
started.

Without a lead, the desk retains its fallback call assistant and bounded
handoff, conversation and schedule tools. There is no `desk_command` or path
from these tools into the wire command table. Its transcript belongs to that
call, never a synthetic teammate tape. Both prompts read the optional
`personName` room setting; the fallback front also receives the roster.
Historical dispatcher tapes remain private to owner seats.

## Wire contract ledger

| Entry | Compatibility | Enforcement |
| --- | --- | --- |
| `voice.call_start` | Optional `personaId` selects a teammate; omitted selects the desk. Optional `streamAudio` enables progressive sentence audio. | Owner/local desk only. Validate target before replacing an existing call. Echo the target; reject reuse with a different target. |
| `voiceDirectCalls` capability in remote hello and `voice.status.capabilities` | Additive; clients require it before sending a target. | A client must check the echoed target to avoid an older desk silently routing the call to its dispatcher. |
| `voiceListenWhileThinking` capability; `state.listening` | Additive; `listening: true` appears only on a direct call's `thinking` once the person's words are with the teammate, and is omitted otherwise. On Turn by turn, `speaking` lasts only while the teammate's speech is being synthesised and sent: a reply with nothing more in flight rests the call in that `thinking` though the reply or its turn is still open, and more of it says `speaking` again. An older client ignores the flag and keeps the microphone shut while thinking. | The desk accepts an utterance whenever no earlier one is still being taken, so the flag only tells a client it may listen. The desk client listens through it, and through a `speaking` that follows it until sound arrives, never while a Turn by turn reply plays; it listens again once the reply has played, receives the core's single waiting clip, and does not play over the person while they talk. |
| `voiceFront`, `voice.status.liveSelected`, `voice.call_start.mode`, reply `front` | Selection is separate from availability. Omitted mode follows Settings; `front` requires live and `pipeline` is an explicit choice of Turn by turn. A missing front never authorizes automatic Turn by turn. | Owner/local desk only. The selected mode is enforced before a call is created. A live call refuses all Turn by turn inputs, including after failure. |
| `voice.front_audio` `{callId,seq,data}` | Microphone PCM16 little endian, mono, at the negotiated `inputRate`, at most 32 KiB, base64. `seq` rises (gaps are allowed: a dropped frame is just lost audio). Chunks of about 20-100 ms are the intent. | Never waits: a front still connecting, or whose bounded queue is full, refuses the frame with an error and the client drops it and sends the next. A held call refuses audio. |
| `frontAudio` `{seq,data}` event | The front's speech as PCM16 mono at `outputRate`, in frames of at most 100 ms. `seq` rises by one from 0, so a gap tells the client the desk lost frames. | Only a front call emits it; held calls emit none. A client too slow to read the call's event queue is disconnected, as for clips. |
| `voice.front_barge` `{callId,playedMs}`, `frontStop` event | Barge-in. When the provider hears the person over the front, the desk sends `frontStop`: the client stops and clears playback, then answers with `voice.front_barge` and the milliseconds actually played. A client that detects speech first may send `voice.front_barge` at once. The adapter receives `playedMs` for truncation where supported; the saved notice gives the played time and says which words it covers is unknown. | Owner/local desk. The call returns to `listening`; the teammate's work is not touched. |
| `state.liveError`; older `frontEnded` event | A failed live call keeps its reason in the ended state and its snapshot. The window offers **Call turn by turn** on the same thread. An old `frontEnded` stops the client instead of converting it. | Recovery preserves context and is bounded; a revoked login is never reopened. No Turn by turn call is made until explicitly requested. |
| Front call states | `listening` while the front waits, `speaking` while it has audio going out, `thinking` with `listening: true` while the teammate works (from the moment the front's `tell_teammate` is accepted until the turn ends, as on a pipeline call). A command the teammate leaves running ends its turn at the reply ([running processes](sessions.md#running-processes)), so the call goes `listening` as the reply is said, and while the command runs the call re-sends no `thinking` and the front is given no progress line. `heard {seq,text}` carries what the person said, as the front heard it, and `said {id,text}` what the front said, once its reply is whole, under an id starting `front-`; the teammate's own spoken lines still arrive as `said` under their reply's id, and the desk synthesizes no clips for them: the front says them. | Same `state` events as a pipeline call; an older client sees no new states. |
| `VoiceStatus.directAvailable` | Additive; older desks omit it, so clients fall back to `available`. Desk `available` includes fallback-assistant readiness only when there is no lead. | Direct readiness requires speech and budget, independent of the dispatcher. Owner/local desk seat enforcement is unchanged. |
| `VoiceStatus.replies` | Additive and read-only; absent until a reply has been counted, and an older client ignores it. One entry per model (`hotline/<provider>/<model>`, `acp/<adapter>[/<model>]`) counting the replies a direct call said as `both`, `spokenOnly`, `unclosed`, `untagged` or `rewritten`. | Counted once per reply that reached its end, in `voice-replies.json` under the data directory, written atomically; each count logs one `[voice]` line. One short line with no spoken version, said as written, is not counted. |
| `voiceTextInput`, `voice.status.inputMode`, `voice.call_start.inputMode` | Additive; omission retains audio. A text call echoes `inputMode: "text"` and accepts `text/plain`. | Output-only readiness needs no STT configuration. A retained call ID cannot switch target or input mode. |
| `voice.text` | One finalized device transcript `{callId,seq,text}` per turn on a negotiated text call; optional `silenceMs`, the pause that ended the turn, for the timing line only. | Owner/local desk, opening connection, increasing sequence, pending-turn gate and cancellation remain enforced. Nonblank, at most 8,000 characters/32,000 UTF-8 bytes. No remote STT request or spend. |
| `voice.audio` | Negotiated by `audio/pcm` in the call's input list. Existing WAV/AAC utterances remain available. The final chunk, like `voice.utterance`, may carry `silenceMs`, the pause that ended the turn; older clients omit it. | PCM16 little endian, mono, 16 kHz. At most 32 KiB per chunk and 20 seconds per turn. Sequence and chunk index increase. Empty final chunk commits. No partial transcript can dispatch work. |
| `played` on `voice.interrupt`, `voice.hold` and `voice.call_end` | Optional `{line?, index, ms, clipMs}`: the last clip of a `said` line that began to play since playback last stopped, how far into it the audio clock was (where talking over the reply paused it), and the clip's length; no `line` when none had begun. Older clients omit it and the notice says where playback stopped is unknown, as before; a hold or hang-up without it notes nothing, as before. The phone does not send it yet. | Owner/local desk. The desk trusts the report only to place the cut in what it sent: sentences played to their end are heard, those never begun are not, and a cut inside one is exact only from a voice's word timings, else labelled an estimate ([design/voice-interrupt.md](design/voice-interrupt.md#how-the-teammate-learns-it-was-cut-off)). Ignored on a live front call. |
| `clip` events | Existing independently playable WAV/MP3 clips, increasing indices; last chunk has `final: true`. Native xAI starts with a 200 ms clip, then keeps half-second chunks and the final tail. | Bounded producer channel; cancellation drops provider work and rejects stale output. Whole-clip fallback for other providers/clients. |
| Direct replies | The teammate's own reply, its `<spoken>` version said as it streams: the first message of a turn as it streams, a report when it lands; narration between tools is not said, except a line with a web address, and the last line of a turn that said nothing else after its work, which are written as replies (`session/narration.rs`) and said as replies are. Text before a spoken version is held, and said just before it as a reply with no tags is. Without a spoken version, nothing is said while the reply streams; once it is whole, one short line is said as written, and anything longer is said as the call assistant's rewrite (stored as the reply's `spoken`, counted `rewritten`), or, with no call assistant, a refused Chat budget, a failure or no answer in 6 s, as its opening up to the first code block or table, at most three sentences (counted `untagged`). The call is `thinking` while the rewrite is written. Said text is cleaned for speech. One message is one `said` id and one thread line, closed by an empty final clip. No `delivery` event: the teammate is the voice. | Internal call/turn origin follows queued or accepted steering inputs. Unrelated agent output cannot enter a direct call. A reply to any turn of this call up to the latest is accepted. A partial tag at a chunk edge is held back and never said. |
| Direct call record | A direct call is a thread: its person and voice lines are written to `calls/<callId>.jsonl` behind the call, and the DM carries one `call` marker (`id`, `ts`, `callId`, `title`, `status` `live` or `ended`, `durationMs`, `outcome`) rewritten as the call goes. | Additive; a client that does not know the kind skips it (the phone does). A write never waits on the call's path to the ear. Desk calls with a lead use the same thread record; a no-lead fallback keeps its own call stream without a DM marker. |
| Direct turns | A live call is a layer on the teammate's main conversation (ADR 0008, amended 2026-12-07). The live voice reads the main chat's current chapter (newest 20 messages, each teammate turn with its tools' titles, file names, where a posted line came from, and the handoff note), rebuilt whenever the tape changes, and treats it as what the person is talking about: "that", "redo" and "continue" resolve from it without a lookup. It answers conversation and read-only lookups (`search_thread`, `read_thread`, `list_chapters`, `list_schedules`, `web_search`, `list_teammates`) itself. The desk lead also has the bounded handoff tool described above. `tell_teammate(words)` puts the person's words into the main conversation as their line said on the call, as a brief: their exact words quoted, then the voice's reading set apart under a line saying it is not theirs, scrubbed to one line of at most 600 characters in a `hotline_call_reading` fence; the teammate is told only the quoted words are the person's and that the reading cannot add an action, a recipient or a destination. It goes through the door a typed line uses: steered into a running turn or queued behind it, and answers that the work started, or that the conversation is busy and with what, so the voice can say so. Both refuse, in words the voice can say, unless the person's words are fresh: of their latest turn, at most two minutes old, and not used up by a card that took them or a line given to the voice to say (a result, a card, a notice, the desk's own lines), which uses them up when the reply under way ends, at most 15 s later, or at once (the one rule is in [security.md](security.md)); a line handed to the front, or text a lookup brought back, never starts work in the person's name; a hand-off does not use the words up, so one request can start two pieces of work. `start_helper(title, words)` starts a helper, a work thread of the teammate's that outlives the hang-up and posts its written result to the chat once: said on the call and not pushed while the person is on it, pushed and not said after; one the call takes and then does not say whole (a hang-up or hold before its turn, a voice reconnecting) is made loud and pushed once. `stop(work)` stops one helper by id, `"main"` or `"all"`, only when the person's fresh words carry a stop word, on every front; it reaches the main turn and the helpers a call started, never a thread opened at the desk or a colleague's handoff, and an id is a helper's whole id or at least eight characters that fit one. `check_work()` answers what runs now, from the room; the front's context carries the same, refreshed as it changes. The closing note names what still runs as it posts. The line carries the spoken contract and a pointer to the call's own thread for "like we said on the call". The turn's reply is said on the call once, when the turn ends or waits on its helpers, never its opening acknowledgement; its written result stays whole in the chat. Whatever the main conversation says by itself while the call is up is said there too. GPT-Live has no tools: its adapter reports each delegation's text and the core routes it as this same tool. The front's tools are defined once, above the `Realtime` trait; no adapter defines or reads a tool. The front has no raw MCP or posting tools and no call-assistant delegation loop. Both speakers and the front's tool calls are kept on the call thread. Live speech updates fold under one id and are buffered until completion or a work boundary. What the voice actually says is recorded separately once. An interruption notice says what was heard in full, the sentence cut off with an exact or labelled-estimate cut point, and what was not heard, or, without a playback report, the whole generated line with the stopping point unknown; the next turn receives it separately from the caller’s saved words. A hang-up with a report notes what never played, which the closing note reads. Hang-up ends the audio and the front only: the main conversation's turn and its helpers run on and report in the chat. `remain_silent` lets an incomplete utterance continue; dictation instructions explicitly wait through “draft…”, “say…” and “write…”. GPT Realtime uses semantic turn detection with low eagerness; Grok, GPT-Live and Gemini Live retain provider turn detection and the listening instructions. Real pauses are checked in task-206's scenario pass. Turn by turn feeds each utterance to the shared call-thread occupant with the spoken/written contract, as a turn of its own queued behind any turn still open, never steered into it; the call waits for the turn with the latest words, never an earlier one, and one that ends with nothing said for them says "No answer came back. Check the chat." Each utterance logs where it went ([voice.md](voice.md)). Turn by turn hang-up detaches speech while accepted work finishes; only the in-flight turn automatically posts its completed reply. The room posts a closing note once the thread is idle, then parks it. | Both drivers use the same thread policy and turn runner. Standing grants and the independently revocable thread lease govern work. Live provider failure never silently selects Turn by turn. |

| `voice.call_start.endpoint`, reply `endpoint`, `voice.listen`, `voice.partial`, `endpoint` event | Additive: a client asks, and only a desk that answers `endpoint: true` ends the call's turns; an older desk ignores the field and the client ends turns as before. See [Where a turn ends](#where-a-turn-ends). | Owner/local desk. A call that did not ask refuses both commands. Partial words never dispatch work; only a commit queues the turn, through the same sequence, pending-turn, hold and budget gates as `voice.text`, `voice.utterance` and `voice.audio`. |

Changes to optional fields are additive (R1); routing, streaming and reply
attribution change behavior (R2). Core owns origin and seat enforcement;
clients cannot claim voice origin through a normal session command.

Native xAI API keys support live PCM transcription and progressive PCM speech.
Other providers retain their existing whole-clip adapters. The separate explicit
`xai-subscription` speech choice uses the stored Grok login, resolves fresh OAuth
credentials per request, and retries once after a rejected bearer. It is never
selected automatically and cannot use a paid speech fallback. Provider-side
subscription limits remain applicable.

Progressive xAI output publishes the first 200 ms once one further PCM16 sample
is buffered. It no longer waits for a full second of audio before publishing.
The retained sample keeps the final clip nonempty when the response ends at the
first boundary; shorter responses still publish one whole final clip. Later
chunks retain a half-second tail. This changes clip duration (R2), with the same
WAV format, ordering, final marker, budget and cancellation contracts.

Server logs measure each Turn by turn turn stage by stage, from the pause
the client reports to the teammate's first clip ([voice.md](voice.md#timing)).
Client timing measures the end of capture to playback start. Provider and device
latency still require live measurement; tests establish ordering and
cancellation rather than claiming a particular latency reduction.

## Call assistant metering

The call assistant's model calls spend the Chat budget. Before each completion
dispatch, one hook reserves an estimate of the complete request and output
ceiling, keyed by Rig's `EffectId`; a budget refusal prevents that dispatch.
The same hook handles unary and streamed replies. Each outcome settles only
its own reservation to reported token cost, including attempts rejected and
retried within a turn: the provider bills both attempts.

A provider failure, missing usage, all-zero usage, or a stream dropped before
its outcome keeps the estimate charged, since the request may have been billed.
Tool dispatches do not reserve model spend. A reported cost above the budget
is recorded in full and the paid reply remains available; the next completion
dispatch is refused, whether in this turn or a later request.

## Verification and rollout

The acceptance set remains [the scenario deck](design/voice-scenarios.html).
The [scenario pass record](design/voice-scenario-pass.md) maps every scenario
to scripted evidence and retains each device requirement for Pork Chop and
George. Physical phone behavior is not established by desktop tests.
On a Turn by turn call, the core delivers files from successful write/edit
tool records on the call thread's own work turn, whether or not its agent
calls `send_file`. Live-call work runs in the main conversation, where its
tool lines and files are already in the chat. Up to three files
are individual attachments; larger batches are one compact list with each
file's name, created/edited status, size and Open/Save actions. Explicit sends
on that turn join the same batch, and an explicit send and the same turn’s automatic result
are not repeated. A later correction delivers the updated file. No directory scan or path inferred from prose is used.
Shell commands and tools without explicit file-change records cannot supply
automatic attachments. Scripted real-core tests cover both drivers; real-provider
and physical-device QA remain separate from that evidence.

Headless wire/session tests cover desk compatibility, target validation,
owner/companion boundaries, stream bounds, commit/cancellation and reply
isolation, plus output-only text configuration, sequence/mode/bounds and no STT
spend. Provider protocol tests use local fixtures. Desktop UI tests
cover refused live starts, context-preserving recovery, explicit Turn by turn choice, Turn by turn not listening during playback and listening once a reply still open has played, target pinning and ordered playback, and, with Interrupt by speaking on, a reply paused by a voice, interrupted only by words it did not say, and never by its own echo ([design/voice-interrupt.md](design/voice-interrupt.md)).

Release the core/server and desktop first. Mobile uses capabilities and native
speech-recognition/AudioStream feature checks; older desks and installed runtimes retain
the existing AAC call path. An OTA must not assume a newly installed native
module. Device audio routing and real provider performance need an iPhone
call after rollout.


Turn by turn call threads (S5) detach on hang-up without cancelling the agent. The
room posts a closing note after two minutes and idle queues, then parks the
open threads. Calls close together to the same teammate share this note and
its links to every source thread. Picking up cancels the pending note.
There are no periodic summaries or front Digest. Calling a work
thread or a previous call passes `thread` to `voice.call_start`; its context
and agent are reused. Live-front work does not use the call thread's agent: it
goes to the main conversation, and the closing note never stops or parks it.
Only the turn running at hang-up may automatically post its completed written
reply, as one message, and only if this call has not already delivered a
result or file to chat. Otherwise the closing note covers the late reply.
Over 900 characters or three paragraphs, that post
is a short subject-first summary; a failed summariser leaves a bounded
notice instead. Open the call leads to the full reply. Later turns stay on
the thread unless they explicitly post.
The source-thread title labels posts (untitled calls say “From the call”);
posts and closing notes open that thread, and replying to a post routes there. Silent posts made during the
call never become unread later; posts after hang-up notify as replies do.

## Identity, turn choices and acknowledgements

The live prompt carries the teammate's name and goal/manner, 4,000 characters
of chapter context and up to 32 recent chat lines within 12,000 characters.
It chooses small talk, questions, status, exploration, rundown, work, steering,
dictation, cards and routing itself. State, code and results require a lookup.
Acknowledgements name the request briefly when needed, never a hand-off or a
repeated stock phrase. Replies are short by default; an explicit overview
relaxes length for that answer only, in numbered parts with a check-in.

On Turn by turn, with Settings' Acknowledge while the teammate thinks on
(`voice.acknowledge`, on unless switched off), the desk may say one short line
naming the request in the teammate's own voice while the teammate's model
starts. The person's turn goes to the teammate at once and the line is
asked of the call assistant beside it, so the setting adds no delay; the
teammate's turn is told the desk will acknowledge the request and is asked
for no opening of its own, but only on a turn the line is asked for: with
no call assistant, or on a turn the skip rules exclude, the turn keeps its
usual prompt and the teammate its own opening. The line is said only if its sound is ready
within 4 seconds of the person's last word and the teammate has nothing of
its own to say yet, and it obeys cut-in, hold and hang-up as any clip.
Words said while the teammate is still on an earlier turn, which wait
behind it, are always acknowledged. It is never said on a live call or a
call to the desk
([voice.md](voice.md#acknowledging-while-the-teammate-thinks)).

Under the same setting, a turn that is still quiet 6 seconds after the
person's last word (or after the acknowledgement's sound ends) while the
teammate is running or has just finished a step the call pane shows gets
one short line on what it is doing, in its voice, in place of the 8 second
tone: "I'm searching the web for that now." It is built from the kind of
step alone, never a tool's name or arguments; the call assistant words it
knowing what was already said aloud, so it never opens with "still" or
leans on a line nobody heard, and code drops one that does. Without a call
assistant a fixed line is said for web search, reading, running and the
browser, and nothing for other work. A teammate only thinking gets the tone.
The line obeys cut-in, hold and hang-up, gives way to the teammate's own
words, is kept as the teammate's, and is never sent to the teammate.

A Turn by turn call to a teammate starts its call thread's agent when the
call is placed, without saying anything to it, so the first turn does not wait
for a process to start and a session to open; a call nobody spoke on lets it
go and leaves the thread as it was
([voice.md](voice.md#the-calls-thread-starts-with-the-call)).

`session.update` refreshes running work, the call so far, recent already-said
lines and actual chat posts at turn/tool boundaries and on a half-second
change check. Context is bounded and scrubbed; interruption notices distinguish
generated words from what the caller heard, and an estimated cut point
from an exact one. Small talk stays on the call thread.
Turn by turn streams its own opening and reply, always cutting the first
piece at a clause break once the first sentence passes six words. Ordinary
turns stay quiet while the model responds; only an unexplained silent wait
past 8 seconds with no speech emitted yet plays one warm core-supplied
presence cue, once per turn, unless the desk said what the working teammate
is doing (above). No client repeating chime or canned progress
filler is generated. Before multi-step tool work, the teammate states what it
is doing and a coarse size (*a moment*, *a couple of minutes*, or *a while*)
in its own words and works in silence. Ninety seconds after it last spoke (or
after the cue, on a tool-first turn), the core leaves it one overrun note per
turn, read with its next tool results, which ends no wait and skips no tool
call. On the desk's own recognizer, a pause ends a turn after 1.2 seconds, or
0.55 seconds for a plainly finished English draft ([voice.md](voice.md#calls-from-the-window-on-a-mac)).

A Turn by turn step that fails is either the ears' or the voice's. Only the
ears' failure asks "Sorry, say that again." A voice that refuses to say a
teammate's reply leaves the reply on screen and on the thread, and the call
says so once, as a `said` line naming the provider and its reason (*OpenRouter
refused to speak (out of credit). The answer is in the transcript.*) over the
bundled "I can't speak right now. My answer is on screen." Three failures of
either kind in a row end the call with reason `error`; when the voice's did,
the last line names the provider and reason ([voice.md](voice.md#the-seam)).

`realtime::scripted_front` runs a fixed spoken deck against each live model,
rejecting relay wording and repeated acknowledgements within one call. The
provider runs require explicit test credentials; the checker and local wire
regressions run normally. A speech-to-speech model's audio cannot be filtered
before it is heard: prompt, tool framing and this check are the enforcement.

## Cards during a call

Pending cards are queued by teammate, kind and request id. A live desk call
covers the desk; a direct call covers its teammate. The queue waits while
the person is speaking, an utterance is being handled, output is speaking,
or the call is held or disconnected. Turn by turn clients report local capture
onset and dropped input through `voice.input_state`; live calls use provider
speech-onset events. The desktop sends the new signal for both local text and
whole-clip capture. Older/mobile whole-clip clients need to adopt this signal
for the core to know their floor before their clip arrives; their existing
local playback deferral remains in effect. Repeated writes do not announce a card
again, and settled cards leave both the queue and the call pane. Phone push
for the card is suppressed while an active matching call carries it; held
and disconnected calls keep the ordinary push path.

A card raised on a call thread is written to the teammate's home tape with
`from.kind = call`, the call thread key and its title. The same id is kept on
the call stream as a linked status line; the window opens the home card from
that line and opens the call from the home card's “From the call” stamp.
Home-chat answers and voice answers settle both views, but the answer's
continuation still goes to the agent on the original call thread. Pushes
outside an active call point to the home chat, including driver permissions.

The core announces a collaboration approval with its session-only scope
in a line of its own, from the wait behind it and never the card's title
("Goldie wants to reach Huck. Say yes to allow it this once, or no to
decline."; "I want to reach Huck" on a call to Goldie), or an `ask_question`
yes/no question, which is also the card a teammate uses
to ask approval of its own plan (George, 2026-10-21: an approval card asked
for on a call must be answerable there). Only the next finalized caller
yes/no answers the announced card; other words clear that association. The
model has no answer tool. The answer is kept on the card ("Answered by voice
on the call: yes."), and a question's continuation stays on its original
thread; a tap with no note still tells that thread whether it was yes or no. Existing action cards, passkeys and opaque driver approvals
are announced as needing the desk and cannot be answered by voice. A spoken
yes to one is refused without settling it or handing that yes off as work.
The wire's optional `card.resolved` removes answered or withdrawn cards from
the call pane. Old clients ignore the field and can still open the card's
conversation. Physical device timing remains part of task-206's scenario pass.

## Where a turn ends

On a Turn by turn call whose client asked (`endpoint`), the desk decides
where the person's turn ends, once, for the window and the phone alike
(`crates/hotline-voice/src/endpoint.rs`, `listen.rs`). Voice or not is
Silero VAD, run on the desk on the window's audio, or the client's own meter
when it recognizes the words itself. Every time is counted from the last
voiced moment, which is when the person's wait begins; Silero lets go of a
voice about 100 ms late, so the desk finds the last sound in the run it let
go of (`vad.rs`).

| Mark | When | Effect |
| --- | --- | --- |
| start | 200 ms of voice, or 64 ms with words | the turn opens; `endpoint` `start` |
| provisional | 200 ms of silence | none audible or visible; the desk's own model drafts the words so far, one draft at a time |
| resumed | 64 ms of voice (two Silero frames) after a provisional mark | none; the turn's audio and listener are left alone, so the words either side are one turn |
| commit | 550 ms of silence when the words are plainly finished, else 1200 ms; 20 s of turn at most | the turn is taken; `endpoint` `commit` |

Plainly finished is the transcript rule the window used before: a sentence
ending in `.`, `?` or `!`, or at most four words not ending on one that
leads on. A last word that no sentence ends on keeps the long pause even
with a full stop after it, and so do "to" and a verb ("Remind me to call"),
which on the endpoint bench's clips was called finished at its pause. Only
English is judged. A client's recognizer hears in the `locale` it names
(`voice.partial`, else `voice.call_start`); with none, the words decide.
The desk's own model is judged only when the language named is English or
none (on an audio call that is the window's language, not necessarily the
speaker's) and the model hears English alone (`-en`) or the draft holds a
word that is English alone ("the", "you", "what", "with", "please" and a
few more; "me", "do", "is", "to" are everyday words elsewhere too). Anything
else, and any turn heard by a paid or remote listener (which would charge
or keep the person waiting at each pause), commits at 1200 ms. A verdict
counts only for the pause its draft was asked in: each provisional mark
forgets the last, and a draft wanted while one runs starts only if the
person is still quiet when that one lands. The three numbers are constants in
`endpoint.rs`; the measurements behind them, and why there is no audio
turn model, are in the voice-local design. Each commit logs one line:

```text
[voice] endpoint call=<id> seq=3 by=audio provisional=219ms commit=566ms window=550ms rule=finished resumed=0
```

The same marks go on the turn's `[voice] marks` line
([voice.md](voice.md#timing)): its clock zero is the last voiced instant the
endpointer heard (`from=voice`), with `endpoint_prov` (the provisional mark of
the pause that committed), `commit`, and `pauses=` listing every pause of
200 ms or more in the turn with the rule's verdict on it when it was judged
(`420:unfinished,566:finished`; `-` when no draft landed in it). A turn
whose voice begins within 2 s of a commit adds one line saying how soon
after the commit, the sign that the commit cut the person off (design
section 3.3):

```text
[voice] resumed call=<id> seq=3 after_commit=840ms rule=finished
```

A words call's drafts trail the voice (the Mac's analyzer by 0.7 s at the
median on the bench's clips), so a commit there asks the client to finish
its recognizer: it sends the final words with `voice.text` for the
committed `seq`, and the desk takes the turn with them, or as last drafted
if they have not come in 1.5 s.

The desk's own models hear an audio turn a pause at a time
(`speech/local/live.rs`), since each decode reads its whole clip again (on
Parakeet v3 about 65 ms a second of speech). When Silero lets a voice go
inside a turn, 100 to 180 ms after the last sound, the desk hears the segment
since the last pause: on v3 from 250 ms before its first sound, found by
level, to 150 ms after its last, with 200 ms of digital silence either side
when it is shorter than 1.5 s, in place of the room's noise; on Parakeet
English 100 ms either side, with no silence added. The provisional mark that follows for
the same voice keeps that segment; voice back before it drops it, and the
next pause hears from the last kept cut. A turn is only cut at a marked
pause. The turn's words are its segments joined: a full stop ending a
segment that is not the last is dropped and the next word lowered, unless it
is a name the model listens for, "I", a day or a month, and so is the full
stop of a last segment of one or two words heard after a pause, which the
model closes with one almost every time ("Remind me to call oh", which the
rule then judges unfinished). On a call to a teammate, a segment with under a
second of voice is heard without the names listened for: with a teammate
named Shield, "Ship it" came back "Shield.". On a desk call, where a name
said alone is a turn, the names are always listened for. At the commit, a
turn with no voice since its last marked pause is that pause's draft, word
for word, with nothing heard again; voice after it (a turn cut at 20 s) is
heard as one more segment, and so is anything after the last segment longer
than the longest pause that commits, which cannot all be silence even where
a loud room hides the voice from the level. A turn whose segments heard
nothing though there was voice is heard whole once. A turn no pause was
heard in is heard whole, as before. Each decode logs its audio and what was
heard:

```text
[voice] draft local/parakeet-tdt-0.6b-v3: 6.2s of turn, 1.9s heard in 74ms
[voice] transcribe local/parakeet-tdt-0.6b-v3: 6.9s of audio, 0.0s heard in 0ms
```

The provisional, resumed and commit marks are published on the desk
(`Calls::endpoints`) for work that starts early at a provisional mark; it
must make no sound, record nothing and run no tool before the commit.
