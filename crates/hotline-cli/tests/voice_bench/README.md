# Voice bench

How long a Turn by turn call to a teammate takes, stage by stage, on local
models only: the desk's Parakeet hears, the teammate thinks on Ollama, Phonon
speaks. The harness is `../voice_bench.rs`; the turns it says are
`script.json`.

## Run it

```bash
HOTLINE_VOICE_BENCH_CLIPS=~/Projects/scratch/voice-local \
HOTLINE_VOICE_BENCH_MODELS=~/Projects/scratch/voice-bench/speech-models \
make voice-bench
```

`make voice-bench` builds `hotline` for release (a debug or test build speaks
and hears at other speeds) and runs the ignored test `voice_bench`, which
starts that binary as `hotline serve` on a temporary data directory. It
never reads or writes your own desk or the dev window's `.hotline-dev`.

Needs:

- **Ollama** running, with the teammate's model pulled.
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
| `HOTLINE_VOICE_BENCH_MODEL` | `gemma4:e4b-mlx` | the teammate's Ollama model, also the call assistant's |
| `HOTLINE_VOICE_BENCH_STT` | `parakeet-tdt-110m-en` | the desk model that hears |
| `HOTLINE_VOICE_BENCH_ACK` | on | `off` turns the desk's acknowledgement off |
| `HOTLINE_VOICE_BENCH_PAUSE` | 1200 | ms of quiet after the last voiced frame before the client ends the turn |
| `HOTLINE_VOICE_BENCH_TURNS` | all 30 | say only the first N turns |
| `HOTLINE_VOICE_BENCH_OUT` | none | a directory to keep `report.tsv` and the desk's `serve.log` in |
| `HOTLINE_VOICE_BENCH_OLLAMA` | `http://127.0.0.1:11434` | where Ollama answers |

## What it does

One call to a new teammate (Hotline Agent on the Ollama model), placed over
the loopback Door as the window places one: `streamAudio`, Turn by turn,
live PCM in. For each clip it streams 200 ms chunks in real time, from 400 ms
before the voice, as the window's `PcmTurn` does, and ends the turn
`HOTLINE_VOICE_BENCH_PAUSE` after the clip's last voiced 10 ms frame (above
-45 dBFS), with that measured pause as `silenceMs`. It then waits for the
call to go back to listening, and 0.8 s more, before the next clip.

## What it reports

A row per turn and p50/p90 per mark over turns 2 to 30 (turn 1 carries the
call's cold start and is left out). Every number is ms after the last voiced
frame.

From the desk's `[voice] marks` line:

| mark | when |
|---|---|
| `commit` | the desk took the turn as over (the client's pause, today) |
| `stt_final` | the words were heard |
| `first_token` | the teammate's model wrote anything, thought or reply |
| `first_unit` | the first sentence of its reply ready to say |
| `tts_first` | the voice had that sentence's first audio |
| `handed` | the first clip of the teammate's own went out to the clients |
| `ack` | the desk's acknowledgement went out, on turns that had one |
| `stt` | `stt_final` less `commit`: how long hearing took once the turn was over |
| `resumed` | ms after commit the person spoke again, from the desk's `[voice] resumed` line |

`endpoint_prov` and `resumed` stay empty until the desk endpointer writes
them. A last table gives `stt` by speech length, since the desk hears a
turn whole at its end (`transcribe_live` in `speech/local.rs`), so longer
speech takes longer to hear.

From the client: `c_heard` (the `heard` event arrived) and `c_first_sound`
(the first clip of any line arrived, an acknowledgement included).

The desk line also carries `spec` and `pauses` once speculation and the desk
endpointer set them.

## What it does not cover

- **The microphone and the speaker.** Clips are fed at the wire, so capture,
  the window's level meter, playback and the client's jitter all fall
  outside. No client reports when it played the first clip, so the desk has
  no `first_played`; `c_first_sound` is arrival at a client on loopback.
- **Where the window decides the turn is over.** The window's `TurnDetector`
  runs in TypeScript; the harness uses its pause and the same chunking, but
  its own voiced test. Clips with 1200 ms mid-phrase pauses are left out of
  the script, because today's 1200 ms pause cuts them in two.
- **The phone**, which sends no `silenceMs`, so the desk's marks for its
  turns run from the commit (`from=commit`).
- **Calls with the Mac's own recognizer** (`voice.text`), where hearing
  happens before the desk sees anything, and **live calls**.
- **Speech the person makes while the teammate answers.** Turns never
  overlap here.
