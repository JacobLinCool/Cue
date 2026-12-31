# Development

Cue is written in Rust with [GPUI](https://www.gpui.rs). The core library has no user interface and can be built and tested alone.

## Build

On macOS, install stable Rust, the Xcode command line tools and the Metal tools.

```sh
cargo run --locked --release    # run
./macos-app.sh                  # build target/Cue.app
```

The app gets a local signature and is not notarized. A build without `--release` draws about ten times slower, so do not use one for a real meeting.

Linux needs a graphical desktop, Vulkan, ALSA and xkbcommon. Computer sound also needs PulseAudio, or PipeWire with its PulseAudio service, and `pactl` and `parec` from pulseaudio-utils. Windows takes computer sound through WASAPI loopback.

The first build downloads a prebuilt library for `sherpa-onnx` from its GitHub releases. The core alone (`--no-default-features`) does not need it.

## Test

These are the checks that CI runs. They need no key, network service or sound device.

```sh
cargo fmt --all -- --check
cargo test --locked --lib --no-default-features
cargo check --locked --all-targets
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked --all-targets --all-features
./macos-app.sh && codesign --verify --strict target/Cue.app
```

`--all-features` includes tests that drive the real interface in a GPUI test window. The core tests use synthetic sound, a simulated WebSocket and a simulated clock. One of them runs a 21-minute session and checks every packet, reconnection, sentence and timestamp.

### With local models

These run real models and do not contact Gemini. Missing models are downloaded to the folder you name, about 6 GB in total.

```sh
CUE_DATA=folder cargo test --lib local_models_suggest -- --ignored --nocapture
CUE_DATA=folder CUE_SPEECH=audio cargo test --lib transcribes_a_file_offline -- --ignored --nocapture
CUE_MODEL_DIR=folder CUE_SPEECH=speech.wav cargo test --locked --lib --features local-asr transcribes_a_file -- --ignored --nocapture
```

The last one takes a downloaded speech model and a 16 kHz mono WAV.

### With Gemini

These send data to Google and may cost money. They need `GEMINI_API_KEY`.

| Command | What it does |
| --- | --- |
| `./verify-gemini.sh` | Sends short synthetic speech from `say`. Checks two turns on one connection, then session resumption. Also reads the key from `.env`. |
| `cargo test --locked --lib --no-default-features import::tests::live_synthetic_audio -- --ignored --exact` | Transcribes the file in `CUE_TEST_AUDIO` through the import path. |
| `cargo test --locked --lib --no-default-features gemini_soak -- --ignored --nocapture` | Streams the 16 kHz mono 16-bit WAV in `CUE_SOAK_AUDIO` at real speed. Fails if the queue overflows or a sentence is skipped. |

If the server gives no resumption token, that check is inconclusive. A pass does not show that the server kept every packet that was not yet final.

Real microphones and computer sound have to be tried by hand.

## How it works

### Sound and recording

Capture and recording start first and end only when Stop is pressed. They wait for no transcription service. The sources are mixed at half gain each into one 16 kHz mono stream. If a source fails or its queue is full, that source is closed and the other goes on. The recording is a 16-bit WAV of the mix, with silence kept so that times match.

A note keeps the name of each recording and the time in the note at which it starts (`src/recordings.rs`). Sentence times and recordings count the same samples, so the difference is the place to play from. For notes from before this was kept, the places are worked out from the lengths, but only if these add up to the time of the note. Playback (`src/playback.rs`) uses `AVAudioPlayer`. Tests use a silent stand-in, and one ignored test plays without volume on a real device.

### Streaming to Gemini

- **Sentences.** Cue marks where speech begins and ends. A segment starts at a louder sound and includes the 0.3 seconds before it. It ends after 400 ms of quiet, once it is at least 3 seconds long, or after 15 seconds. Background noise is not sent.
- **Connections.** [A stream may last 10 minutes](https://aistudio.google.com/docs/models/gemini-transcribe-live-1#feature-support-and-limitations), so Cue changes connections between segments after minute 9, at 9:30 at the latest. After 45 seconds without speech it lets the connection go, and connects again at the next speech.
- **Sending again.** One segment at a time waits for its final text. If a connection fails, only that segment is sent again, up to four times. After that it is skipped with a notice. Final segments are never sent again. Cue does not rely on session resumption, as the protocol does not confirm individual packets.
- **No final text.** Gemini sometimes reports the end of a segment without a final text. After about 2 seconds Cue uses the last preview, or treats the segment as empty, and opens a new connection.
- **Queue.** About 60 seconds of sound wait in memory during an outage.

### Order and backups

Each kind of work has an ordered list of models (`src/models.rs`). For transcription, backups take over about 4 seconds after Gemini fails. Cue tries Gemini again every 15 to 60 seconds, or every 5 minutes if the key or quota was refused. When other models come before Gemini, Gemini only gets the segments that they fail.

For quick notes, a model that fails is tried last for 30 seconds, or for 5 minutes if it was refused. Suggestions from Gemini vary a lot in speed, so a second request starts after 1.5 seconds and the first answer wins.

### Models on this computer

- Speech runs in the process through [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), with an 8-bit version of [X-ASR](https://huggingface.co/GilgameshWind/X-ASR-zh-en). It spells out English numbers, which Cue turns into digits where the meaning is clear.
- Language models run in [llama.cpp](https://github.com/ggml-org/llama.cpp), one process for each. It listens on this computer only, with a random port and key, and ends with the app. Its 18 MB download comes with the first such model. Downloads are checked against fixed checksums.
- The model built into macOS is reached through a small Swift helper, `macos/cue-apple.swift`.
- Downloaded writers get about ten sentences with the most relevant one marked. The built-in one gets that sentence only. The [experiments](experiments/README.md#how-much-of-the-talk-should-a-small-model-see) explain why.

### Languages

Every text of the interface stands in the code in both languages, as `t!("設定", "Settings")`, or `tf!` when values are filled in (`src/language.rs`). A text without its other version does not compile. Texts that macOS shows, such as permission requests, are in `Info.plist` and `macos/*.lproj`.

### Saving and drawing

A background thread writes notes and syncs them to disk. Switching notes and quitting wait for it. Only the part of a note near the visible area is drawn, so a frame does not cost more as the note grows.

The folders in `~/Cue` are written by a second thread (`src/folders.rs`), so that saving never waits for them. A hidden `.cue-note` file marks a folder as Cue's and tells which note it belongs to. Folders without it are never changed. At launch, folders older than their note are made again. Raise `FORMAT` when the files are to be written differently.

What is deleted moves to `deleted` beside the notes, with the readable folder, and moves back on undo (`src/deleted.rs`). Leaving the library or quitting puts it in the Trash. What a crash leaves there goes to the Trash at the next launch. Tests never use the real Trash.

## Project notes

- `Cargo.lock` is kept so that builds use the same dependencies.
- `vendor/xattr` is xattr 0.2.3 with its original licence and small changes for Linux, Android and macOS.
- `assets/Cue.svg` is the source of the logo. Interface icons are from lucide-static 0.468.0, with their licence in `assets/lucide`.
