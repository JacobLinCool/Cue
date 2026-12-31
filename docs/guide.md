# User guide

Cue follows the language of your system if that is Traditional Chinese, and is in English otherwise. You can choose the other one in Settings, under **General → Interface language**.

[Taking notes](#taking-notes) · [Quick notes](#quick-notes) · [Canvas](#canvas) · [Columns](#columns) · [Sound](#sound) · [Recordings](#recordings) · [Importing audio](#importing-audio) · [Library](#library) · [Folders for other programs](#folders-for-other-programs) · [Export](#export) · [Settings](#settings) · [Choosing models](#choosing-models) · [When a service fails](#when-a-service-fails) · [Privacy](#privacy)

## Taking notes

1. Make sure that everyone agrees to be transcribed, then press **Start**. The status beside the button shows whether Cue is connecting, transcribing or reconnecting. If something goes wrong, a message above the note says why.
2. Pale text is still being recognized. It becomes part of the note once it is final.
3. Drag across final text to highlight it, and drag again to remove the highlight. A drag may run backwards or across several sentences. **Show only highlights**, the pen icon above the transcript, filters the transcript and leaves the canvas as it is.
4. The page follows the latest sentence. It stops following while you write, choose a tool or scroll back. Press **Back to latest** to follow again.
5. Press **Stop**. The button shows **Finishing…** until the last sentence is final.

If you close the window while transcribing, Cue asks first. **Stop and close** waits for the last sentence and saves the note.

## Quick notes

Each canvas has an input box at the bottom. A few words are enough, and grammar does not matter.

| Key | What it does |
| --- | --- |
| Enter | Puts your own words on the canvas |
| ↑ then Enter | Puts the chosen suggestion there. You can also click it. |
| ⇧ Enter | Starts a new line |
| Esc | Clears the choice, then hides the suggestions, then leaves the box |

- **Suggestions** appear shortly after you stop typing. There are at most three, each a different thing you may have meant, with the most likely one nearest to the box. They do not answer your question.
- **Placement.** A sent note is saved and shown at once, then moves beside the sentence it is about. Cue compares it with about ten recent sentences. If no model can decide, time does: the note goes beside the sentence you heard when you began typing, or, if you took more than 30 seconds, beside the one you heard when you sent it. A note that you have edited or moved stays where you put it.
- When nothing is being transcribed, Cue looks at the sentences around the part of the page you are reading.
- One undo removes the whole note.
- An unsent draft stays when you switch notes, and is gone when you quit Cue.

## Canvas

Click an empty spot and write. Click existing text to edit it, and press Esc when done.

| Action | How |
| --- | --- |
| Select and move | V, then drag. Arrow keys move by 1 pixel, with Shift by 10. |
| Resize | Drag a corner of a shape or an end of a line. The handle at the right of a text block sets where it wraps. |
| Text and pen | T for text, P for freehand. Double-click a selected text block, or press Enter, to edit it. |
| Shapes | L line, A arrow, R rectangle, D diamond, O oval. Hold Shift for 45° lines and equal sides. |
| Color and fill | Set them for the next stroke, or select something and change it. |
| Copy and delete | ⌘D duplicates, Delete removes. ⌘C and ⌘X work on text blocks. E is the eraser. |
| Undo and redo | ⌘Z and ⌘⇧Z, up to 100 steps on each canvas since the note was opened. Esc cancels a drag. |

On other systems use Ctrl in place of ⌘.

**Images.** Copy a picture or screenshot and press ⌘V. Drag to move it, or drag a corner to scale it. PNG, TIFF, JPEG, BMP, WebP and GIF work. Only the first frame of an animation is kept.

**Links.** Paste an address and it becomes a text block. Click the blue underlined text with the text tool to open it. To change it, select the block and press Enter. Cue does not fetch previews.

The transcript and the canvases scroll together. When the transcript wraps differently or is filtered, canvas objects stay where they are, so the sentence beside them may change.

## Columns

The transcript is always the first column. Every other column shows a canvas.

- **Add** a column with the icon at the right end of the last header. If you closed a canvas before, you can choose to reopen it.
- **Switch** what a column shows by clicking its title. If another column already shows that canvas, the two change places.
- **Fold** a column with the icon in its header, and click the narrow strip to open it. Transcription goes on while its column is folded.
- **Close** a column from its title menu. The canvas stays in the note and in exports.

With several canvases, the toolbar and shortcuts work on the one whose title is shaded. Click another canvas to switch.

Versions of Cue from before columns existed do not know about additional canvases and lose them when they save. Do not edit such a note with an old version.

## Sound

Two icons at the top right turn the microphone and the computer's sound on and off, before or during transcription. The line below each icon shows its level.

- **Microphone** suits a conversation in the room. It is the only source that is on when Cue starts.
- **Computer sound** takes what the default output plays, including other apps and notifications.
- **Both** suit online meetings. They are mixed, and speakers are not told apart. Wear headphones, as there is no echo cancellation.

With both off, the clock goes on and nothing is transcribed.

Computer sound needs macOS 14.6 or later, and permission for the microphone and for recording the screen and system audio. If macOS asks, allow it and reopen Cue. After changing the default device, turn its source off and on. If the output device also has inputs, Cue declines to record it, so that it does not pick up a microphone by accident. Choose another output.

A moving level shows that sound reaches Cue. It does not show that the sound was transcribed. Very quiet speech that barely moves the line may be left out.

## Recordings

Turn on **Save recording** with the icon beside the sound sources or in Settings. It applies from the next start and is off at first. Make sure that everyone agrees to be recorded.

Recording starts as soon as you press Start and ends when you press Stop. It does not depend on transcription. An hour takes about 115 MB. If the disk cannot be written for a while, Cue warns you and keeps about ten minutes in memory while it tries again. After that, the recording may be incomplete.

**Listen to a sentence.** Point at a sentence and click the time on its left to play from there. The sentence being played is shaded, and the page follows it. If you scroll away, the page stays where you are until you press the target icon in the player.

- Space pauses and goes on, unless you are writing. Drag the line to move, and click **1×** to play faster.
- Playing is not possible while transcribing, because the microphone would pick up the sound.
- A time without a play sign has no recording. If some sessions of an older note were not recorded, Cue cannot tell where its recordings belong. You can still play them from the list.
- Playing inside Cue works on macOS. On other systems recordings open in the system's player from the list.

Under **Library → Recordings** you can play a whole recording of the open note, find its file, transcribe it again or delete it. Turning off the setting does not delete earlier recordings.

## Importing audio

Choose **Import audio**, pick a file, check the language and confirm. The result becomes a new note, and you can go on working meanwhile. The original file is not changed.

- WAV, MP3, AIFF, AAC, OGG, FLAC, MPEG, M4A, OPUS and WEBM files up to 2 GB and 8 hours are accepted.
- The button reads **Upload and transcribe** when the file will go to Google, and **Transcribe** when it stays on this computer.
- Import uses Gemini or the downloaded speech model, whichever is first in your order. A file meant for this computer is never sent to Google, even if transcribing it here fails. If Gemini fails, the downloaded model takes over.
- Transcribing files on this computer works on macOS only. Some formats, such as WEBM, may have to be converted first.
- If a note cannot be saved, press **Save again** before you quit. You do not have to upload the file again.

After an upload, Cue asks Google to delete the file and the job. This may fail if the connection drops or Cue is forced to quit, so watch for the warning. Canceling does not guarantee that nothing is charged.

## Library

Cue opens in the library, so that a new meeting does not end up in the last note. Choose a note, or create one. A note without a name gets the date and time.

- **⌘K** searches note names, and Enter opens the first result.
- The plus sign beside a note's title starts a new note at once.
- **Copy path**, **Rename**, **Archive** and **Delete** appear when you point at a row. An archived note keeps its images and recordings, and can be restored from **Archived**.
- **Delete** removes a note with its images, recordings and folder. The size of its recordings is shown below its name. Press **Undo** or ⌘Z to bring back what you deleted, one after another, for as long as you stay in the library. When you leave it, everything deleted goes to the Trash of macOS. On other systems it is gone for good.

You can look around the library while transcribing. To switch notes, stop first. Switching clears the undo history.

On macOS, notes are in `~/Library/Application Support/app.Cue.CueNotes/`. They are saved as you work. To move a single note, export it. Do not run several copies of Cue at once.

A note opened with `--open` is saved back to that file as you work, so make a copy first if you want to keep the original.

## Folders for other programs

Every note, archived ones included, has a folder in `~/Cue`, named after the note. Claude Code, Codex and other programs can read it.

- `transcript.txt` has one sentence on each line, after its time. Highlights are in `<mark>` tags.
- `note.md` has your notes, and points to the transcript.
- Drawings are SVG files that include the text on the canvas. Pasted images are PNG files.

The folder icon in the toolbar copies the path of the open note's folder. For any other note, point at its row in the library and choose **Copy path**. Give an agent `~/Cue` itself to ask about all notes.

While you transcribe, each sentence is added as soon as it is final. An agent sees what was there when it read the file, so ask it to read again for the latest.

The folders only follow the notes. Cue writes over changes made to these files, but leaves other files that you put there. Renaming a note renames its folder, so a path copied earlier stops working. Deleting a note takes the whole folder along, with any files that you added. Recordings and keys are not included.

## Export

Export creates a new folder in Downloads with

- a Markdown file with the text and pictures in the order of the canvas,
- the canvas as PNG and SVG,
- a `.cue.json` file that Cue can open again.

It never replaces an earlier export. Recordings, keys and device settings are not included. While transcribing, only the text that is already final is exported.

## Settings

Open **Settings** from the toolbar. Transcription goes on meanwhile. Press Esc to return.

- **Cloud services** holds your Gemini API key and any other transcription services. OpenAI and Groq are built in, and any service with the OpenAI format for `/audio/transcriptions` can be added, including your own server. Addresses must use HTTPS, except on this computer.
- **Models** sets which model does what. See below.
- **General** sets the language of the interface, the language that is spoken in the current note, and whether to save recordings. Leave the spoken language empty to detect it, or separate several codes with commas. It applies from the next start.

## Choosing models

Under **Settings → Models** each kind of work has its own list. Cue uses the first model that works and turns to the next one when it does not. **Move up** changes the order. A model that is switched off is never used and receives nothing. The numbered ones are those in use.

| Work | In the cloud | On this computer |
| --- | --- | --- |
| Transcribe | Gemini, services you add | X-ASR, 175 MB, Chinese and English |
| Tidy up notes | Gemini | Qwen3.5-4B, 2.8 GB<br>MiniCPM5-2B, 1.6 GB<br>the model built into macOS |
| Find the sentence | Gemini | d1-2B, 1.1 GB<br>the model built into macOS |

The cloud comes first unless you change it, and a downloaded model becomes the backup. To work on this computer first, move its model to the top. To stay offline, switch off everything in the cloud.

- For tidying up notes, start with Qwen3.5-4B. It uses about 3.3 GB of memory. MiniCPM5-2B needs about 2 GB and strays from the note more often.
- The downloads for the last two kinds of work need a Mac with Apple silicon.
- The built-in model needs macOS 26 with Apple Intelligence. It is off for tidying up notes, because it often copies the talk or changes the language.
- Models are loaded when needed and leave memory after ten idle minutes. One that is new or has not been used for long may need up to half a minute to start. Usually it takes about a second.
- d1-2B has [its own licence](https://huggingface.co/LiquidAI/d1-2B/blob/main/LICENSE). Read it before commercial use. The other downloads are under Apache-2.0.

## When a service fails

With a backup, transcription moves to it about four seconds after Gemini drops out. The sentence being spoken goes to the backup as a whole, so nothing is doubled or cut in half. Cue keeps trying to reach Gemini and returns to it between sentences. The status shows which backup is at work.

Without a backup, Cue reconnects and catches up on about the last minute of sound. What is older than that is not transcribed, and Cue tells you so.

If nothing can transcribe and recording is on, the status reads **Recording only**. You can transcribe the recording later.

Chinese text from backups is converted to the script of the note: Simplified if that is its only language, otherwise Traditional. Characters are converted one by one, and words are not replaced by regional ones.

## Privacy

- **Transcription.** The sound from the sources you turned on goes to the service in use. A backup service receives sound only when its turn comes.
- **Quick notes.** With a Gemini key saved and Gemini switched on, your draft and about ten sentences around it go to Google as text, even if those sentences were transcribed on this computer. Cue asks Google not to store requests for suggestions. With a free key, Google may use the content to improve its products.
- **On this computer.** With everything in the cloud switched off, sound, transcripts and drafts stay here. Canvases and images are never uploaded.
- **Note folders** in `~/Cue` can be read only by your user account and stay on this computer. An agent that you give a path to may send what it reads to its provider.
- **Keys** are stored as plain text in the Cue folder, readable only by your user account, and are not in the system keychain. Any program that runs as you can read them. Removing a key in Cue does not revoke it at the provider. Without a saved key, Cue uses the `GEMINI_API_KEY` environment variable if there is one.
- **Notes** are stored as plain text.
