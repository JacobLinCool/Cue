<p align="center">
  <img src="assets/Cue.svg" width="88" alt="">
</p>

<h1 align="center">Cue</h1>

<p align="center">
  <b>Keep listening. Your notes will keep up.</b><br>
  Live transcription and a free-form canvas, side by side, in a native Mac app.
</p>

<p align="center">
  <img src="docs/images/cue.png" width="860" alt="A talk transcribed on the left. On the right, a canvas with a diagram, and three clear versions of the hasty note “why ema no collapse”.">
</p>

In a good talk, the moment you stop to write a proper sentence is the moment you miss the next one. Cue writes down what is said, so you only write down what you think.

## Why you will like it

**Type three words. Get a note you can still read next month.**
Jot down `why ema no collapse` and Cue offers up to three clear sentences you may have meant. Pick one, or press Enter to keep your own words. It never answers for you and never summarizes the talk. The thinking stays yours.

**Every note finds its place.**
Your note lands beside the sentence it is about, even if the speaker has already moved on.

**Think in more than text.**
Write, sketch, draw arrows, paste screenshots and links. Open as many canvases as you like next to the transcript, and fold away the ones you don't need.

**Mark what matters.**
Drag across the transcript to highlight it. One click shows only the highlights.

**A lost connection doesn't lose the meeting.**
Add a backup and it takes over when the main service drops out. Turn on recording and the audio is kept until you press Stop, whatever happens to the transcription. Later, click the time beside a sentence to hear it again.

**Online or entirely on your Mac.**
Use the cloud, use your own computer, or let one stand in for the other. You decide which comes first.

**Ask your coding agent about any note.**
Every note is also a plain folder on your Mac, updated while people are still talking. Copy its path into Claude Code or Codex and ask.

**Meetings you already recorded count too.**
Import an audio file and take notes on it in the same way.

## Get started

Cue is at an early stage and is built from source. You need a Mac with macOS 14.2 or later, [Rust](https://rustup.rs) and the Xcode command line tools.

```sh
./macos-app.sh
open target/Cue.app
```

Then open Settings, the last icon in the toolbar, and choose how to transcribe:

- **In the cloud**: paste a [Gemini API key](https://aistudio.google.com/apikey). It also covers suggestions for your notes.
- **On your Mac**: under **Models**, download one model for speech in Chinese and English, and others for suggestions if you want them. No account needed.

Press **Start**, and begin to listen. Cue speaks English and Traditional Chinese (繁體中文), and follows the language of your system.

Just want to look around? Open the sample note, no key or download needed:

```sh
cp example.cue.json practice.cue.json
cargo run --locked --release -- --open practice.cue.json
```

## Your notes are yours

- Notes, drawings and recordings are plain files on your computer.
- With cloud services on, they receive the audio to transcribe, and Google receives your quick notes with the sentences around them. Their prices and terms apply.
- With cloud services off, none of it leaves your computer.
- Recording is off until you turn it on. Please ask the people in the room before you transcribe or record.

## Learn more

- [User guide](docs/guide.md): everything Cue can do, with shortcuts
- [Development](docs/development.md): how it works, building and testing
- [Experiments](docs/experiments/README.md): what we measured, and what we learned

Icons by [Lucide](https://lucide.dev).
