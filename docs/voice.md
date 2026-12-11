# Voice: hearing, speaking, and what it costs

The desk turns a spoken clip into words and words into a spoken clip through
a provider the owner has already connected, or hears with a model of its own
that the owner downloaded. Voice never asks for a key of its own. The call contract is in [voice-calls.md](voice-calls.md) and the commands in
[wire.md](wire.md); this page covers the speech engines in `crates/hotline-voice`
and their ledger.

## What a call keeps

A call is a thread. Live voice handles conversation and lookups; `tell_teammate`
starts or steers one clone using the teammate's own model, driver and grants.
Turn by turn feeds that same thread directly. Neither interrupts the home chat.
Results posted or sent from the thread reach chat; merely writing a file does
not attach it (task-253). Hang-up detaches speech, the in-flight reply finishes
in chat, and one closing note follows after 30 seconds and an idle queue.
The thread remains available for text or another call.

Cards are announced at a break. Finalized spoken yes/no can answer core-owned
session collaboration approvals and informational questions; opaque driver
approvals and actions requiring the desk stay there. A short transport drop
holds the call for 20 seconds for the same authenticated device. Live provider
recovery carries context; a failed live call explains itself and offers Turn
by turn only as an explicit choice. A TTS clip fallback below is not a change of call mode.

The [scenario evidence and device pass](design/voice-scenario-pass.md) separates
scripted proof from the pending Linux, desk and phone checks.

## The seam

`Speech` (`speech.rs` in `crates/hotline-voice`, the engines' crate) has
`transcribe(clip)` and `speak(text)`, and `resolve(vault, settings)` (the
core's, which reads the vault into the engines' `Connected`) returns a `SpeechSet` of three: `stt`, `tts` and an
optional `fallback_tts`. An adapter is built for one job, so `id()` names the
model behind that job, and the other job answers `WrongJob`. `output_mime()`
reports the primary TTS format for the call descriptor (default `audio/wav`).
`transcribe` takes `audio/wav` (16 kHz mono PCM16) and `audio/mp4` (AAC); any
other type is refused before a request.

Negotiated device-text calls use `resolve_output` to select `tts` and optional
`fallback_tts` without an STT adapter. They accept a finalized transcript and
make no remote transcription request or STT reservation. Audio remains the
default input mode.

Adapters can additionally accept live input through `transcribe_live` and
produce progressive output through `speak_chunks`. The call negotiates
these paths explicitly; existing providers and callers retain whole clips.
Only a finalized live transcript enters the desk or teammate's session.

The fallback is the desk's to use: when the voice fails it asks `fallback_tts`,
once (`Calls::synthesize`), and reserves the second call's cost like the first.
Each clip carries its own type: `audio/wav` where the provider can make one,
`audio/mpeg` where it cannot.

A speech error carries the provider and an HTTP status and never a response
body, because a provider's error text can echo what was said.

A Turn by turn call tells hearing that failed from speaking that failed
(`Calls::run`). When the person was not heard and answered (transcribing a
clip or live audio failed, or the call assistant did) the call says the
bundled "Sorry, say that again." When the voice refuses (the speech provider, and
then its fallback, would not say a sentence of an answer, a delivery, a
notice or the call assistant's reply) the person was heard and answered, so
nothing asks them to repeat it: the answer's words are already on screen
and kept on the call. The first refusal of a call adds one line that names
the provider and what its refusal means (`SpeechError::unspoken`): HTTP 402
is out of credit, 401 and 403 a key or sign-in not accepted, 429 rate
limited, any other status by its number. For example *OpenRouter refused to
speak (out of credit). The answer is in the transcript.*, played as the
bundled "I can't speak right now. My answer is on screen." Later refusals
are only shown. Three hearing failures in a row end the call with the
bundled "Voice keeps failing. Please continue by text."; three refusals in
a row end it the same way, with a line that says which provider refused and
why. Any step that works clears the hearing failures, but only speech
that worked clears the refusals, since a call to a teammate hears without
speaking. Each failed step logs `[voice] call <id>: <step> failed: <error>`.

## Device text on a Mac

The macOS desktop shell can hear an utterance on the machine itself, the
same way the phone does. The Swift in `crates/hotline-app/macos/speech/` is
a port of the phone's HotlineSpeech module; `build.rs` compiles it with
`swiftc` into a static library, and `src/speech.rs` exposes it to the main
window only, as `speech_capability`, `speech_permit`, `speech_start`,
`speech_stop` and `speech_cancel`, with recognition events arriving as
`speech-event`. Other platforms report it unavailable.

On macOS 26 it uses `SpeechAnalyzer` with a `SpeechTranscriber`; that path
is compiled only by a Swift 6.2 or newer compiler (Xcode 26). Without it, or
without the language's model, it uses `SFSpeechRecognizer` with
`requiresOnDeviceRecognition`, and only where the recognizer supports
on-device recognition; no network recognizer is ever made. `speech_capability`
reads support without prompting, downloading or opening the microphone.
`speech_permit` asks for speech recognition and the microphone (both usage
descriptions are in `Info.plist`; the signed build's hardened runtime also
needs the `audio-input` entitlement), then installs the analyzer's language
model through `AssetInventory`, giving up after 60 seconds. The download is
the only network use; recognition is not.

Each start is a fresh utterance from the default input device through
`AVAudioEngine`, with voice processing on where the device allows it and
other audio ducked as little as it permits. Voice processing gives the tap
the processed voice in its first channel and then one reference channel per
output channel, carrying what the Mac is playing, in a discrete layout no
converter maps to mono by itself: a Bluetooth headset playing stereo (the
call window's audio) gives three. The analyzer takes the first channel;
without that it was fed silence while the meter moved, and the call ended
"no words". Level events are the dBFS of that first channel alone, so the
meter never moves with the teammate's reply in the reference channels, and
say whether voice processing is on (`processed`).
`crates/hotline-app/macos/speech/check/run` feeds a `say` sentence through
the sink at one, two and three channels and fails unless each is heard, and
fails if a buffer with silence first and sound in the others meters as
anything but silence. Each utterance logs `[hotline-speech] listening` with
the microphone's and the analyzer's formats, and one line when it ends with
the buffers sent, how many were silent and how many results came back (`log
stream --predicate 'eventMessage CONTAINS "[hotline-speech]"'`). Every text
event is the whole utterance so far.
With no microphone connected (a Mac Studio whose headset is away) the input
node still reports two channels at 44.1 kHz, and a tap on it raised an
exception that ended the app ("format mismatch"). A start now asks Core
Audio first whether the default input device records anything and, when it
does not, fails with the window's own "No microphone found" sentence, which
the call and dictation say as it is; voice processing is not set up and the
engine is not warmed until a microphone is there, so the headset connected
later still gets echo cancellation. The check starts a session when no
microphone is connected, and fails unless it refuses with those words.
`speech_stop` closes the microphone and waits up to five seconds for the
final text, failing rather than returning a partial. A changed input device
ends the utterance with an error, "The microphone changed", and a device
gone with none in its place says "Hotline can't hear the microphone any
more", as the window does for its own capture; neither restarts the engine.
Cancelling with an empty id cancels whatever is current, a model download
included, and a reload of the window does that too.

A Speech Recognition grant that no longer matches the app's signature (a
self-signed build with the same bundle id was run) leaves the engine
metering the microphone and recognizing nothing, with no error. The window
watches for it (`WordlessVoice`, `ui/src/voice/transcription.ts`): once the
turn detector has found three seconds of voice, across turns and sessions,
and the engine has never answered a word, a call ends and a dictation stops
saying "Hotline hears your voice but no words", with where to allow it. A
quiet room never trips it, and neither does anything after the first word.
Where `voice.status`, asked about audio, says the desk hears with its own
model (`local`), the call card and the composer offer "Use desk model",
which turns hearing on this Mac off, as Settings would, and calls or
dictates again; with a paid provider there, nothing is offered.

## Calls from the window on a Mac

A call placed from the desktop window on macOS is heard by that engine when
it can be (`ui/src/voice/call.ts`, `ui/src/voice/transcription.ts`). The
window starts the call with `inputMode: "text"` only when the desk's
`voice.status` capabilities include `voiceTextInput`, `speech_capability`
says this Mac can hear, and `speech_permit` is granted; it then never opens
the webview's microphone. Otherwise the call is the audio call it always
was, and a desk that answers a text call without `text/plain` in its input
is hung up with a message to update it. A Turn by turn call does not listen
while a reply plays: recognition (or, on an audio call, the turn detector) is
let go when playback starts and taken up again when it ends, so the desk's
own reply, loud in the microphone, can never be taken for the person and cut
it off. A tap on the call (Cut in) interrupts it. With Settings › Voice ›
Calls › Interrupt by speaking on (this computer's choice, on unless the
person switched it off, which is kept as off, and offered only where this
Mac's analyzer hears calls), a session listens over
the reply on the echo-cancelled channel: a voice pauses the reply, words the
reply did not say within three seconds interrupt it as a tap would, and the
same words become the person's next turn; otherwise it resumes where it
paused, turned down until the recognizer's words could have come (1.5 s
after the voice ended), then at full volume ([design/voice-interrupt.md](design/voice-interrupt.md)). Its decisions
are `[voice] … interrupt by speaking` lines in the app's log, written by the
window through the shell's `voice_note`, never with the words. Hold and hang-up cancel
recognition too. A live model hears all the time, so talking over it
interrupts, with its own echo handling. A `thinking` that says `listening`
is listened through: the call's phase is `listening` while the teammate
works. It is also what the desk says once a teammate's reply has nothing
more in flight though the reply or its turn is still open, so the call
listens as soon as the reply's sound has played, not when the reply closes;
it closes the reply's line in the window, which otherwise waits for its
final clip. A `speaking` that follows such a `thinking` keeps the
microphone open until sound arrives, and what arrives while the person
talks waits for them, as below. The microphone is taken up again the same
way at the end of any reply: the turn detector starts afresh with no audio
from the playback, behind the webview's echo cancellation. A turn ends after a pause of 1.2 seconds (`SILENCE_MS`, every pause
kept in `ui/src/voice/turn.ts`). On a text call whose recognizer listens in
English, a draft that is plainly finished ends it after 0.55 seconds
(`FAST_SILENCE_MS`, `silenceAfter`): it ends in `.`, `?` or `!`, or it is at
most four words that do not end on a word leading into more ("and", "the",
"can you"), and a single word only when it is a whole answer ("thanks",
"nope", "done"; never an opener such as "okay", "yeah", "what", "so" or
"well"). Any other language, and an audio call with no words to judge
(`AUDIO_SILENCE_MS`), keeps the 1.2 seconds. Turn by turn stays silent on
ordinary turns and receives one soft presence clip from the core only if no
speech has begun after 8 seconds of unexplained silence; there is no local
repeating chime or canned progress filler.
What the desk begins to say while the person is
talking does not play over them: it waits until their turn ends, and goes if
they said something (the desk stops it on taking their words) or plays if it
was only noise. Clips that arrive after the person's words are sent and before
the desk has taken them are of a reply they cut off, and are not played. Its level events drive the
same turn detector as the webview's microphone, with a 100 ms onset because
the words corroborate a short "yes". Partial text is the person's live line
once the meter has heard a voice, less any words recognized more than half
a second before that onset, which were the room's. When the detector ends
the turn, the window stops the session for its complete final text and
sends it once with `voice.text` under the next sequence number; an empty
final sends nothing. Settings › Voice › Calls offers it as On this Mac
under Transcription while this Mac can hear.

## Three ways to talk

Where the window can dictate there are three: a **conversation**, which is
the hands-free call; **hold to talk**, dictation for as long as a key or
the microphone is held down; and **toggle to talk**, dictation started by
one tap and stopped by the next. Dictation puts words in the field. A
window dictates where its Mac hears speech itself, or where the desk has a
speech model of its own; elsewhere there is only the conversation.

## Dictation

Where `speech_capability` says this Mac can hear, or `voice.models` says
the desk has a model installed, the composer's key on an empty field is a
microphone, Dictate, and the words go into the field rather than to anyone
(`ui/src/voice/dictation.ts`). A call is the phone key in the
conversation's band, Call <name>, shown when the desk can put a call
through to the teammate; it turns into End the call while one with that
teammate is live. Where neither can hear, there is no dictation and the
empty composer's key starts the call, as the band's does. The window asks
`voice.models` again whenever a composer mounts, and hears it from Settings
when a model is installed or removed.

A press of the microphone or the Dictate shortcut starts listening at
once. Its release tells the two apart (`TapOrHold`): held for 300 ms or
more, the press was a hold and the release stops; shorter, it was a tap
and listening goes on until the next press, which stops. A press again
before its release is the key repeating and is ignored, unless it comes
more than 2.5 seconds after the last one, so a release the system lost
cannot wedge the key. The microphone hears the pointer go down on it and
up anywhere; Enter or Space on it starts or stops as a tap does, and
Enter in the field stops.

The first dictation of a run on this Mac's engine asks `speech_permit`; a
refusal says to allow Hotline under Speech Recognition and Microphone in
System Settings › Privacy & Security. The desk's engine asks for the
microphone when it opens it. A refusal says to allow the microphone for
Hotline, no microphone at all says to connect one or pick it in the
computer's sound settings, and one that is busy or failing says to close
other apps using it (`microphoneTrouble`). With neither engine able to hear, the dictation says to
download a speech model for the desk. Listening starts a recognition session. The field
keeps whatever was typed before dictation began, and each partial replaces
the dictated words after it, separated by one space. While listening, the
placeholder reads "Listening…", the field cannot be typed in, and the key
holds a voice meter (`ui/src/components/VoiceMeter.tsx`) and shows a stop
glyph when pointed at or focused. The meter is five bars that rise with
the level, which spreads -60 dBFS to -10 dBFS evenly over 0 to 1 and is
smoothed each frame, rising with a 40 ms time constant and falling with
260 ms; they breathe on the 1800 ms beat while it is quiet and shimmer in
turn while the final text is awaited. With reduced motion they only
follow the level. When the engine ends a session on a pause (`ended`
with `final` or `no-speech`), its words are kept and a fresh session
starts, so a pause does not end the dictation. Stopping waits for the
engine's complete final text and puts it in the field. Escape cancels and
puts the field back as it was before listening began. An engine error, or
a stop that does not finish, ends the dictation with the words heard so
far left in the field and one sentence under it. One dictation listens at
a time: starting another cancels the first, and a call that starts lets
the dictation go, keeping its words. The empty composer offers no Dictate
while a call is live.

What happens next is Settings › General › Shortcuts › After dictating,
kept per computer in `localStorage` under `hotline.dictation.after`.
**Don't send**, the default, sends nothing. **Send** counts down 1.5 seconds once a dictation the person
stopped heard at least two characters besides spaces (`SendCountdown`):
a line at the head of the composer reads "Sending to <name>…" beside a
ring that fills over the wait, and "Esc to cancel". Escape, typing in the
field or clicking it calls the send off and leaves the words; Enter sends
at once; otherwise the field goes when the wait is over, through Send.
A cancelled or failed dictation never counts down.

The side thread's composer dictates the same way; the Dictate shortcut
reaches only the conversation's.

The controller knows an engine only as a `DictationEngine`: capability,
permit, start with a callback for events, stop for the final text, and
cancel, where events are whole-utterance text, a level already in 0 to 1,
an error, or the session's end. This Mac's engine is one adapter
(`macEngine`), which turns its dBFS into a level. The desk's is another
(`deskEngine`, `ui/src/voice/desk.ts`): the window opens the microphone
through the call's audio (`ui/src/voice/audio.ts`), meters each block's
RMS in dBFS onto the same 0 to 1 scale, and keeps the samples at the
microphone's rate. A clip is brought down to 16 kHz whole, as a call's
utterance is: a block at a time would drop what is left over at the end of
each 2048-frame block, two samples in every block at 48 kHz.
The desk's model hears whole clips, so about once a second, while no
answer is outstanding and something new was said, the window sends the
clip so far to `voice.transcribe` and shows the words as the session's
partial text; stopping sends the whole clip and waits up to twenty
seconds for its words. A session ends itself after thirty seconds, as a
pause ends one on a Mac: its words are final and a fresh session listens
on, so no clip is longer than the desk takes. A microphone that goes away
ends the dictation with an error. On a Mac whose engine hears, each
session is this Mac's unless the person picked something other than On
this Mac for hearing and the desk has a model; each engine is asked its
permission the first time it is chosen (`eitherEngine`). Every other
window uses the desk's. The meter reads any stream of 0 to 1 levels
(`LevelSource`), so it does not depend on dictation.

## Shortcuts from any app

Three shortcuts work while Hotline is in the background, through the
`global-shortcut` plugin (`ui/src/hotkeys.ts`): Dictate, `Control+Option+H`
(⌃⌥H) unless changed, offered only where the window can dictate; Call your
agent; and Call the desk, both off until set. All are this computer's, kept
in the window's `localStorage` under `hotline.hotkeys` (Call your agent as
`conversation`, read from `call` where it was stored under that name), and set in Settings ›
General › Shortcuts, where a row records new keys (at least one of
Control, Option or Command, or Ctrl or Alt elsewhere, with a key; Escape
gives up), turns the shortcut off, and says when the system would not
give Hotline the keys. Keys another shortcut, or one of the window's own
chords, already uses are refused there. While keys are being recorded,
every shortcut is let go so the recorder hears them.

The plugin reports each press and release. A Dictate press brings the
main window forward and goes, with its release, to the open
conversation's composer, as a tap or a hold as above; with a pane open in
its place, the pane closes and the last teammate's conversation opens and
takes it; with no teammate selected it does nothing. A Call your agent or
Call the desk press hangs up a live call where the person is, without
bringing the window forward, or else brings it forward and calls the open
teammate, or the desk, when the desk can. The window comes forward from the page (`showWindow`), which is
why the main window may show and unminimize itself. The window registers
the shortcuts on startup, again whenever they change, and lets them go
when they are turned off; a reloaded page first lets go of the ones its
previous load held. Only the main window may register shortcuts. Help ›
Keyboard shortcuts lists them, with their current keys, under Anywhere on
this computer.

## Hearing on the desk

The desk can turn speech into text itself, with no provider and no network
(`hotline-voice`'s `speech/local.rs`). The engine is sherpa-onnx 1.13.8, whose build
links that release's prebuilt static library, onnxruntime inside, so it runs
wherever the desk does (macOS arm64 and x86_64, Windows x64, Linux x64 and
arm64) with nothing installed beside it. It adds about 18 MB to a stripped binary
on a Mac and 26 to 30 MB on Linux. The one library runs all three kinds of
model the desk offers, so no platform needs another library or feature for
any of them. The models are sherpa-onnx's own exports, quantized to eight
bits, in the order automatic hearing takes the first one installed:

| Model | Tag | id | Hears | Download and on disk | Licence |
| -- | -- | -- | -- | -- | -- |
| Parakeet | 25 languages | `parakeet-tdt-0.6b-v3` | 25 European languages | 670 MB | CC BY 4.0 |
| Whisper | 99 languages | `whisper-large-v3-turbo` | 99 languages | 1,037 MB | MIT |
| Parakeet English | fast | `parakeet-tdt-110m-en` | English | 136 MB | CC BY 4.0 |
| Moonshine | English only | `moonshine-base-en` | English | 287 MB | MIT |

Each is a few files on Hugging Face, fetched at one commit, never from a
branch or a release whose files can be uploaded again under the same name.
sherpa-onnx's `asr-models` release on GitHub has the same models as
archives, a third smaller, but an archive there is replaced in place when
sherpa-onnx exports a model again: on 2026-11-07 a re-export of Parakeet
(to add a model card) replaced its archive with different bytes, and a desk
pinned to the old ones could only refuse it. A commit cannot change, so a
re-upload upstream neither breaks the download nor changes what is
installed. Parakeet is pinned at sherpa-onnx's commit of 2025-08-16, the
export the desk first shipped with; Whisper and Moonshine at sherpa-onnx's
commits, the same bytes as their archives; Parakeet English, whose
repository at sherpa-onnx is empty, at a mirror whose files are byte for
byte those of sherpa-onnx's archive, which the hashes, not the host,
vouch for.

Parakeet and Parakeet English are NVIDIA's Parakeet TDT transducers;
Whisper is OpenAI's large-v3-turbo; Moonshine is Useful Sensors' first
Moonshine Base. The 2026 Moonshine Base in the same release fails in this
engine on anything longer than a few seconds (an onnxruntime broadcast
error in its decoder, which sherpa-onnx turns into an empty transcript), so
it is not offered until the engine moves. Each licence asks for credit:
Settings' Credits under the models names each model's maker, its licence
and sherpa-onnx's quantization, and links the licence, and About credits
them again with sherpa-onnx, ONNX Runtime and Symphonia.

Measured on an M-series Mac, four threads, after the model is loaded, on
the fixtures and on four longer clips made with macOS `say` (3 to 31
seconds, with teammates' and product names in them); `local_speech_check`
gives the same real-time factors:

| Model | Real-time factor | Word errors | Names right | Loads in |
| -- | -- | -- | -- | -- |
| Parakeet English | 0.017 | 1.5% | 15 of 18 | 0.25 s |
| Moonshine | 0.012 to 0.019 | 5.9% | 8 of 18 | 0.2 s |
| Parakeet | 0.062 | 4.0% | 11 of 18 | 0.55 s |
| Whisper | 0.2 to 0.65 | 5.4% | 10 of 18 | 0.6 s |

Parakeet's two rows listen for the names (below); without them Parakeet
English heard 5 of 18 at 4.0%. Whisper costs about 1.5 seconds however short
the clip, so it is the model for a language the others do not hear, not
for speed. In use with real speech, Parakeet English heard English as well
as Parakeet, in a quarter of the time, so for English it is the one to
install.

Nothing is installed until the owner asks. `voice.model_install` downloads
the model's files one by one, hashing each as it arrives; a file that is not
the size and SHA-256 pinned in `local/install.rs` throws the whole model
away. Each is kept under the desk's own name for it, one of its engine's
files, never a name the download chooses. A transducer's are
`encoder.int8.onnx`, `decoder.int8.onnx`, `joiner.int8.onnx` and
`tokens.txt`; Whisper's are its encoder, decoder and tokens, which its
repository names with a `turbo-` in front and the desk keeps under the plain
names; Moonshine's are `preprocess.onnx`, `encode.int8.onnx`,
`uncached_decode.int8.onnx`, `cached_decode.int8.onnx` and `tokens.txt`.
They go into `<id>.unpacking/` beside a `model.json` recording the kind of
model and each file's size and SHA-256, and the directory is renamed to
`<id>/` once it is whole, so a model is all there or not there. What a run
left half done is deleted when the desk starts; nothing resumes.
`voice.models` reports each model as `available`, `downloading` (with
`receivedBytes`), `unpacking` or `installed`, with its `tag` and the last
failure; the window asks again while a download runs. `voice.model_cancel`
stops a download and throws away what arrived; `voice.model_remove` takes a
model off the disk, and a call hearing with it finds it gone at its next
utterance.

An installed model is a directory named for its id whose `model.json` lists
its kind and every file at its size, so hearing never reads the download
catalogue and a model the catalogue later drops still hears and can be
removed. A `model.json` from before there were other kinds names none and is
a transducer. The engine is C++ behind a C API, and an exception it throws
cannot be caught in Rust: it would stop the desk. Two inputs make it throw,
and neither reaches it. Each file is hashed against its record the first
time the model loads in a run, and a damaged model is refused with a
sentence; and audio shorter than a tenth of a second is heard as nothing
without running the model. The engine also ends the process outright on
some misuses, which the desk never makes: hotwords for a model that is not a
transducer, a transducer set up for hotwords without its vocabulary file,
and a hotword line in the engine's own syntax.

One model is in memory at a time. It is let go after five minutes unused,
but never while a call hearing with it is open, so a teammate working for
longer than that does not cost the person's next words a reload. A
turn-by-turn call starts loading its model as it starts, hearing nothing,
writing nothing and charging nothing, because a load (with the first run's
file check) can take two seconds or more and would otherwise sit inside the
first utterance; an utterance that arrives during that load waits for it
rather than loading again. Decoding takes up to four threads and one utterance at a time. Whisper
keeps only the first thirty seconds of a clip, and Moonshine repeats itself
on a long one, so either hears a clip longer than 28 seconds in pieces, cut
at the quietest tenth of a second in each piece's last eight seconds, and
the pieces' words are joined.

### Names it listens for

A small model spells a name it does not know as the nearest common word:
"Mac" for Mack, "Bricks" for Brix, "Grock" for Groq. A Parakeet model is
told the words to expect (sherpa-onnx's hotwords, contextual biasing over
modified beam search), and favours them while it decodes. The words go with
each utterance (`create_stream_with_hotwords`), so a new teammate or a word
added in Settings counts from the next utterance, with no reload. Whisper and
Moonshine cannot be told; they hear as they would.

The words, most wanted first, are the person's own (`voice.listenFor`),
teammates' names, Hotline and Parakeet, the installed models' names, and
the names of the connected providers. Each is kept to letters, digits and
the marks inside names, a word given twice is kept once, and no more than 32
are used: a word's first piece is favoured wherever a word could begin, and
the engine does not take that back when the rest of the word does not
follow, so a long list starts capitalising ordinary words that only begin
like a name. On the clips 16 words cost nothing, 40 doubled the stray
capitals and 157 quadrupled them. Each piece is favoured by 1.5,
sherpa-onnx's default; 2.0 began turning "parka" into "Parka".

Beam search is what can be biased, so a transducer always decodes with it
(four paths): about a tenth slower than greedy decoding (Parakeet English's
real-time factor 0.015 becomes 0.017), whatever the number of words. The
engine's hotword encoder splits a word into pieces from a scored vocabulary,
which the models do not carry; the desk writes one beside the model
(`bpe.vocab`) each time it loads it, from the verified `tokens.txt`, scoring
every piece at about one so a word becomes the fewest pieces, as the model's
own BPE mostly spells it. Scoring by merge order instead splits words into
small pieces the model never emits, and Parakeet heard "Parakeek".

### In Settings

In the window the models are on Voice models, a page under Settings ›
Voice (`ui/src/components/DeskModels.tsx`), opened from one row beneath the
Calls group that sums what is installed ("2 installed · 736 MB", or None
installed). The page opens with the space the installed models take, then
two groups. Installed lists each model with a tag saying what it does,
Transcription or Speech, then its size, its catalogue line, Used for calls
while Turn by turn's Transcription or Speech runs on it, and Credits (the
model's credit with a link to its licence) and Remove. Recommended lists
what Hotline offers that is not installed, each with its tag and catalogue
line, and a Download button that names the size; while one downloads the
row shows how much has arrived over a bar and offers Cancel. The wire does
not say whether a model hears or speaks, so the window tags as Speech any
desk model Speech lists, and the desk's voice by its id before it is
installed. While Parakeet English is the only model installed and the
window's language is not English, its line adds Parakeet hears more
languages; in English it says nothing, since there Parakeet English hears
as well. The window asks `voice.models` every half second while anything
is downloading or unpacking, and asks for the options again when what is
installed changes, so the Transcription and Speech pickers gain or lose On
the desk. A failed download's sentence takes the row's second line until
the next try.

Once a model that hears is installed, Words to listen for is the last row
of Settings › Voice › Calls while calls are Turn by turn: closed it shows
the words, open it is one field of words separated by commas, and Save
writes them to `voice.listenFor`, keeping the rest of the voice setting.
Its hint says Parakeet listens for them and for teammates' names, which
are never typed.

### The adapter

The adapter is provider `local`, named On the desk, and hears `audio/wav`
(mono PCM16 at any rate, which the engine resamples), `audio/mp4` (AAC,
decoded with symphonia) and live PCM, which it gathers until the turn ends,
so a phone that streams its microphone keeps streaming it. It takes at most a
minute at a time and never speaks; the desk's voice (below) is the same
provider speaking. Its price is zero, so a zero Voice budget never stops it.

`voice.transcribe` hears one clip outside any call, for dictation: with the
model picked for hearing when that is one of the desk's, else the first
installed, listening for the same words as a call. It asks no budget and
keeps nothing.

`cargo run --release -p hotline-core --example local_speech_check -- <id>
[clip.wav ...]` downloads a model from where the desk would, verifies and
loads it, and hears the fixtures and any clips given, printing
each one's words, time and real-time factor.

## Speaking on the desk

The desk can speak itself too, with no provider and no network: Gradium's
Phonon 31M English, run in the desk's process by Gradium's `ptts` crate
(0.7.1, pure Rust on their `xn` runtime, CPU only) in
`speech/local/voice.rs`. It makes 24 kHz mono in 80 ms frames. Only this
model is offered: its weights, tokenizer and voices are Apache 2.0, and
Phonon's 40M models, in English or other languages, are CC BY-NC 4.0.

It downloads like a model that hears, as the row Phonon · voice in Models
on the desk, as nine files: `config.json`,
`tokenizer.json` and the eight-bit `model.q8.gguf` from
`gradium/phonon-31m-en`, and six voices from `gradium/phonon-voices`, 66 MB
in all. Each is pinned in `voice.rs` by size and SHA-256 at one commit of
its repository, downloaded straight into `<id>.unpacking/` and hashed as it
arrives; one file that is not the one pinned throws the whole model away.
Its `model.json` names its kind `phonon`, and a model of that kind is never
chosen to hear with.

Once installed it is one more choice in the Speech picker, under On the
desk: Phonon · Hadley, Delia, Pippa, Preston, Trevor or Edwin, neutral adult
voices of Gradium's 25 English ones, two American women, a British woman,
two American men and a British man, their median pitch from about 230 Hz
down to about 105 Hz. Hadley is the one a pick without a voice gets.
Automatic never picks it, as it never picks Ollama: installing is not
choosing to be spoken to by it. It is free, and with it picked a call
falls back to the first connected provider that speaks.

A call that speaks with it loads it as it starts and keeps it while the
call is open, in a slot of its own beside the hearing model's, and it is
let go after five minutes unused, as a hearing model is. A sentence's audio
goes out as it is made: a fifth of a second first, then half a second at a
time, as xAI's voice streams. Hanging up or interrupting drops what the
model is handing on, and it stops within a frame. Its arithmetic runs on
four threads (xn's own pool, sized by the desk): on an M-series Mac four
were twice as fast as one, and every core was slower than four. Each
sentence ends with about half a second of the model's own silence.

Measured on an M-series Mac, release build, through the adapter a call
uses (`phonon_on_this_machine`, an ignored test in `voice/tests.rs`):

| | Loads in | First clip | Whole | Audio | Cores busy | Memory held |
| -- | -- | -- | -- | -- | -- | -- |
| 6 words | 38 ms | 25 to 35 ms | 65 ms | 2.5 s | 4 | 125 MB loaded, about 360 MB once it has spoken |
| 30 words | | 20 to 35 ms | 245 ms | 9.4 s | 4 | |

The first load also hashes the 66 MB once. The full-precision weights
(`model.safetensors`, 103 MB) load in 134 ms against 15 ms and speak a
third slower, with the same length, loudness and silences, so the desk
takes the eight-bit ones.

Phonon is not built on aarch64 Linux: xn-gemm 0.20's half-precision
kernels are assembly that needs the FP16 extension, which that target's
baseline does not promise, so `ptts` is a dependency everywhere else and
the voice is not offered there.

## Providers

These are the defaults, what a provider uses when the owner picks nothing and
what the picker shows when a provider cannot be asked what else it offers.

| Connected as | Listens with | Speaks with |
| -- | -- | -- |
| `openai` | `gpt-4o-mini-transcribe` | `gpt-4o-mini-tts`, voice `marin`, WAV |
| `google` | `gemini-3.5-flash-lite` | `gemini-3.8-flash-tts`, voice `Sulafat`, WAV |
| `openrouter` | `openai/whisper-large-v3-turbo` | `x-ai/grok-voice-tts-1.0`, voice `eve`, MP3 |
| `groq` | `whisper-large-v3-turbo` | `canopylabs/orpheus-v1-english`, voice `hannah`, WAV |
| `mistral` | `voxtral-mini-latest` | none |
| `xai` API key | `grok-voice-transcribe-2.0` | native `/v1/tts`, voice `eve`, WAV |
| explicit `xai-subscription` login | `grok-voice-transcribe-2.0` | native `/v1/tts`, voice `eve`, WAV |
| a custom `openai-compatible` connection | its first model named `whisper` or `transcribe` | its first model named `tts` or `speech`, voice `alloy`, MP3 |
| `ollama` (Ollama Local) | nothing | only the model and voice the owner chose, PCM wrapped as WAV |

The OpenAI, Groq, OpenRouter, Mistral and custom rows share one adapter: a
multipart `POST {base}/audio/transcriptions` with `model` and `file` and
nothing else, and a JSON `POST {base}/audio/speech` with `model`, `input`,
`voice` and `response_format`. Groq's Orpheus takes 200 characters a request,
so a longer sentence is cut at a sentence end, a comma or a space, spoken in
parts and joined.

Google has its own adapter. It transcribes with `generateContent` and the clip
inline (`audio/mp4` goes as `audio/m4a`), and speaks with `generateContent` on
the TTS model, sending the words and nothing else: Gemini TTS reads any style
instruction aloud. It returns raw PCM at the rate its mime type names, which is
wrapped as a WAV. The key travels in `x-goog-api-key`, never the URL.

xAI has its own native adapter. Whole-clip STT uses multipart `POST /v1/stt`;
live STT uses `wss://api.x.ai/v1/stt` with mono PCM16 at 16 kHz. TTS sends
`text`, `voice_id`, `language: "auto"`, and a PCM output format to `POST /v1/tts`.
That route chooses a voice rather than a model; `grok-voice-tts-1.0` identifies
the speech job in settings. Voices are `eve`, `ara`, `rex`, `sal`, and `leo`.
Returned 24 kHz PCM is wrapped into a whole WAV or independently playable
progressive WAV chunks. API keys travel in Authorization headers.

The separate **Grok subscription** choice uses the existing stored xAI OAuth
login. It must be selected explicitly as `xai-subscription`; it is excluded
from automatic speech selection and never falls back to paid API-key speech.
Each request resolves fresh stored credentials and retries once after a
rejected bearer. Sign-in and entitlement failures are typed voice errors.
The voice ledger adds no API speech cost for this selection; provider-side
subscription limits still apply. Live STT retains finalized partial segments
when the completion frame omits text, without dispatching interim recognition.

### What the picker offers

Settings › Voice › Calls lists, under Transcription and Speech, every
speech model the owner's connected
providers offer, not just the defaults, after the desk's own installed models
under On the desk. `capabilities.options` asks each
built-in provider for its model list and sorts it into hearing and speaking
models: OpenAI (`transcribe` and `whisper` ids, and `tts` ids, without dated
snapshots or the diarizing model), Google (Gemini flash text models for
hearing, `-tts` models for speaking), Groq (`whisper*`, `orpheus*`), Mistral
(Voxtral for hearing only, leaving out its realtime models) and OpenRouter
(its speech and transcription catalogues, with each model's own
`supported_voices`; a model that lists no voices is left out, because we
cannot ask it for one). OpenAI, Google and Groq do not list voices, so the
documented sets are used, the default first. All OpenRouter models are asked
for MP3; OpenAI and Google for WAV; Groq's Orpheus for WAV, 200 characters a
request.

Each provider's list is cached for a day in `cache/speech-models-{provider}.json`
under the room, holding model names and voices and never a key. Fetches time out
after five seconds and run together; one that fails falls back to the cached copy,
even a stale one, and then to the provider's default, so the picker is never
empty for want of a network. Starting a call never asks: it resolves from
settings, the defaults and the cache. A model picked without a voice speaks in
its own first voice.

A connected Ollama server (`ollama`, the Ollama Local connection, at the
base URL it was connected with) speaks once the owner has pulled a speech
model into it, such as `phonon`, and chosen one of its voices. It is asked
every time the picker is, never answered for from the cache: `GET /api/tags`
for the models whose `capabilities` include `speech`, then `POST /api/show`
for each one's `voices`, `default` first. Those are exactly the models the
chat picker leaves out, because both read the capabilities through one
function (`hotline_support::model_kind`). The picker reads a voice named
`default` as the model's own name ("Phonon"), not "Default". A server that cannot be asked, or
has no speech model, or a model that lists no voices, offers nothing, and
Ollama is left out of the speaking options; the copy written to the cache is
read only for the voice of a model chosen without one. Speech goes through
the OpenAI-shaped adapter to `POST {server}/v1/audio/speech` with no key,
asking for `pcm` (16-bit mono at 24 kHz), because Ollama's WAV is streamed
with no lengths in its header. Ollama speaks only on the machine it runs on
under macOS for now.

Not covered: Mistral's voice, which answers with base64 inside JSON. A custom
connection counts only if it lists a speech model or the owner names one.
xAI subscription logins use their own explicit speech choice, independently
of the API-key connection.

## Choosing

Each job goes to the first connected provider that can do it, in the order the
credentials were created; the fallback is the next connected provider that can
speak. Hearing goes first to a model installed on the desk, the most accurate
one, because it costs nothing, nothing said leaves the machine, and
installing it was the owner's own act; the order among paid keys is
unchanged. Subscription speech is selected explicitly and has no paid
fallback. Ollama speech is selected explicitly too, and is never automatic or
an unnamed fallback: whether it can speak is a fact of the moment that
starting a call does not ask, and pulling a model is not choosing it. A saved
Ollama voice whose model or server is gone fails when it speaks, as any
provider's does, and the fallback voice says the reply if there is one.
`settings.voice` overrides any of it:

```json
{ "stt": { "provider": "groq", "model": "whisper-large-v3-turbo" },
  "tts": { "provider": "openai", "model": "gpt-4o-mini-tts", "voice": "cedar" },
  "fallbackTts": { "provider": "google" },
  "dispatcher": { "provider": "openai", "model": "gpt-5-mini" },
  "acknowledge": true }
```

Every key is optional and a value that cannot be read costs only itself. A
`stt` or `tts` that names a provider that is not connected, or cannot do the
job, is an error, not a quiet switch: the audio would go to a provider the
owner did not choose. `"stt": {"provider": "local", "model": "parakeet-tdt-110m-en"}`
hears with that model on the desk, and naming one that is not installed is
the same error. A `fallbackTts` that cannot be used is no fallback.
When nothing can hear or speak, `resolve` returns a sentence for a person.

`dispatcher` names the chat model that routes what was said on a call to the
desk; Settings › Voice › Calls calls it the call assistant. On a call to
a teammate it only says again, to be heard, a reply the teammate wrote
without a spoken version ([A reply written only to be
read](#a-reply-written-only-to-be-read)), and, with `acknowledge` on, writes
the line the desk says while the teammate thinks ([Acknowledging while the
teammate thinks](#acknowledging-while-the-teammate-thinks)). Without that setting the
desk takes the best-suited quick chat model of the room's default provider: a
middle-tier one (`flash`, `mini`, `small`, `fast`) first, because the lightest
tier (`flash-lite`, `nano`, `luna`, `haiku`, `instant`) is too thin to hold a
conversation, then a light one, then any other. A model whose id says `tts`, `embed`, `whisper`, `transcribe`, `image` or `audio` is never
picked, because a gateway lists those beside its chat models. `provider` alone
picks by the same order within that provider; `model` is taken as given. A provider that is
not connected is an error, like the speech choices above.

A direct teammate call resolves speech and budget without the dispatcher.
`VoiceStatus.available` remains desk readiness; `directAvailable` separately
reports direct readiness, which needs speech and the Voice budget only.
Speech selections remain visible when only the
dispatcher is unavailable. The desktop's secondary call control uses direct
readiness and retains the desk's availability check for its primary call.
`voice.status` accepts `inputMode: "text"` to assess output-only readiness;
omission assesses audio readiness. A direct text call needs output and budget,
while a desk text call also needs the dispatcher.

## One brain, two outputs

A Turn by turn call feeds utterances to the teammate's call thread. A live call
is a layer on the teammate's main conversation (ADR 0008, amended 2026-12-07).
The live voice reads that conversation as it goes: the current chapter's newest
20 messages, each teammate turn with the titles of the tools it used, file
names and where a posted line came from, and the chapter's handoff note,
rebuilt whenever the tape changes. It answers conversation and read-only
lookups itself and uses `tell_teammate` for writes, changes, commands and
anything slow. That puts the person's words into the main conversation as
their line said on the call, steered or queued as a typed line is; the front
is told whether the work started or the conversation was busy. A separate
piece goes to `start_helper`, a work thread of the teammate's that outlives
the hang-up and posts its result to the chat once: said on the call while the
person is on it, pushed after. `stop` ends one helper, the main turn or all,
only when the person's fresh words ask
to stop (stop, cancel, never mind, drop it, forget it, scrap that), on every
front; "all" and an id (whole, or at least eight characters that fit one)
reach only the main turn and the helpers a call started, never a thread
opened at the desk or a colleague's handoff. `check_work` reads what runs now, which the
front's context also carries. Work starts only on the person's fresh words:
`tell_teammate` and `start_helper` (and a GPT-Live delegation naming either,
or naming no tool) are refused in words the voice can say unless the person's words are fresh:
of their latest turn (a turn with no words, unless a dictation is open, asked
for nothing), heard at most two minutes ago, and not used up by a card that
took them as its answer or by a line given to the voice to say (a result, a
card, a notice, the desk's own lines such as "We're back on the same
call."). A line given while the reply to those words is under way uses them
up when that reply ends, and never more than 15 s past the later of the line
and the words; one given at any other time uses them up at once. The rule is
written once, in `front.rs` (`Words`), and in full in
[security.md](security.md). A hand-off does not use the
words up, so one request can start two pieces of work; a refused one writes
nothing and resets none of the runaway brakes. The turn's reply is said on the call once, when
the turn ends or waits on its helpers, and its written result stays whole in
the chat. Hang-up ends the audio and the front; the work and its helpers run
on and report in the chat. Both sides' speech and the front's own tool calls
are kept on the call thread. See [voice-calls.md](voice-calls.md).

The front's tools are defined and routed once, in `front.rs`, for every live
model and the local front. An adapter translates them to its wire and nothing
more: the contract it must keep (declare tools, deliver a call, take a result,
take a mid-session context update, take a say-this line, report the caller's
speech) is written in `realtime.rs`. `realtime/socket/tests/contract.rs`
pins it in one table, a row per adapter (Grok, OpenAI, GPT-Live, Gemini
Live), and
`tests/call_threads/call_layer.rs` runs one scripted call against a fake
adapter that keeps only that contract, with tools and delegating. GPT-Live
has no tools and is given the session its own client (Codex) gives it: its
instructions tell it, in Codex's backend words and order, to delegate
everything but clearly self-contained small talk, in plain words, and never
to claim a result that did not come back; the main chat and the call so far
go as the session's `initial_items` (person `user`, teammate `assistant`),
not in the instructions, and the rest of the context sits in a
`<startup_context>` fence after the rules. Mid-call it is sent only what it
cannot otherwise have (the chat gaining a message, what runs, what the call
posted), never the call's own turns. Its adapter reports each delegation's
text and the core routes it: plain words are `tell_teammate`, since the main
conversation holds every tool and answers a lookup as it does work, except a
stop on the person's own stop words (`stop`) and a question about what runs
while something runs (`check_work`); a JSON object naming a tool the front
holds is still that tool's call, a read tool running on the desk through the
same desk-side tools as Grok's call to it (time limit, size cap, lease). A
result goes back on its delegation as speakable context, unprefixed, as
Codex sends one on this protocol.

Each voice turn carries the spoken contract and the call's state: caller-turn
count, last pointer turn, and three recent generated spoken lines. Conversation
uses `<spoken>` alone; those exact words are its written record. A standalone
`<written>` result is added only for material speech cannot preserve. The core
recognizes code, tables, links, sent files, lists of four or more items and
write-ups over 120 words, and posts those results through `Room::post`.

The streaming answer never announces the chat on its own. After the result is
known, the narrator may add a contextual pointer, at most once in three caller
turns. Its instruction describes the purpose and bad habits, without a stock
phrase or word cap. Failed or interrupted pointer attempts still consume the
slot; generated speech is never proof of what was heard. Ordinary answers and
short lists receive no pointer or additional chat post.

The contract travels in the text of the turn the driver is handed, after the
words and a blank line, and nowhere else. A model setting or a system note
would reach only Hotline Agent, and an ACP meta field is not something Claude
Code or Codex read as instructions; the turn's text reaches every driver alike,
and it rides along when the turn steers one already running. The tape never
holds it: `Room::prompt` writes what the person said and hands the driver the
words with the contract, so the conversation, a rebuilt history and a search
see only the words. Nothing else about the turn changes what the model sees.

The reply is read twice from one stream:

- **Said.** The DM's witness hands the call each chunk of the reply's words as
  the agent writes them (`Calls::reply_delta`), and the whole message when it
  lands (`Calls::delivery`). `spoken::Spoken` takes what is inside `<spoken>`,
  each sentence said as soon as it is whole, cleaned for speech as below, and
  nothing after it. It holds back the end of a chunk that could be the start
  of a tag, so no part of a tag is ever said, and it never reads out a fenced
  code block or a table. Turn by turn streams its own untagged prose opening too,
  without waiting for the whole reply or a rewrite. Live work can hold its
  untagged reply for a spoken rewrite before giving it to the live model.

- **Shown.** The chat shows the written version alone, as a normal desk
  answer: as it streams (`spoken::Shown`, which holds back a partial tag the
  same way and drops the spoken version), and as it is written to the tape
  (`spoken::versions`, before the reply is paced into bubbles). On a turn said
  on the call, the reply's first bubble keeps the spoken version beside it, in
  the agent event's `spoken` field (`docs/wire.md`); the window draws it as a
  transcript line above the reply (`ui/design.md`).

The tags are read tolerantly. Case and spaces inside the angle brackets do not
matter. A `<spoken>` never closed ends where `<written>` begins. A reply with
no `<written>` shows its spoken version, or the text after it when the model
forgot the tag; text outside both versions after the first tag is shown with
the written one. A reply with no spoken version at all was written to be
read, and the chat shows all of it; what the call says of it is below. Only
the first spoken version is the
reply's, a written version ends only at its own closing tag, and any other tag
is stray: it is dropped and the text on both sides kept. Text that only looks
like a tag (`<spoke>`, `Vec<String>`, `a < b`) is text.

No tag is shown in any agent message, on a call or not
(`runner::drive_updates` for the words as they stream, `event_of` for what is
written): the main conversation, a side thread, a subagent's run and a peer
exchange alike, and the reply the phone is pushed, which is the written
version. An ACP agent such as Claude Code or Codex keeps the call's contract in
its own session history, so it may write the tags in a typed reply long after
the call; that reply is shown and kept as its written version, and keeps no
spoken version, since nothing was said.

The model is shown both versions again. Hotline Agent rebuilds its history
from the tape, and a reply with a `spoken` field is presented to it as
`<spoken>…</spoken>` and `<written>…</written>` on the next line, the bubbles
of the reply joined inside the written version, so a follow-up or a barge-in
knows what the person heard and what they could only read. An ACP agent keeps
its own history, which already has both. The call's thread
(`calls/<id>.jsonl`) keeps the line that was said, as before.

A written version that reads as the rest of the spoken one rather than a
version of its own, opening with a continuation ("Also", "Additionally",
"Here's the rest", "As I said") or with the spoken version again nearly word
for word, writes one `[voice]` line to the log (`spoken::lazy`). It is a
diagnostic: nothing shown or said changes.

On a Turn by turn call, the teammate's own opening is said as it streams,
including prose before a tool. Its first piece is always cut at the first
clause break (`, `, `; `, `: `, ` — `, ` - `) past six words and 32
characters (`spoken::take_opening_clause`), so speech starts before a long
first sentence ends; every later piece is a whole sentence. The prompt asks
for that sentence before tools with a coarse size (*a moment*, *a couple of
minutes*, or *a while*) for multi-step work, with no stock filler. Ordinary
turns stay silent while waiting; only if no speech has begun after 8 seconds
of unexplained silence does the core send one warm presence sound on the
normal clip wire, on desk and phone; with Acknowledge while the teammate
thinks on, a teammate visibly working gets one line on what it is doing in
its place ([Acknowledging while the teammate
thinks](#acknowledging-while-the-teammate-thinks)). Once per turn, when 90 seconds pass with
nothing said since the teammate last spoke (or since that sound, on a turn
that went straight to its tools), the core leaves the turn one overrun note
(`spoken::OVERRUN_NUDGE`, `Driver::note`) asking for one sentence of real
progress. It is a note, not a steered line: Hotline Agent reads it after the
results of its next tool round, and a wait, a model request in flight or a
tool call queued behind it goes on; an ACP agent gets it through its steering
extension, which takes it at its next step, and one it refuses is dropped.
Hold, a cut-in and the turn ending each leave no note. It never repeats.
The reply stays interruptible, and the written answer stays intact. Each message
said is one reply id, growing piece by piece, with clips under that id.


The call is `thinking` from an utterance until the teammate's session has
finished that turn, or left it open only for subagents (`Calls::turn_ended`),
apart from while it speaks; then it listens. It speaks only while the
teammate's words are being synthesised and sent: once every sentence a reply
has so far is sent and no more has come, the call rests again
(`Calls::paused`), though the reply is still being written (its written
half) or the turn is still open (a last tool call, its own bookkeeping), so
the window listens as soon as the answer has played. More of the answer
that comes later (the rest of a reply with no spoken version, the pointer
to the chat said once the reply is whole) makes the call speak again: it
plays while the person is silent, and while they talk it waits for them and
goes if they said something, since their words stop the reply. A desk call's
reply keeps the call speaking to its end. Once the desk has handed the
person's words to the session, that `thinking` says `listening: true`
(`Call::listening_while_thinking`): the turn is still working, and the call
takes what the person says, so a client keeps its microphone open while the
teammate works and nothing is playing, and the person never has to tap to cut
in. What they say is an utterance like any other: it stops what the call is
saying, and its words are a turn of their own in the teammate's session,
queued behind the open turn and never steered into it (`say_in_side`), as
speech waits its turn in the main conversation. While the desk is still
taking their last words (transcribing them, starting the session),
`thinking` has the floor and says no such thing, and a desk call never does.
A desk that does this says `voiceListenWhileThinking` among its
capabilities.

When the person speaks again before a turn ends, whether the teammate is
still working or has spoken its answer and only not closed its turn yet (a
written half, a last tool call, its own bookkeeping), the call waits for the
turn that has their latest words (`Call::wait_for_turn`): the earlier turn's
end, even one that reaches the call only after the new words do, does not
end that wait, so the 8 second presence sound, the line on the work and the
overrun note go on covering the new turn, and with Acknowledge while the
teammate thinks on the new words are acknowledged
([below](#acknowledging-while-the-teammate-thinks)). If the turn with the
person's latest words ends with nothing of the teammate's said for them, as
a failed or silent turn does, or the person's Stop in the thread drops them
unrun, the call says "No answer came back. Check the chat."
(`NOTHING_SAID`) rather than only going back to listening, and logs
`[voice] call <id>: turn <seq> ended with nothing said for it`.
A reply the turn never finished is said as far as it got. While it thinks it
sends `thinking`
again every 15 seconds, so a phone, which gives up on a desk it has not heard
from in 45, does not take a long piece of work for a desk that went quiet.

Every utterance heard leaves one line in the log saying where it went:

```
[voice] call <id>: utterance <seq>: a new turn for the teammate
[voice] call <id>: utterance <seq>: waits behind the teammate's turn in flight, as its next turn
[voice] call <id>: utterance <seq>: joined the teammate's running turn
[voice] call <id>: utterance <seq>: for the call assistant to answer
[voice] call <id>: utterance <seq>: the answer to the card the call said
[voice] call <id>: utterance <seq>: goodbye: the call ends
[voice] call <id>: utterance <seq>: dropped: <why>
[voice] call <id>: utterance <seq>: not handed to the teammate: <error>
```

A drop says why: the person spoke over the call, held it or spoke again
first (their newer words are answered instead), no words were heard in it,
its audio stopped before its last piece came, or the call ended. Words that
could not be handed over or heard are also a failed step, which says "Sorry,
say that again." on the call.

Speaking over the teammate (`voice.interrupt`) stops what it is saying at once
and gives the person the floor: the call listens even though the turn is still
open, the rest of that reply is not said, and what the person says next waits
behind the open turn as the next one. That turn is told what the person
heard: the window reports the clip that was playing and how far into it, so
the notice says what was heard in full, the sentence cut off with where
(exact from a voice's word timings, which none gives yet, else an estimate
from playback time at a word, said to be one), and what was not heard
([design/voice-interrupt.md](design/voice-interrupt.md#how-the-teammate-learns-it-was-cut-off)). The turn itself is never stopped by the
call, and what the teammate says after it, such as its report, is said. A hold stops
a reply too, and a reply cut off by a hold, or that lands while the call is
held, reaches the phone as a notification instead.

What is said is cleaned for speech first (`spoken::speech_text`): code marks,
markdown emphasis, headings and list bullets go; a link is "a link", and a
labelled link is its label; money, scales and percentages are words ("$3.4B"
is "3.4 billion dollars", "12%" is "12 percent"), "->" and "=>" are "to", "#42"
is "number 42" and "~5" is "about 5". The line shown on the call keeps the
words as written. The two pairs of tags are the only markup the agent is asked
for.

The latency of a call to a teammate is the teammate's: its first word waits on
its model's first sentence. Turn by turn streams that sentence without a rewrite. A desk call keeps its router:
the call assistant answers what was said on the desk, hands work to teammates
with `session.prompt`, and narrates their replies, as below.

A desk call's dispatcher answers are spoken sentence by sentence as the model
writes them, as one reply: one line growing under one `said` id, its audio
continuing under that id and ending with an empty final clip, kept once on the
`voice-dispatcher` tape when it is over (or when the person speaks over it,
with what was said by then). A teammate's reply to work the desk handed it is
narrated by the call assistant, plainly and briefly, when it is too long or
too marked up to say as written.

A direct call is a thread (`docs/threads.md`): everything said on it is kept in
`calls/<id>.jsonl`, indexed for `search_thread`, linked from the teammate's DM
and read back after the call ends. A call nobody has spoken on for ten minutes
is ended by the room's sweep, and one a restart cut off is closed as stopped.
The desk's own calls, which name no teammate, are not threads; they stay on the
`voice-dispatcher` tape, which the dispatcher reads across calls.

A teammate may have its own voice (`Persona.voice`: provider, model and
voice), picked on its card from the voices of whatever calls speak with: the
voice front when the desk runs one (`voice.status` reports it as `front`:
`grok`, `openai`, `gpt-live` or `gemini`, its model, the desk's voice for it and all its
voices), else Turn by turn's Speech model. A direct call to that teammate
speaks in it while calls still run on that front, or that provider and model;
otherwise, or if the provider refuses the voice, the call uses the desk's
voice. Desk calls always use the desk's voice.

### A local front on Turn by turn

`"localFront": {"model": "gemma4:26b-mlx"}` in `settings.voice` puts a small
local model in front of the teammate on a Turn by turn call to a teammate
(`hotline-voice`'s `local_front.rs`). It is off unless set, has no switch in
Settings, and is read when a call starts. The model runs on the Ollama server
connected in Settings, or on `"url"` when given, and only on this machine: a
server that is not plain HTTP to a loopback address leaves the call without
it, and so does a model Ollama only relays to a cloud host (its `/api/show`
names a `remote_host` or `remote_model`). Requests to it follow no redirect
and use no proxy, either of which would carry the prompt elsewhere. Only the
owner's clients write it, with `settings.update`; no teammate tool writes
room settings. Live calls, desk calls and calls without the setting are
unchanged.

The person's finalized words go to the local model instead of the
teammate's session, because the session takes seconds to its first words
and the local model a fraction of one. It is the second driver of the
front's seam (`front.rs`): it talks, it looks things up, and it hands work
over with `tell_teammate`. Its tools are `tell_teammate`, `remain_silent` and four
read-only lookups (`search_thread`, `list_chapters`, `list_schedules`,
`list_teammates`) under the teammate's lease; anything else it asks for is
refused by the desk, so it never writes, sends or changes a setting. Work
reaches the teammate with the person's own words, never the model's account
of them, once a turn (a second hand-off in the turn, after one the call
accepted, queued or stopped, is answered "already handed over"; one the
call refused may be asked again, and when the model then says nothing the
call says "I couldn't start that. Ask me again in a moment."), and work
stops only when those words ask for it (stop,
cancel, never mind, drop it, forget it, scrap that): the model asking to
stop on other words hands them over as work. Lookups get only the
arguments they take (a search its query, the lists none). Lines said on the
call that the front did not say reach it as a message of their own, marked
as data, never inside the person's words. The teammate's result is said as
the teammate wrote it, by the call's usual path; the local model is told it was said and never rewords
it. Cards stay with the core, before the model sees the words. The
acknowledgement and the call assistant's rewrite are not used on these
turns: the local model's own first line is the acknowledgement.

Its prompt (`front_prompt::local_instructions`, about 710 tokens with its
tools) and tools are fixed for the call and read when the call starts,
with the model kept loaded (`keep_alive`) and thinking off. The warm-up is
sent twice, with placeholders that differ from their first token, and again
after a history drop: Gemma 4's sliding-window layers cannot be cut back
past about 1,024 tokens, so Ollama's MLX runner reuses a longer cached
prompt only where two requests parted, and a single warm-up left the first
turn reading the whole prompt again. Ollama keeps one
`keep_alive` per model, set by the last request: two calls on one model
share the pin, and the first to end lets it go to five minutes, with the
call's own context size so that letting go does not reload the model. Each turn only
appends to the message list, so Ollama's cache holds and a turn pays for its
own words; past about 8,000 tokens of history the oldest half goes in one
block. A turn's messages join the list only once the turn is over, and its
tool calls run only after the model's reply has ended. A turn waits at
most a second and a half for the warm-up (which gives up after 20 seconds);
past that, and when the model is unreachable, or gives nothing before
failing on a turn (no first line within 8 seconds), the words go to the
teammate as on any Turn by turn call, and the next turn tries the front
again. A line asked for after a hand-off that fails ends the turn quietly:
the work is running. A lookup the model then says nothing about is asked
once more for its words, so a question is not met with silence. Each turn logs `[voice] local front call=<id> seq=<n>
route=… rounds=… tools=… prompt=…`, never the words: `prompt` is, per
model reply, the prompt tokens Ollama read that its cache did not hold, how
long that took, and how long loading the model took; `route` is `answer`, `lookup`,
`handoff`, `silent`, `refused` (work refused and nothing said), `failed`,
or `fallback` with `why=` when the teammate answered instead. Its times are
on the turn's `[voice] marks` line ([Timing](#timing)).

On a call whose turns the desk ends from the microphone, the local front
starts each turn early (`local_front/speculate.rs`; `"speculate": false` in
`localFront` turns it off). At the endpointer's provisional mark, once the
desk's own model has drafted the words of the pause, the model is sent the
committed list and the draft as one more user message, and its reply is read
as a turn reads it: cut into units, the first made into sound when the
call's voice costs nothing, all of it held. Until the commit nothing of it is
said, shown, kept on the call or run: no line, no event a client renders
but where the turn began, no state change, no tool, read-only lookups
included, and the committed list is untouched, so a speculation thrown away
leaves the next request byte for byte what it would have been. It is thrown
away when the person carries on (the resumed mark), the call is held or
ends, other input arrives, or a newer draft with other words replaces it;
one runs at a time. At the commit, if the committed words are the draft's
(case, spacing and punctuation aside) and the request it sent is the one the
turn would send now, it is kept: its clip goes out at once, its units and
any held tool call follow in order, and the committed words, not the draft,
join the list. Otherwise it is dropped and the turn starts from the
committed words. The marks line says `spec=hit`, `miss` or `cancelled`, and
the model's and voice's marks may come before `commit`. Each speculation
logs one `[voice] spec` line when it goes, never its words: what became of
it and why, when it was sent after the provisional mark, its first token,
unit and clip after that, and what Ollama says its reply cost. It spends
nothing: the local front runs on this machine, and a paid voice is not asked
for the held clip. A call that hears the client's words (`voice.partial`)
does not speculate.

The model is chosen by the scripted deck run as text through this prompt
(`cargo test -p hotline-voice local_front::deck -- --ignored --nocapture`):
it fails if it does not hand work over, stops work it was asked to change,
or states results it never looked up.

### Acknowledging while the teammate thinks

A teammate's model can take ten seconds to write its first words, and Turn
by turn is quiet meanwhile. With `acknowledge` on (Settings › Voice ›
Calls, Acknowledge while the teammate thinks, shown for Turn by turn; on
unless it is `false`, which the switch writes for off so a room that never
set it gets it and an owner who switched it off keeps it off), the desk
covers that wait with one short line in the
teammate's own voice (`hotline-voice`'s `acknowledgement.rs`):

- Once the person's words are in, the call assistant is asked for one line
  in the teammate's first person naming what was asked
  (`dispatcher::ACKNOWLEDGE`): at most eight words, the topic only, never a
  claim that something is done, a promised result or an answer, no filler
  opener or stock phrase, and nothing at all for small talk, a yes or no, a
  correction, or anything a quick answer serves better; the prompt asks for
  no text at all then and names no phrase for it, since a fast model said
  "Empty reply" back when it did. A reply of more than one line or twelve
  words is not said, and neither is a placeholder for no line, whatever its
  brackets, quotes, case or punctuation ("(empty reply)", "Nothing.", "N/A",
  "[silence]", "...": `acknowledgement::placeholder`).
- It is asked for beside the hand-off, never before it: the person's turn
  goes to the teammate at once, as with the setting off, because a hosted
  fast model does not answer in the half second a hand-off could wait. The
  line's words cannot be in the teammate's prompt, so the turn's prompt
  carries a contract that says the desk will say a brief acknowledgement of
  the request aloud for it, not to open with one of its own (no "let me
  check", no restating the request) and never to refer to it, and to go
  straight to the work or the answer, speaking next with progress or the
  answer itself (`spoken::ACKNOWLEDGED_CONTRACT`). That contract replaces the
  usual one's opening line before a tool; the rest is the same. If the desk
  then says nothing, the teammate's first words are its work or its answer,
  and the 8 second presence sound still covers the silence.
- It is synthesized in the call's own voice, never the fallback voice, and
  said only if the teammate has no piece of its own ready or being
  synthesized, checked before its speech is asked for and again once its
  sound is ready, and only if that sound is ready within 4 seconds of the
  end of the person's speech (`ACK_CAP`, `silence` included): a late
  acknowledgement is worse than none. It is one clip under a line of its
  own, stopped by a cut-in, a hold or a hang-up like any clip, and it is
  speech on the turn: the 8 second presence sound does not follow it and
  the overrun note counts its 90 seconds from it.
- Said, it is kept on the call's thread as the teammate's line and among
  the recent speech every later turn's prompt carries, so the teammate's
  later context shows it was said. The turn it opened is not interrupted to
  be told.
- It is not asked for on a live call, a call to the desk, or when the
  teammate's first words came in under 3 seconds (`llm_spoken`) on the
  call's last timed turn; nor without a call assistant, or when the Chat
  budget has no room. Words that arrive while the teammate is still on an
  earlier turn, even one that has spoken its answer, are always asked a line
  however quick the teammate was: they wait behind that turn, and the line is
  how the person hears they were taken. The teammate's turn is told of a
  line only when one is asked for: a turn these rules skip, a desk with no
  call assistant among them, keeps the usual contract and the teammate's
  own opening line.
- The call assistant's request reserves on Chat and the line's speech on
  Voice, as a rewrite does; either refused, nothing is said for the turn and
  the call goes on.
- On a direct Turn by turn call with the setting on, every turn with no
  line leaves `[voice] call <id>: no acknowledgement: <why>` in the log: the
  teammate was quick last time, there was no call
  assistant or Chat budget, the call assistant wrote no line (small talk, a
  yes or no) or failed, its voice refused or failed, it was not ready in
  time, the teammate spoke first, or the person spoke again, over it, or
  held the call.

The same setting covers a turn that then goes quiet while the teammate
works (`hotline-voice`'s `progress.rs`). The teammate's session tells the
call of each step as it writes it (`Calls::step`, from the turn's witness in
`session/turns.rs`), by the group the call pane says the step by
(`glance::step_said`'s `key`); the call keeps only the kind of work that
group is (`progress::Activity`): searching the web, reading a web page,
reading files, searching through files, editing files, running a command,
working in the browser, using its computer, looking back through the
conversation, or starting a helper. A connected service, thinking, asking,
posting and every other group are no work to name. Nothing from a step's
title or arguments is kept, so no tool name, path, address, command or id
can reach the line.

- Once a turn, when the teammate has said nothing of its own, the turn has
  been quiet for 6 seconds since the end of the person's speech
  (`QUIET_AFTER_SPEECH`, `silence` included) or, when an acknowledgement
  was said, since its sound ended (`QUIET_AFTER_ACK`, its clip's length
  read from the WAV), and a step is running or finished within the last 10
  seconds (`STEP_FRESH`), the desk says one line on what the teammate is
  doing now.
- The call assistant words it (`dispatcher::PROGRESS`), handed the
  person's words, the kind of work in plain words and what was said aloud
  on the turn so far (the acknowledgement, or nothing): first person, at
  most eight words, no result, nothing done, no time, no filler, no raw
  name. Code checks the line too (`progress::checked`): one line of at most
  ten words, no `/`, `_`, address, `file.ext`, flag or id; no claim of a
  result or a time; no filler opener; never "still"; and, when nothing was
  said before it, nothing that leans on an earlier line ("also", "again",
  "as I said", "continuing", "keep"); after an acknowledgement, never the
  acknowledgement again; never a placeholder for no line, as above. A line
  that fails is not said.
- Without a call assistant the desk says its own line for four kinds: "I'm
  searching the web for that now.", "I'm reading that now." (files or a web
  page), "I'm running that now." and "I'm working on that in the browser
  now."; any other kind says nothing.
- It is reserved on Chat and Voice like the acknowledgement, synthesized
  in the call's own voice, and said only if its sound is ready within 4
  seconds of being asked for (`PROGRESS_CAP`), the teammate still has no
  words of its own, and the person has not spoken again, over it, held or
  hung up. Said, it is the teammate's line on the call's thread and in what
  later turns are told, and it is speech on the turn: no waiting tone
  follows it and the overrun note counts from it. The teammate is not told
  of it.
- While it is being made the 8 second tone waits; if it is not said, the
  tone plays as before. A turn with nothing to name gets the tone, and once
  the tone has played no line follows it.
- A turn with no line leaves `[voice] call <id>: no progress line: <why>`:
  the teammate spoke before the quiet was long enough, showed no work to
  name (so the tone played), the line failed its checks or was refused, was
  late, or the teammate or the person spoke first.

Off, the call assistant is never asked, no step is kept and a turn is what
it was without the setting. Live calls and calls to the desk have neither
line.

### A reply written only to be read

Turn by turn streams an untagged prose opening, up to three sentences and before
code or tables, without asking another model to rewrite it. Tagged spoken
versions stream in full, including an explicitly requested longer overview.

Live work can still use `Calls::unspoken` and `Dispatcher::rewrite` for an
untagged written result before the live model speaks it: a short line is used
as written, a longer result is rewritten within six seconds, and failure uses
the bounded opening. This rewrite spends the Chat budget and never changes
what was already heard. The live provider's actual speech is the transcript.
The rewrite is shown the last three lines the call said, so it does not open
as they did: it goes straight to the finding, never opens with "I checked"
or another account of what was done, and names the topic only as far as it
takes to tell this result from others. A helper started from a call writes
its own spoken result under the same rule (its brief, in
`session/sides/helpers.rs`), since helpers finish beside each other and each
writes blind to the others' results.

### How each reply was said

Each reply the call says is counted once, by how it was written and so said
(`spoken::path`): `both` (a spoken version closed with `</spoken>`, and a
written one), `spokenOnly` (a closed spoken version and no written one),
`unclosed` (a `<spoken>` never closed), `untagged` (no spoken version, and its
opening was said) or `rewritten` (no spoken version, and the call assistant's
rewrite was said). One short line said as written is not counted: it is what
the contract asks for before a tool. The count is kept under the agent and
model that wrote the reply:
`hotline/<provider>/<model>` for Hotline Agent, and `acp/<adapter>` for an
ACP agent, followed by `/<model>` when its session reports one. The counts
live in `<data dir>/voice-replies.json`, written whole and atomically after
each count (`voice/replies.rs`), each count writes one `[voice]` line to the
log, and `voice.status` returns them as `replies` (`docs/wire.md`), so a
client can say how often a model kept to the contract. A reply the person
spoke over, or a hold cut off, before it was whole is not counted. The counts
are a diagnostic, so a file that cannot be read starts them again rather
than stopping a call.

## Timing

Every provider call logs three moments, tagged with the provider and model, to
stderr: when the response headers arrived, when the first byte of the body did,
and when it was whole. A provider that streams can send headers early and sound
late, and one that does not lands all three together.

```
[voice] speak openai/gpt-4o-mini-tts: headers 180ms, first byte 412ms, done 655ms
```

Each Turn by turn turn writes one line when the teammate's first clip of it
goes out, with the call and sequence and never the words or audio:

```text
[voice] turn call=<id> seq=3 silence=1200ms stt=2900ms dispatch=50ms llm_think=1000ms llm_spoken=10500ms first_unit=11000ms ack=- progress=- tts_done=2900ms desk_total=16900ms model=hotline/<provider>/<model> tts=ollama/phonon
```

A call's first timed turn adds `session_ready=` after `desk_total`: see
[The call's thread starts with the call](#the-calls-thread-starts-with-the-call).

- `silence`: the pause the client waited for after the person stopped
  speaking before it ended the turn (`silenceMs` on `voice.text`,
  `voice.utterance` or the final `voice.audio` chunk). It happens before the
  desk hears anything, so it is outside `desk_total`; `-` from a client that
  does not report it.
- `stt`: the desk taking the utterance to its words (`0` for device text).
- `dispatch`: the words to the teammate's session being handed them; an
  acknowledgement never adds to it.
- `llm_think`, `llm_spoken`, `first_unit`: from that hand-off to the model's
  first stream event, its first words, and the first piece ready to say.
- `ack`: from the end of the person's speech (`silence` included when known)
  to the sound of the desk's own acknowledgement being ready and sent; `-`
  when none was said, and the log says why
  ([Acknowledging while the teammate thinks](#acknowledging-while-the-teammate-thinks)).
- `progress`: the same, for the desk's line on what a quiet teammate is
  doing; `-` when none was said, and the log says why.
- `tts_done`: the first piece's synthesis to its clip.
- `desk_total`: the desk taking the utterance to the teammate's first clip.
  Neither of the desk's own lines is that clip. What the person waited for the teammate's first word is `silence` plus
  `desk_total`, plus transport.

It measures desk publication, not transport or client playback latency.

Beside it, one `[voice] marks` line per turn (`marks.rs`) times every stage
from the person's last voiced frame, which is when their wait began:

```text
[voice] marks call=<id> seq=3 from=voice endpoint_prov=214ms commit=566ms stt_final=640ms first_token=812ms first_unit=1010ms tts_first=1046ms handed=1047ms pauses=566:finished
```

`from=voice` when the desk's endpointer heard the turn end
([where a turn ends](voice-calls.md#where-a-turn-ends)), or when the client
said how long it waited; `from=commit` when neither gives a clock zero.
`first_token` and `first_unit` are the model's that answered: the local
front's on a call that has one, else the teammate's. A turn that says
nothing writes its line when it ends, without `handed`. `make voice-bench`
reads these lines (`crates/hotline-cli/tests/voice_bench/README.md`).

### The call's thread starts with the call

A call to a teammate runs in its own call thread beside the main
conversation, with an agent of its own. On Turn by turn, that agent is
started the moment the call is placed (`Room::prepare_call`), while the
person finds their first sentence: the process and its session (`session/new`
or `session/load` on ACP), Hotline's tools served and the teammate's MCP
servers handed over (Hotline Agent connects and lists them; an ACP child is
named them and connects them itself), `AGENTS.md`, the computer's grant and
the main conversation's tail read. Nothing is sent to the agent, so no model
is asked anything and no tokens are spent. What a harness takes only with a
prompt waits for the first line: an ACP child's briefing (the preamble) rides
its first prompt, and the provider's first uncached request is still the
first turn's.

The first line said finds the thread live and is the agent's first turn; said
while the agent is still starting, it waits behind that one start. A call
that ends before any line reaches the agent lets it go and puts the thread's
link back as `call_began` wrote it, so a call nobody spoke on leaves what it
always left. A start that fails is put back the same way, without a word in
the thread: the first line starts the agent again and meets the failure
there. Live calls, calls to the desk, and calls that continue a thread whose
agent is already up start nothing. Two log lines bracket it:

```text
[voice] call <id>: preparing the teammate's session
[voice] call <id>: the teammate's session is ready after 2300ms
```

and the call's first timed turn says `session_ready=2300ms` (`-` when the
call started no agent, or it failed).

A shared speech adapter set also logs `transcription to synthesized clip` when
its first TTS result follows transcription. That provider-only measurement
excludes bundled desk audio and is separate from the call measurement.

## Clip checks

`hotline-voice`'s `speech/clip.rs` has two checks that need only a clip's size and length.
Neither is called by the speech layer; the desk asks them beside its own.

- `billable_ms(mime, bytes, claimed_ms) -> u32` is what a speech-to-text
  reservation should use for a clip's length. An MP4 carries its length in a
  header the client wrote, so an MP4 is never billed for less than could fit in
  its bytes at 32 kbit/s (at most 20 s); a WAV is billed as claimed, since its
  length is its size.
- `plausible_goodbye(duration_ms, bytes) -> bool` is a necessary condition for
  hanging up on a farewell: a clip of at least 400 ms (`MIN_GOODBYE_MS`) with at
  least a byte for each millisecond. Whisper-style engines answer noise with
  "Bye." or "Thank you.", so the desk asks `goodbye(text) &&
  plausible_goodbye(duration_ms, bytes)`. This rejects short or sparse clips;
  it cannot distinguish noise from speech in a longer, sufficiently large clip.

## The ledger

`voice/ledger.rs` in `hotline-room` keeps today's and this month's spend in
`<data dir>/voice-ledger.json`, split into speech to text, text to speech and
dispatcher. `spent()` reads what each kind has spent today and this month
and `charge(kind, usd)` records a cost. `reserve(kind, usd)` records an
estimate and returns a `Reservation` naming the day and month it was charged
to; `settle(reservation, actual)` replaces it with the actual cost. A cost
above the estimate is charged in full to the day it became known. A cost below
it is refunded from the reservation's own day and month while they are still
current, so a day that rolled over in between keeps its estimate and its
month is refunded. A refund never takes a total below zero or a month below
its day. A reservation that is dropped, or settled with a cost that is not a
number, stays charged.

Each kind is spent against a budget of `settings.spending`: speech to text
and text to speech against **Voice**, the call assistant against **Chat**.
Chat also covers teammates' own turns on per-token keys, which the same
`Budget` keeps in `<data dir>/chat-ledger.json` (kind `teammates`); the Chat
budget is judged on both files together. There is one `Budget` per desk,
shared by calls and teammates. Images have their own budget and
ledger. A budget has optional daily and monthly limits and none by default;
no limit is never spent, and zero turns that budget's paid use off. A room
that never set `settings.spending` but kept an early version's
`settings.voice.dayUsd` and `monthUsd` has those as its Voice limits. A
spending setting that cannot be read turns paid chat and voice off.

`voice/metering.rs` beside it is the gate. `reserve(kind, usd)` is refused with
`Exhausted::Day(budget)`, `Month(budget)` or `Off(budget)` when the kind's
own budget would go over a limit, and each says which budget in a sentence
("The Voice budget for today is spent. Raise it in Settings › Budgets.").
A reservation of nothing (a subscription, the desk's own engine, a signed-in
call assistant) is never refused and never reads the ledger, so free voice
runs even when the ledger cannot be read. `ready(kinds)` asks the same of
the kinds a call would pay for before work starts: transcription and speech
when their provider charges, and on a desk call the call assistant when it is
billed per token. A call to a teammate names no call assistant; its turns
are the teammate's own and are metered by its session, against Chat on a
per-token key, as typed turns are. A rewrite of a reply written only to be
read reserves on Chat like any call assistant request, and a refusal only
means the reply's opening is said instead; so does an acknowledgement, whose
speech reserves on Voice, and either refusal only means nothing is said for
it. `voice.call_start`
refuses a call whose paid budget is spent with that sentence; during a call
a refused reservation ends it with the bundled budget line. A call that
pays for nothing names no kinds, so no budget can end it.

Days and months are the desk host's local calendar. A clock that goes backwards
keeps counting against the later day. The ledger fails closed: a file that
exists and cannot be read or understood, or a charge that could not be written
down, makes paid reservations fail until it can. Reading is tried again on
every read, so mending the file mends the ledger, and so is a write that
failed: each read (and each status read) writes the balance it is holding
again, so a disk that comes back turns paid voice back on without a restart. The fsync runs without
the ledger balance lock held. A healthy direct ledger check need not wait for
another write, but retrying a failed write still waits for disk. The desk's
`Budget` gate also serializes checks and reservations through persistence so
paid work cannot start before its reservation is durable. Slow disk therefore
still affects calls. On a multi-thread runtime writes use `block_in_place` so
they do not hold a runtime worker.

Prices in the ledger module are rounded up, since they are a guard and not an
invoice: speech to text per minute and text to speech per 1,000 characters by
provider, one high price for a provider not in the table, and zero for the
desk's own model (`local`) and an Ollama server (`ollama`). Speech is priced from what is sent (seconds of
audio, characters of text) and no provider reports usage back, so its
reservation is its charge and is never settled.

The call assistant is not in that table. `voice/dispatcher.rs` prices its
model from the vault's model metadata first, then the bundled catalogue; a
sign-in or a local server costs nothing. Each model call reserves an estimate
before it goes out: the request's bytes (prompt, history, preamble, and 2 KB
per tool) divided by three as input tokens, plus the request's own output
ceiling (512 tokens for an answer, 160 for a narration or a rewrite, 48 for
an acknowledgement). When the response
reports usage, the reservation is settled to what it cost: `input_tokens` at
the input price, cache reads and writes at the catalogue's cache prices, and
output. Anthropic reports cache tokens beside `input_tokens`; the
OpenAI-style APIs count them inside it, and are priced net of them. Tokens the
total holds beyond input and output (a Gemini model's thinking) are priced as
output. A blocking call settles on its response; a streamed call settles when
its turn finishes, which includes turns that only call a tool. A call that
fails, is cancelled, or reports no usage keeps its reservation, since the
provider may have billed it. A cost above the estimate is written down in
full and can end the run when it spends the cap.

A model on an API key with no listed price is metered at a guard rate of $5
per million input tokens and $25 per million output tokens (`UNPRICED`), so
the caps still bound it. The desk logs once per model that it is doing so
(`[pricing] … has no listed price`), because the budget then runs down faster
than the bill. The fix is a catalogue entry: run `hotline-models-sync` (see
[development.md](development.md#the-model-catalogue)). The catalogue holds
one price per model, so a model priced by prompt length (Claude Haiku 5.5
above 100,000 prompt tokens) is metered at its base price.

## Checking against the real endpoints

`speech_check` speaks a sentence through each provider whose key is in the
environment and has each provider transcribe it back, on the real endpoints
and through `resolve`, on a scratch data directory:

```sh
OPENAI_API_KEY=... GEMINI_API_KEY=... cargo run -p hotline-core --example speech_check
```

`local_speech_check` downloads one of the desk's own models from its pinned
commit, verifies it through the desk's own code, and hears the speech
fixtures with it, on a scratch data directory, printing how long each step
took. It is the check that the pinned files are still there and the engine
links and runs on the machine at hand:

```sh
cargo run --release -p hotline-core --example local_speech_check -- parakeet-tdt-110m-en
```

On an M5 Max over a home line, from the archives the desk used before 0.50,
the English model took 5 seconds to fetch, check and unpack and Parakeet 24;
the first clip after that took 0.5 and 1.8
seconds (loading, and the run's one hash check), and each clip after it 40
and 150 ms.

The tests in `hotline-voice`'s `speech/` use mock servers on localhost and never reach the
network. `tests/local_speech.rs` serves small fake model files on localhost, and
runs a real model only with `--ignored` and `HOTLINE_TEST_SPEECH_MODEL`
naming a directory holding one.

## The call model setting

A call runs on a **live** model, which hears, talks and uses tools in one
stream, or **Turn by turn**, where the teammate answers on its own model and
the desk transcribes what is said and speaks the reply. `voice.front` in the
room's settings is that choice: `{ "provider": "grok" | "openai" |
"gpt-live" | "gemini", "credential": "xai" | "xai-subscription" | "openai" |
"openai-codex" | "google", "voices": { "grok": "eve", "openai": "marin",
"gpt-live": "cove", "gemini": "Sulafat" } }` for a live model, a voice kept
per model so switching back finds it. Absent, or with no provider, means
Grok Voice on the first connected xAI login or key: a live model is the
default for calls to the desk and to a teammate. `openai` is GPT Realtime
(`gpt-realtime-2.1`) on an OpenAI API key; a ChatGPT sign-in does not run
it. `gemini` is Gemini Live (`gemini-4-live`) on a Google API key.

Settings › Voice › Calls › Model has two groups. **Live** lists
`capabilities.options.live`: the realtime models the desk can open on what
is connected (`speech::live_models`, which asks `resolve_front` of each
model on each login or key that runs it, so nothing is listed a call could
not run on, and a provider that is not connected is never listed), each
once per login or key with what it runs through beside it. Where models.dev
knows a live model's kind, the classifier agrees it is realtime (a test
checks), and realtime models the desk has no adapter for (Gemini's older
Live models, its translation model) are not offered. A window takes any live
model `options.live` lists as chosen, so a desk with a model newer than the
window still shows it picked rather than Turn by turn. A live model chosen earlier whose provider has since gone stays
in the list as Not connected. **Turn by turn** is one entry,
`{ "provider": "turn-by-turn" }`. Desks up to 0.43 wrote `"legacy"` for the
same choice, and phones of that time still do, so it reads as Turn by turn,
with its `stt` and `tts` picks unchanged; so does a model the build has no
adapter for. Off comes last, under No calls.

The rows follow the choice. A live model shows Voice (its voices, "Eve on
Grok subscription") and the Call assistant; it hears and speaks itself, so
there is no Transcription or Speech row, and the hint beneath reads "Talk
over it to interrupt." Turn by turn shows Transcription (transcription
models, plus this Mac's own recognizer where the window has one), Speech
(each speaking model's voices, "Phonon · Zoey"), the Call assistant, the
Acknowledge while the teammate thinks switch, and Words to listen for once
a desk model hears, with "Tap to interrupt." beneath. Each of
Transcription and Speech says what runs it and its price from the voice
ledger (`ledger::stt_cost`, `ledger::tts_cost`: "Parakeet · free", "Phonon
through Ollama · free", "Groq · $0.001 a minute"), and carries a small tag
when the model runs on the desk's own machine (`onDevice`: the desk's own
models, an Ollama on loopback). The tag names the machine as the desk does,
`capabilities.options.deviceName`: "on this Mac" on macOS, "on this
computer" elsewhere. Transcription lives only here, so with a live model
chosen what was last picked for it still serves dictation, unchanged.

`{ "provider": "off" }` offers no calls at
all: `voice.status` reports `available` and `directAvailable` false with
`unavailable: "Calls are off in Settings"` and no capabilities, so no client
draws a call key, and `voice.call_start` to the desk or a teammate is refused
with the same words. It is a provider value rather than a separate flag so the
picker's one choice is the setting's one key; a desk older than it reads the
unknown provider as Turn by turn and keeps calling, which is the only way an
older desk differs.

Both fronts run on one driver, `hotline-voice`'s `realtime/socket.rs`, since xAI's
realtime protocol follows OpenAI's: the dialects differ in the model, the
PCM rates (OpenAI takes 24 kHz only, which is the front's own rate), the
session limit (OpenAI's 60 minutes against xAI's 120, each renewed five
minutes early with the transcript carried) and where `session.update` puts
the voice, turn detection and the person's transcription, which OpenAI only
sends when asked (`gpt-4o-mini-transcribe`). GPT Realtime is charged at $0.10
a minute against the Voice budget, above its token price with the
microphone open, so a cap is never exceeded.

`gpt-live` is GPT-Live (`gpt-live-1-codex`) on the ChatGPT sign-in, placed
the way the Codex app places it (`hotline-voice`'s `realtime/live.rs`): a WebRTC call
created at `chatgpt.com/backend-api/codex/realtime/calls` with the login's
bearer and account, joined by a sideband socket at
`wss://api.openai.com/v1/live/<call id>`. The desk is the peer and sends
the person's audio up as Opus over RTP, 20 ms packets at 48 kHz paced by
the adapter and filled with silence when the microphone is quiet or held.
The model's speech comes back on the same peer's `sendrecv` Opus track and
is played as the Codex app plays it: reordered by a small jitter buffer
(40 ms at most for a missing packet), decoded straight to 24 kHz mono (the
front's own rate) with packet-loss concealment, and sent to the window in
pieces of up to 60 ms; quiet between replies is dropped, and a reply's end
waits for the rest of its speech on the track. The sideband carries a PCM
copy of the speech, played only when no RTP comes on the track within 3 s
(the log says which source a call uses and the codec negotiated); what
each side said and the model's work requests come back on the sideband.
It takes no tools on the
session: each client `delegation` names one of the front's tools and takes
that tool's route, as another front's tool call does. There is no
intermediate call assistant. A line for the person, and a delegation's
answered result, go in on the `speakable` channel, which the model says in
its own words rather than verbatim. Each reply logs how its speech reached
the desk (`[voice] GPT-Live reply audio:` its source, length, frames or
chunk sizes, the largest gap between track frames, packets lost, concealed,
late or repeated, and how late its latest piece came against the window's
80 ms start), so a gap in the speech can be told from an artefact of
playback (task-592). In a debug build only, `HOTLINE_VOICE_DUMP=<dir>`
writes each GPT-Live call's track and sideband speech there as two 24 kHz
mono WAVs, to compare. Creating the call logs the instructions' length in bytes and the HTTP status
(`[voice] gpt-live-1-codex session=… call create:`), and each sideband
event received, sent or held for `session.started` logs one line in the
socket providers' style (`… +<ms>ms received event=<type>`): the type, and
only sizes, roles, channels or an error's code besides, never words,
instructions, ids or credentials. Speech chunks are left to the per-reply
line. A session event says how many bytes of instructions the server
echoes against those sent, or that it echoes none.
The sign-in cannot use `responses` delegation: the service refuses its
validation connection with HTTP 401. Its instructions go in once, when the
call is created: the session refuses `session.update` of them
(`immutable_field_update`), so the call's context as it changes goes on the
quiet `commentary` channel as `session.context.append`, the parts of the
same text that changed since the model was last given it, each whole or,
for a long part that only gained lines, its first line and the new lines.
That text leaves out what the call itself carried (the person's lines on
it, the replies to them, and the tools of a turn that has said nothing
yet) and names running work without its latest step, so it changes only
when something reaches the chat from elsewhere, work starts or ends, or
the call posts: when it changed with every tool the teammate ran (44
updates in two and a half minutes on 2026-12-08), the model narrated the
steps. The server stops a reply itself when the person talks; the
adapter reports the person's new turn as a barge-in so the client cuts its
playback. Lines wait for `session.started`. Creating the call is retried on
a 5xx or an unreachable server, and a dropped sideband is joined again. A
session lasts an hour, and the call outlives it: 55 minutes in, or five
minutes before the `expires_at` the server gives, a replacement call is
placed in the background with the conversation so far in its instructions,
and the adapter switches to it between replies (or after 30 s of a reply)
and hangs up the old one; a replacement that cannot be placed is tried again
a minute later. A call the server no longer knows or a failed peer asks the
call runtime to reconnect with its transcript. A replacement that fails
ends the live call with a persistent reason, never as Turn by turn. GPT-Live
costs nothing against the Voice budget.

`gemini` is Gemini Live (`gemini-4-live`) on a Google API key, the key the
desk's Gemini speech uses (`hotline-voice`'s `realtime/gemini.rs`, its own
driver: the protocol shares nothing with the other two sockets). One
WebSocket to `generativelanguage.googleapis.com` speaks `BidiGenerateContent`
with the key in the `x-goog-api-key` header, never in the URL. The first
message is a `setup` holding the whole call: the standing context as the
system instruction, the front's tools as `NON_BLOCKING` function declarations
with `parametersJsonSchema`, the voice (Gemini's 30 prebuilt voices, the
same list its speech offers, Sulafat first), transcription both ways, the
context window and session resumption; nothing else is sent before
`setupComplete`. It hears 16 kHz (`Realtime::input_rate`), so the window's
16 kHz microphone goes up as it came, where the 24 kHz fronts take it
resampled; it speaks 24 kHz. What the protocol leaves to the client:

- A new standing context is a `contextUpdate` of the system instruction,
  sent once the reply in progress ends, the latest winning, and not at all on
  a connection about to be left (the next opens with it).
- A tool result names its call by id and name. One the model should speak
  after is scheduled `WHEN_IDLE`, one it should not `SILENT`, so no reply is
  asked for. The two Google pages disagree on where `scheduling` goes (the
  API reference on the response, the tools guide inside it), so both carry
  it. A result for a call the server cancelled (`toolCallCancellation`), or
  one asked on a connection since replaced, is not sent; a call cancelled
  while held is never delivered.
- A line to say (prefixed `SAY_THIS`) and a text turn are a `clientContent`
  user turn, which cuts off a reply in progress, so each waits until the
  model is not speaking, the caller's turn is heard and no answer is owed,
  and goes once, one at a time.
- The caller's words come as transcription pieces with no ordering promise
  against the reply. They make one `Heard` per caller turn, 300 ms after the
  last piece once the turn ended (its reply began, the reply ended, or 3 s
  of nothing), at most 1.5 s after it ended. A tool call the model makes
  before that turn is heard waits for it, so the core's fresh-words gate
  sees the words first; output nobody asked for opens such a turn too, so a
  call that comes before any transcription waits the same bounded 1.5 s. A
  turn always ends in a `Heard`, an empty one when no words came in time, so
  a held call goes on with the words before it already spent and is refused;
  words that come later are their own `Heard`.
- `interrupted`, or a `voiceActivity` start, is the caller's barge-in:
  `SpeechStarted` once, and the rest of the cut reply is dropped until its
  `turnComplete`. Gemini keeps only what it sent, so the played length has no
  wire event; it is noted in the transcript a fresh session reads.
- After a second without microphone audio the adapter sends
  `audioStreamEnd`, so the server flushes what it holds.
- A connection lasts about ten minutes. A `goAway` moves the call to a new
  connection between replies (at the latest two seconds before the time it
  gives), resumed from the latest resumable `sessionResumptionUpdate`
  handle; that is a `Renewed` with no `Reconnecting`. A lost connection
  reports `Reconnecting`, resumes the same way, three tries a doubling wait
  apart, then `Renewed`. A resumed session keeps the tool calls still
  waiting for a result, so a result that comes after the resume is sent,
  and a call id already delivered is not delivered again if the server
  sends it once more. A refused handle, or none, opens a fresh session
  whose instructions carry the conversation so far, as the other fronts'
  renewals do, with a line for each call the old session left waiting:
  the desk took it, its answer did not reach this session, do not call it
  again.
- The socket is `wss` only; a plain `ws` address is taken only by the
  tests' own server (`cfg(test)` or the `test-support` feature), so the key
  never crosses the network in the clear.

The context window is held tight in one constant: past 16,000 tokens Gemini
drops the oldest turns down to 8,000. Every turn bills the whole retained
context again at the audio input rate, with no caching (the Live API best
practices), so the window decides the cost of a long call. Gemini Live is
charged at $0.12 a minute against the Voice budget: audio heard at $3.00 and
spoken at $12.00 a million tokens, about $0.005 and $0.018 a minute, plus
about 12,000 tokens re-billed at three turns a minute once the window is
full ([pricing](https://aistudio.google.com/docs/pricing)).

Hotline shows no line, card or confirmation about what a provider does with
what is sent on a key (Google's terms, for one, differ between a free-tier
Gemini key and a paid one): the person chose the key and its terms, and
those are between them and the provider.

A call resolves the selected front from the vault at start. The core follows
Settings when `mode` is omitted, requires live for `mode: "front"`, and accepts
Turn by turn only when selected or explicitly requested with `mode: "pipeline"`.
A missing login or budget refuses the live call. `voice.status.liveSelected`
reports selection separately from readiness; a client must not interpret
missing `voiceFront` capability or a missing `front` reply as permission to
switch to Turn by turn. The window streams 16 kHz PCM in 40 ms frames, plays
`frontAudio` at `outputRate`, and answers `frontStop` with `voice.front_barge`.
A live failure ends with `state.liveError`, retained in the snapshot, and the
window offers **Call turn by turn** on the same thread. Older clients
cannot bypass the selected mode by omitting it. Companion clients need to
handle `liveSelected` and `liveError` and expose that explicit choice.

Refusals log provider, rejected event type (correlated through `event_id`),
code and sanitized provider message, never request bodies or credentials.
The six historic dev-log `responses_validation_failed` / `invalid_request_error`
lines lack provider identity. The known matching fault was GPT-Live's
`responses` delegation validation on a ChatGPT login (task-84, commit
`ab5722d5`); the adapter uses client delegation and its regression test checks
the actual session payload. Those historic lines alone cannot establish a
Grok-specific fault.

In the window, a call to a teammate is an inset card under its
conversation's band (`components/Call.tsx` `CallBar`): the band and the call
float together, the teammate's face grown to the card's height and ringed
green while the line is live, the status beside the name, and the
transcript, Hold and Hang up keys under it, with the voice bars between.
A call to the desk grows up out of the rail's dock (`DeskCallCard`), whose
handset key places it and turns green while it is on. With no conversation
open, or the rail closed or showing Settings, either call is a strip atop
the pane. A teammate is called from its composer's soundwave key, the desk
from the dock beside search (`DeskCallKey`), or the title bar while the
rail is closed. While one call is on, the other call keys wait, disabled. A
hang-up folds the card away; trouble stays with Call again and Close.
