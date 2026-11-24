# Voice bench

How long a Hotline Voice call to a teammate takes, stage by stage, on local
models only: the desk's Parakeet hears, a small model on Ollama answers
first (the local front) or the teammate does, Phonon speaks. The harness is
`../voice_bench.rs`; the turns it says are `script.json`.

## Run it

```bash
HOTLINE_VOICE_BENCH_CLIPS=~/Projects/scratch/voice-local \
HOTLINE_VOICE_BENCH_MODELS=~/Projects/scratch/voice-bench/speech-models \
make voice-bench
```

`make voice-bench` builds `hotline` for release (a debug or test build speaks
and hears at other speeds) and runs the ignored test `voice_bench`, which
starts that binary as `hotline serve` on a temporary data directory. It
never reads or writes your own desk or the dev window's `.hotline-dev`. The
server is stopped when the run ends, a failed one included.

Needs:

- **Ollama** running, with the teammate's model and the local front's
  pulled.
- **`HOTLINE_VOICE_BENCH_CLIPS`**: the directory `script.json`'s paths are
  under: `stt/clips/sayNN.wav` (16 kHz mono PCM16 WAV) and
  `tts-endpoint/clips/*.raw` (16 kHz mono 32-bit float).
- **`HOTLINE_VOICE_BENCH_MODELS`**: speech models as a desk keeps them in its
  `speech-models/`, each in a directory named for its id with its
  `model.json`: the hearing model and `phonon-31m-en`. They are copied into
  the throwaway desk, which checks every file's hash before loading it.

Optional:

| variable | default | what |
|---|---|---|
| `HOTLINE_VOICE_BENCH_PATH` | `new` | `new`: the desk ends turns from the whole microphone and a local front answers; `old`: the client ends turns after its own pause and the teammate answers |
| `HOTLINE_VOICE_BENCH_FRONT` | `gemma4:26b-mlx` on `new`, none on `old` | the local front's Ollama model (`settings.voice.localFront`); `off` for none |
| `HOTLINE_VOICE_BENCH_SPEC` | on | `off` stops the local front starting a turn at the provisional mark (`"speculate": false`) |
| `HOTLINE_VOICE_BENCH_MODEL` | `gemma4:e4b-mlx` | the teammate's Ollama model, also the call assistant's |
| `HOTLINE_VOICE_BENCH_STT` | `parakeet-tdt-110m-en` | the desk model that hears; `110m` and `v3` (`parakeet-tdt-0.6b-v3`) name the two Parakeets |
| `HOTLINE_VOICE_BENCH_ACK` | on | `off` turns the desk's acknowledgement off (used only by turns the teammate answers) |
| `HOTLINE_VOICE_BENCH_PAUSE` | 1200 | `old` only: ms of quiet after the last voiced frame before the client ends the turn |
| `HOTLINE_VOICE_BENCH_TURNS` | all 30 | say only the first N turns |
| `HOTLINE_VOICE_BENCH_OUT` | none | a directory to keep `report.tsv`, the desk's `serve.log` and the call's thread (`<call id>.jsonl`: what was said, and what the teammate wrote) in |
| `HOTLINE_VOICE_BENCH_OLLAMA` | `http://127.0.0.1:11434` | where Ollama answers |

## What it does

One call to a new teammate (Hotline Agent on the Ollama model), placed over
the loopback Door as the window places one: `streamAudio`, Turn by turn.
The teammate has the least a Hotline Agent teammate can hold: workspace
reach on the throwaway workspace (its shell runs in the sandbox and writes
only there), no MCP servers, no computer, no background work, and its web
search turned off (the desk lends web search to every teammate otherwise). There is no
switch for a teammate with no tools at all; the report names the tools it
held.

On `new`, the call asks the desk to end its turns (`endpoint: true`, with
`locale: en-US` as the window sends its language) and sets the local front. Once the front says it is warm, each clip goes up as
the window's microphone does on such a call: `voice.listen` in 40 ms pieces
in real time, from 400 ms before the voice and on through the quiet after
it, until the desk's `endpoint` event commits the turn. The harness then
waits for the call to listen again and for work the front handed over to be
over (at most 90 s), so a result is not said over the next turn.

On `old`, each clip goes up as live PCM (`voice.audio`) in 200 ms chunks
from 400 ms before the voice, as the old window's `PcmTurn` did, and the
turn ends `HOTLINE_VOICE_BENCH_PAUSE` after the clip's last voiced 10 ms
frame (above -45 dBFS), with that measured pause as `silenceMs`. It then
waits for the call to go back to listening.

Either way it waits 0.8 s more before the next clip.

## What it reports

A row per turn and p50/p90 per mark over turns 2 to 30 (turn 1 carries the
call's cold start and is left out). Every number is ms after the last voiced
frame: on `new` the one the desk's endpointer heard (`from=voice`), on `old`
the client's pause before its commit.

From the desk's `[voice] marks` line:

| mark | when |
|---|---|
| `endpoint_prov` | the endpointer's provisional mark in the pause that committed |
| `commit` | the desk took the turn as over |
| `stt_final` | the words were heard |
| `first_token` | the answering model (the local front, or the teammate) wrote anything, thought or reply |
| `first_unit` | the first piece of its reply ready to say |
| `tts_first` | the voice had that piece's first audio |
| `handed` | the first clip of the teammate's own went out to the clients: first words |
| `ack` | the desk's acknowledgement went out, on turns that had one |
| `stt` | `stt_final` less `commit`: how long hearing took once the turn was over |
| `resumed` | ms after commit the person's voice began again, from the desk's `[voice] resumed` line |

With a local front, a turn may start at the provisional mark and be held
until the commit (speculation): its `first_token`, `first_unit` and
`tts_first` can then come before `commit`, and the line says `spec=hit`
(kept), `miss` (the committed words or request differed, started again) or
`cancelled` (the person carried on; the last speculation of the turn was
thrown away and none was left at the commit). First words on finished
phrases are broken out by it, and a last table counts every speculation on
the call by outcome and why, from the desk's `[voice] spec` lines.

`verdict` is the completeness rule's call on the pause that committed
(`finished` commits at 550 ms, `unfinished` at 1200, `-` when no draft
landed in the pause), and first words are broken out by it. `route` is the
local front's for the turn (`answer`, `lookup`, `handoff`, `silent`,
`refused`, `failed`, `fallback` when the teammate answered instead), and
the routes are counted. Turns that went wrong are listed: timed out,
committed before the clip's voice was over, nothing said, or more than one
line said on a turn that handed nothing over. A clip's voice is its runs of
at least 50 ms above -45 dBFS: the endpoint clips end on a click seconds
after the words, which the first bench took for voice. A last table gives `stt` by speech length, since the desk hears a
turn whole at its end (`transcribe_live` in `speech/local.rs`), so longer
speech takes longer to hear.

From the client: `c_heard` (the `heard` event arrived), `c_first_sound` (the
first clip of any line after the commit arrived, an acknowledgement
included), the words heard, and every line said for the turn.

## What it does not cover

- **The microphone and the speaker.** Clips are fed at the wire, so capture,
  the window's level meter, playback and the client's jitter all fall
  outside. No client reports when it played the first clip, so the desk has
  no `first_played`; `c_first_sound` is arrival at a client on loopback.
- **The old window's turn detector.** On `old` the harness uses its pause
  and chunking but its own voiced test. Clips with 1200 ms mid-phrase pauses
  are left out of the script, because a 1200 ms pause cuts them in two.
- **The phone.**
- **Calls with the Mac's own recognizer** (`voice.text`, `voice.partial`),
  where hearing happens before the desk sees anything, and **live calls**.
- **Speech the person makes while the teammate answers.** Turns never
  overlap here, and the microphone is not sent while the call speaks.
- **The teammate's own work.** A hand-off is timed to the front's first
  words; the result comes later and is not measured.
