#[macro_use]
extern crate cue_notes;
mod assets;
mod backups;
mod board;
mod canvas_tools;
mod closing;
mod columns;
mod composer;
mod credentials;
mod deleted;
#[cfg(all(test, feature = "ui-tests"))]
mod desktop_tests;
mod file_import;
mod folders;
mod library;
mod manager;
mod models;
mod note_text;
mod playback;
use library::Library;
use manager::{Manager, Page};
mod settings;
mod status;
mod ui;
use board::{Gesture, Item, NoteEditor, Surface};
use cue_notes::assist::Assistant;
use cue_notes::audio::Source;
use cue_notes::language::Language;
use cue_notes::layout::View;
use cue_notes::{Book, Pos, Segment, canvas_filename, live, snap, stamp};
use gpui::{prelude::*, *};
use gpui_component::{
    Root,
    input::{InputEvent, InputState},
};
use gpui_component::{Theme, ThemeMode};
use live::Event;
use status::Status;
use ui::button;

use cue_notes::paper::{Tool, XY, svg};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const FOLLOW_POSITION: f32 = 0.45;
/// Above the first line of the transcript.
const TOP_SPACE: Pixels = px(8.);

/// One frame's step on the way of the page to a place `gap` away. It glides to
/// what is near, but does not travel through a long note.
fn glide(gap: Pixels, height: Pixels) -> Pixels {
    if gap.abs() > height || gap.abs() < px(2.) {
        gap
    } else {
        gap * 0.3
    }
}

fn time_label(at: Option<u64>) -> Div {
    div()
        .w(px(60.))
        .flex_shrink_0()
        .pl_4()
        .pt(px(6.))
        .line_height(px(25.))
        .text_xs()
        .text_color(rgb(ui::MUTED))
        .child(at.map(stamp).unwrap_or_else(|| "—".into()))
}

fn local(b: Bounds<Pixels>, p: Point<Pixels>) -> XY {
    [
        ((p.x - b.left()) / b.size.width.max(px(1.)) * 500.).clamp(1., 499.),
        f32::from(p.y - b.top()).max(1.),
    ]
}

/// Measured heights of transcript rows at one column width. Rows far from the
/// viewport render as one spacer of the same height, so a frame costs about the
/// same for a five-minute note and a three-hour one.
#[derive(Default)]
struct RowHeights {
    width: Pixels,
    // (text length, height) of each segment's row. The length guards against a
    // replaced transcript reusing stale heights.
    rows: Vec<Option<(usize, Pixels)>>,
}

impl RowHeights {
    fn get(&self, i: usize, len: usize) -> Option<Pixels> {
        match self.rows.get(i) {
            Some(Some((l, h))) if *l == len => Some(*h),
            _ => None,
        }
    }

    fn set(&mut self, i: usize, len: usize, height: Pixels) {
        if self.rows.len() <= i {
            self.rows.resize(i + 1, None);
        }
        self.rows[i] = Some((len, height));
    }
}

// Captured turn offsets share one origin across reconnects. Saving advances
// Book.elapsed, so retain the origin until the last buffered final arrives.
struct LiveRow {
    session_start: u64,
    at: u64,
    preview: String,
}

impl LiveRow {
    fn new(session_start: u64) -> Self {
        Self {
            session_start,
            at: session_start,
            preview: String::new(),
        }
    }

    fn start_turn(&mut self, offset: u64) {
        self.at = self.session_start + offset;
        self.preview.clear();
    }

    fn commit(&mut self, book: &mut Book, text: String) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        book.segments.push(Segment {
            at: Some(self.at),
            text,
            marks: vec![],
        });
        self.preview.clear();
        true
    }
}

/// A message that stays above the workspace until it is dismissed or resolved.
struct Notice {
    message: String,
    // Offer a way to the settings when the cause is likely the key or language.
    settings: bool,
}

struct Desk {
    source: Source,
    active: Source,
    control: Option<tokio::sync::mpsc::UnboundedSender<live::Change>>,
    revisions: [u64; 2],
    warnings: [Option<String>; 2],
    gap_warning: Option<String>,
    levels: [f32; 2],
    // One entry for each canvas of the note, and the one the tools apply to.
    surfaces: Vec<Surface>,
    canvas: usize,
    tool: Tool,
    color: u32,
    stroke_width: f32,
    filled: bool,
    canvas_focus: FocusHandle,
    // The quick note fields, by note file and canvas. Drafts survive switching notes.
    composers: std::collections::HashMap<composer::Place, composer::Composer>,
    assistant: Assistant,
    selection: Option<Item>,
    gesture: Option<Gesture>,
    // Text blocks wrap at the canvas width, so their sizes belong to one column width.
    sizes_width: Pixels,
    book: Book,
    library: Library,
    autosave: library::Autosave,
    manager: Option<Manager>,
    file_import: file_import::FileImport,
    recording: Option<PathBuf>,
    // The recordings that sentences can be played from, and the one that is loaded.
    clips: Vec<playback::Clip>,
    playback: Option<playback::Playback>,
    speed: f32,
    recording_error: Option<String>,
    // Who writes the transcript at the moment, once the session has told.
    engine: Option<live::Engine>,
    models: models::Models,
    unavailable: bool,
    editor: Option<NoteEditor>,
    clock: Option<Instant>,
    pending: Option<LiveRow>,

    drag: Option<(Pos, Pos)>,
    row_heights: RowHeights,
    // Segments laid out in the latest frame. GPUI's test bounds outlive the frame.
    #[cfg(test)]
    rendered_rows: Vec<usize>,
    language: Entity<InputState>,
    key_path: PathBuf,
    settings: Option<settings::Settings>,
    follow: bool,
    filter: bool,
    scroll: ScrollHandle,
    // Sideways scrolling, for more columns than the window can hold.
    across: ScrollHandle,
    tx: mpsc::Sender<Event>,
    rx: mpsc::Receiver<Event>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    closing: closing::Closing,
    window: AnyWindowHandle,
    busy: bool,
    connecting: bool,
    reconnecting: bool,
    status: Status,
    save_error: bool,
    notice: Option<Notice>,
    // Whether a local key or GEMINI_API_KEY exists, refreshed after the settings change.
    key_ready: bool,
    // GEMINI_API_KEY is read once, as the session reads the variable set before launch.
    env_key: bool,
}
/// Comma-separated language codes. Empty means automatic detection.
fn languages(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

impl Desk {
    fn startup() -> Result<(Library, PathBuf), String> {
        let dirs = directories::ProjectDirs::from("app", "Cue", "CueNotes").ok_or(t!(
            "找不到應用程式資料夾",
            "Could not find the application folder"
        ))?;
        let key_path = dirs.config_local_dir().join("credentials/gemini.key");
        let mut args = std::env::args_os().skip(1);
        let external = if args.next().is_some_and(|arg| arg == "--open") {
            let path = PathBuf::from(args.next().ok_or(t!(
                "請提供 .cue.json 路徑",
                "Give the path of a .cue.json file"
            ))?)
            .canonicalize()
            .map_err(|e| tf!("找不到筆記 · {e}", "Note not found · {e}"))?;
            if !path.to_string_lossy().ends_with(".cue.json") {
                return Err(t!("請選擇 .cue.json 筆記", "Choose a .cue.json note").into());
            }
            Some(path)
        } else {
            None
        };
        let mut library = Library::open(dirs.data_local_dir().into(), external)?;
        speak(library.interface());
        // Not in Documents, which macOS guards with a question and may sync to iCloud.
        if let Some(user) = directories::UserDirs::new() {
            library.publish_to(user.home_dir().join("Cue"));
        }
        library.sweep_deleted();
        Ok((library, key_path))
    }

    /// Each launch starts in the library, so a new meeting is recorded into a
    /// note someone picked, not into whichever note happened to be open last.
    /// A note opened with --open, or one that failed to load, keeps its own page.
    fn launch(library: Library, key_path: PathBuf, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut desk = Self::open(library, key_path, w, cx);
        if desk.manager.is_none() && desk.library.current().is_some() {
            desk.show_manager(Page::Notes, w, cx);
        }
        desk
    }

    fn open(library: Library, key_path: PathBuf, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let (book, error) = match library.load() {
            Ok(book) => (book, None),
            Err(error) => (Book::default(), Some(error)),
        };
        let language = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(language_hint())
                .default_value(book.language.clone())
        });
        {
            let field = &language;
            cx.subscribe(field, |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let next = this.language.read(cx).value().to_string();
                    if this.book.language == next {
                        return;
                    }
                    this.book.language = next;
                    this.save();
                    cx.notify();
                }
            })
            .detach();
        }
        let (tx, rx) = mpsc::channel();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                if this.update(cx, |s: &mut Self, cx| s.poll(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // Quitting waits for queued autosaves. Closing the window does the
        // same when the Desk, and with it the writer thread, is dropped.
        cx.on_app_quit(|s: &mut Self, _| {
            s.flush_saves();
            s.library.forget_deleted();
            s.library.flush_folders();
            async {}
        })
        .detach();
        let canvas_focus = cx.focus_handle();
        w.focus(&canvas_focus);
        let mut desk = Self {
            book,
            library,
            autosave: library::Autosave::new(),
            manager: None,
            file_import: Default::default(),
            recording: None,
            clips: Vec::new(),
            playback: None,
            speed: 1.,
            recording_error: None,
            engine: None,
            models: Default::default(),
            unavailable: error.is_some(),
            editor: None,
            surfaces: Vec::new(),
            canvas: 0,
            tool: Tool::Text,
            source: Source::Mic,
            active: Source::Muted,
            control: None,
            revisions: [0; 2],
            warnings: [None, None],
            gap_warning: None,
            levels: [0.; 2],
            color: 0x233c38,
            stroke_width: 2.3,
            filled: false,
            canvas_focus,
            composers: Default::default(),
            assistant: composer::assistant(),
            selection: None,
            gesture: None,
            sizes_width: px(0.),
            clock: None,
            pending: None,

            drag: None,
            row_heights: RowHeights::default(),
            #[cfg(test)]
            rendered_rows: Vec::new(),
            key_path,
            language,
            tx,
            rx,
            busy: false,
            connecting: false,
            reconnecting: false,
            stop: None,
            closing: Default::default(),
            window: w.window_handle(),
            status: Status::Ready,
            settings: None,
            filter: false,
            follow: true,
            scroll: ScrollHandle::new(),
            across: ScrollHandle::new(),
            save_error: false,
            notice: None,
            key_ready: false,
            env_key: std::env::var_os("GEMINI_API_KEY").is_some_and(|v| !v.is_empty()),
        };
        Self::guard_close(w, cx);
        desk.reset_canvases();
        desk.find_clips();
        desk.refresh_key();
        desk.look_for_apple(cx);
        if let Some(error) = error {
            desk.show_manager(Page::Notes, w, cx);
            desk.manager.as_mut().unwrap().error = Some(tf!(
                "無法開啟這份筆記，原檔已保留。{error}",
                "Could not open this note. The file was left as it is. {error}"
            ));
        }
        desk
    }
    fn key_available(&self) -> bool {
        match credentials::load(&self.key_path) {
            // An unreadable key is reported by toggle, with the reason.
            Ok(Some(_)) | Err(_) => true,
            Ok(None) => self.env_key,
        }
    }
    fn refresh_key(&mut self) {
        self.key_ready = self.can_transcribe();
    }
    /// The live button. Without any key, starting leads to the key field first.
    fn press_live(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.busy && !self.can_transcribe() && !self.library.save_recording() {
            self.open_settings(w, cx);
            if let Some(settings) = &mut self.settings {
                settings.require_key(w, cx);
            }
            return;
        }
        self.toggle(cx);
    }
    fn now(&self) -> u64 {
        self.book.elapsed + self.clock.map_or(0, |t| t.elapsed().as_secs())
    }
    fn status_text(&self) -> &'static str {
        if self.save_error {
            t!("本機儲存失敗", "Not saved")
        } else if self.reconnecting && self.stop.is_some() {
            t!("重新連線中", "Reconnecting")
        } else if self.connecting && self.stop.is_some() {
            t!("連線中", "Connecting")
        } else if self.clock.is_some() && self.source == Source::Muted {
            t!("已靜音", "Muted")
        } else if self.clock.is_some() && self.source != self.active {
            t!("切換中", "Switching")
        } else if self.clock.is_some() && self.engine == Some(live::Engine::Nothing) {
            if self.recording.is_some() {
                t!("僅錄音", "Recording only")
            } else {
                t!("暫時無法轉錄", "Not transcribing")
            }
        } else {
            self.status.text()
        }
    }
    fn finish(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.gesture.is_some() {
            self.drag_paper(
                local(self.surface().bounds.get(), event.position),
                event.modifiers.shift,
                cx,
            );
            self.finish_gesture(cx);
        }
        if let Some(pair) = self.drag.take()
            && pair.0 != pair.1
        {
            self.book.toggle_marks(pair, self.filter);
            self.save();
            cx.notify()
        }
    }
    fn checkpoint_clock(&mut self) {
        if let Some(start) = &mut self.clock {
            let seconds = start.elapsed().as_secs();
            self.book.elapsed += seconds;
            *start += Duration::from_secs(seconds);
        }
    }
    fn save(&mut self) {
        self.checkpoint_clock();
        if self.unavailable {
            self.save_error = true;
            return;
        }
        let (path, portable) = self.library.target();
        self.autosave.save(path, self.book.clone(), portable);
        self.library.publish(&self.book);
    }
    /// Block until every queued autosave is on disk. Returns false if the latest one failed.
    fn flush_saves(&mut self) -> bool {
        if let Some(ok) = self.autosave.flush() {
            self.save_error = !ok;
        }
        !self.save_error
    }
    fn poll(&mut self, cx: &mut Context<Self>) {
        if let Some(ok) = self.autosave.outcome()
            && self.save_error == ok
            && !self.unavailable
        {
            self.save_error = !ok;
            cx.notify();
        }
        self.poll_import(cx);
        self.poll_models(cx);
        self.poll_playback(cx);
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Event::Active(mode) => {
                    self.active = mode;
                }
                Event::DeviceError(id, version, msg) => {
                    if self.revisions[id] == version {
                        self.source = self.source.set(id, false);
                        self.warnings[id] = Some(msg);
                    }
                }
                Event::Levels(values) => self.levels = values,
                Event::Ready => {
                    self.gap_warning = None;
                    self.reconnecting = false;
                    self.levels = [0.; 2];
                    if self.stop.is_some() {
                        self.status = Status::Transcribing;
                        self.clock = Some(Instant::now());
                    }
                    self.pending = Some(LiveRow::new(self.book.elapsed));
                    if let Some(file) = self.recording.as_ref().and_then(|p| p.file_name()) {
                        self.book.recordings.push(cue_notes::recordings::Recording {
                            file: file.to_string_lossy().into_owned(),
                            at: self.book.elapsed,
                        });
                    }
                }
                Event::Connecting => self.connecting = true,
                Event::Using(engine) => {
                    self.connecting = false;
                    self.reconnecting = false;
                    self.engine = Some(engine);
                }
                Event::Refused(message) => {
                    self.connecting = false;
                    self.reconnecting = false;
                    self.notice = Some(Notice {
                        message,
                        settings: true,
                    });
                }
                Event::Reconnecting => self.reconnecting = true,
                Event::Reconnected => self.reconnecting = false,
                Event::Gap(msg) => self.gap_warning = Some(msg),
                Event::TurnStarted(offset) => {
                    if let Some(row) = &mut self.pending {
                        row.start_turn(offset);
                    }
                }
                Event::Preview(text) => {
                    if let Some(row) = &mut self.pending {
                        row.preview = text;
                    }
                }
                Event::Final(text) => {
                    if let Some(row) = &mut self.pending
                        && row.commit(&mut self.book, text)
                    {
                        self.save();
                    }
                }
                Event::RecordingSaved(path) => {
                    self.recording = None;
                    if let Some(view) = &mut self.manager {
                        view.recordings.insert(0, path);
                    }
                }
                Event::RecordingError(message) => {
                    self.recording = None;
                    self.recording_error = Some(message);
                }
                Event::RecordingDelayed(message) => self.recording_error = Some(message),
                Event::End(trouble) => {
                    self.recording = None;
                    self.engine = None;
                    self.connecting = false;
                    self.book.elapsed = self.now();
                    self.clock = None;
                    let unfinished = self
                        .pending
                        .take()
                        .is_some_and(|row| !row.preview.trim().is_empty());
                    self.control = None;
                    self.active = Source::Muted;
                    self.busy = false;
                    self.reconnecting = false;
                    self.stop = None;
                    if unfinished {
                        let tail = t!(
                            "最後一段還沒定稿，沒有寫入筆記。",
                            "The last sentence was not final and is not in the note."
                        );
                        self.gap_warning = Some(match self.gap_warning.take() {
                            Some(gap) => tf!("{gap}{tail}", "{gap} {tail}"),
                            None => tail.into(),
                        });
                    }
                    if let Some(message) = trouble {
                        self.status = Status::Interrupted;
                        self.notice = Some(Notice {
                            settings: status::points_to_settings(&message),
                            message,
                        });
                    } else {
                        self.status = Status::Stopped;
                    }
                    self.save();
                    self.find_clips();
                    if self.closing == closing::Closing::Waiting {
                        let desk = cx.weak_entity();
                        let window = self.window;
                        cx.defer(move |cx| {
                            let _ = window
                                .update(cx, |_, w, cx| desk.update(cx, |s, _| s.close_window(w)));
                        });
                    }
                }
            }
            cx.notify();
        }
    }
    /// An audio source as one toggle. The line under its icon is the live level.
    fn source_switch(&self, id: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.source.inputs().contains(&id);
        let (key, name, icon, color) = if id == 0 {
            ("mic", t!("麥克風", "Microphone"), "mic.svg", 0x137d65)
        } else {
            (
                "system",
                t!("這台電腦播放的聲音", "Sound from this computer"),
                "monitor-speaker.svg",
                0x3966be,
            )
        };
        let level = if on && self.active.inputs().contains(&id) {
            self.levels[id]
        } else {
            0.
        };
        ui::icon_button(
            key,
            icon,
            format!(
                "{name} · {}",
                if on {
                    t!("開", "On")
                } else {
                    t!("關", "Off")
                }
            ),
        )
        .debug_selector(|| key.into())
        .relative()
        .when(on, |d| {
            // The colour alone would not tell on from off.
            d.bg(rgb(ui::TINT)).child(
                div()
                    .absolute()
                    .bottom(px(2.))
                    .left(px(5.))
                    .w(px(18. * level))
                    .h(px(2.))
                    .rounded_full()
                    .bg(rgb(color)),
            )
        })
        .on_click(cx.listener(move |s, _, _, cx| {
            if s.busy && s.stop.is_none() {
                return;
            }
            s.warnings[id] = None;
            s.source = s.source.set(id, !on);
            s.levels[id] = 0.;
            s.revisions[id] += 1;
            if let Some(tx) = &s.control {
                let _ = tx.send((id, !on, s.revisions[id]));
            }
            cx.notify();
        }))
    }
    fn languages(&self) -> Vec<String> {
        languages(&self.book.language)
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if let Some(stop) = self.stop.take() {
            self.book.elapsed = self.now();
            self.clock = None;
            let _ = stop.send(());
            self.status = Status::Finishing;
        } else if !self.busy {
            let key = credentials::load(&self.key_path).map(Option::unwrap_or_default);
            let transcribers = self.transcribers(key.as_ref().ok().cloned());
            match key {
                Err(_) => {
                    self.notice = Some(Notice {
                        message: t!(
                            "無法讀取這台裝置上的金鑰。請到設定重新儲存。",
                            "Could not read the API key on this device. Save it again in Settings."
                        )
                        .into(),
                        settings: true,
                    });
                    // The recording and the other models do not need this key.
                    if !self.library.save_recording() && transcribers.is_empty() {
                        cx.notify();
                        return;
                    }
                }
                Ok(key) if !key.is_empty() => self.notice = None,
                Ok(_) => {}
            }
            self.busy = true;
            self.close_playback();
            self.status = Status::Connecting;
            let langs = self.languages();
            self.recording_error = None;
            let recording = match self.library.new_recording() {
                Ok(path) => path,
                Err(e) => {
                    self.recording_error = Some(tf!(
                        "無法建立錄音資料夾，本次僅轉錄 · {e}",
                        "Could not create the recording folder, so this session is only transcribed · {e}"
                    ));
                    None
                }
            };
            self.recording = recording.clone();
            self.revisions = [0; 2];
            self.warnings = [None, None];
            let setup = live::Setup {
                langs,
                source: self.source,
                recording,
                transcribers,
            };
            let (stop, control) = live::start(self.tx.clone(), setup);
            self.control = Some(control);
            self.stop = Some(stop);
        }
        cx.notify();
    }
    /// The note's name as people see it. A note opened with --open goes by its file name.
    fn note_title(&self) -> String {
        let name = self.library.name();
        match name.strip_suffix(".cue.json") {
            Some(stem) if self.library.current().is_none() && !stem.trim().is_empty() => {
                stem.into()
            }
            _ => name,
        }
    }

    /// Copy the path of a note's folder, to paste into a coding agent or a terminal.
    fn copy_folder(&mut self, id: uuid::Uuid, cx: &mut Context<Self>) -> Result<PathBuf, String> {
        if self.library.current() == Some(id) && !self.unavailable {
            self.save();
        }
        let folder = self.library.folder(id)?;
        cx.write_to_clipboard(ClipboardItem::new_string(folder.display().to_string()));
        Ok(folder)
    }

    fn copy_open_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use gpui_component::{WindowExt, button::Button, notification::Notification};
        let Some(id) = self.library.current() else {
            return;
        };
        let message = match self.copy_folder(id, cx) {
            Ok(folder) => Notification::success(t!(
                "已複製這份筆記的資料夾路徑，可以貼到 Claude Code 或 Codex。",
                "Copied the path of this note’s folder. Paste it into Claude Code or Codex."
            ))
            .action(move |_, _, _| {
                let folder = folder.clone();
                Button::new("reveal-folder")
                    .label(show_label())
                    .on_click(move |_, _, cx| cx.reveal_path(&folder))
            }),
            Err(error) => Notification::error(error),
        };
        w.push_notification(message, cx);
    }

    /// Export into a new folder named after the note, so the Markdown file and
    /// the drawings and images it links stay together.
    fn export(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let downloads = directories::UserDirs::new()
            .and_then(|d| d.download_dir().map(PathBuf::from))
            .filter(|p| p.is_dir());
        let base = downloads
            .clone()
            .unwrap_or_else(|| self.library.active_path().parent().unwrap().into());
        let name = export_name(&self.note_title());
        let stamp = chrono::Local::now().format("%Y-%m-%d %H%M%S");
        let folder = base.join(format!("{name} {stamp}"));
        let notification = match self.export_to(&folder) {
            Ok(markdown) => {
                let place = if downloads.is_some() {
                    t!("「下載」", "Downloads").to_owned()
                } else {
                    tf!("「{}」", "“{}”", base.display())
                };
                let message = if self.busy {
                    tf!(
                        "已匯出「{name}」到{place}。轉錄仍在進行，只包含已定稿的內容。",
                        "Exported “{name}” to {place}. Transcription is still running, so only final text is included."
                    )
                } else {
                    tf!(
                        "已匯出「{name}」到{place}。",
                        "Exported “{name}” to {place}."
                    )
                };
                let reveal = show_label();
                gpui_component::notification::Notification::success(message).action(
                    move |_, _, _| {
                        let markdown = markdown.clone();
                        gpui_component::button::Button::new("reveal-export")
                            .label(reveal)
                            .on_click(move |_, _, cx| cx.reveal_path(&markdown))
                    },
                )
            }
            Err(error) => gpui_component::notification::Notification::error(tf!(
                "匯出失敗：{error}",
                "Export failed: {error}"
            )),
        };
        gpui_component::WindowExt::push_notification(w, notification, cx);
    }

    /// Write the Markdown, editable JSON, drawing and images into `dir`. Never
    /// replaces an existing file, including the open note itself.
    fn export_to(&mut self, dir: &Path) -> std::io::Result<PathBuf> {
        self.checkpoint_clock();
        let title = self.note_title();
        let stem = export_name(&title);
        fs::create_dir_all(dir)?;
        let drawn: Vec<_> = (self.book.canvases().enumerate())
            .filter(|(_, paper)| !paper.ink.is_empty())
            .collect();
        let images = self.book.canvases().map(|p| p.images.len()).sum();
        let taken = |prefix: &str| {
            let mut files = vec![format!("{prefix}.md"), format!("{prefix}.cue.json")];
            files.extend(drawn.iter().map(|(i, _)| canvas_filename(prefix, *i)));
            files.extend((0..images).map(|i| cue_notes::image_note::filename(prefix, i)));
            files.iter().any(|f| dir.join(f).exists())
        };
        let prefix = (1..)
            .map(|n| {
                if n == 1 {
                    stem.clone()
                } else {
                    format!("{stem} {n}")
                }
            })
            .find(|prefix| !taken(prefix))
            .unwrap();
        let path = dir.join(format!("{prefix}.md"));
        // The recordings stay here, so an export does not mention them.
        let mut book = self.book.clone();
        book.recordings.clear();
        fs::write(path.with_extension("cue.json"), serde_json::to_vec(&book)?)?;
        for (i, paper) in &drawn {
            fs::write(dir.join(canvas_filename(&prefix, *i)), svg(&paper.ink))?;
        }
        self.book.export_images(dir, &prefix)?;
        fs::write(&path, self.book.markdown_titled(&title, &prefix))?;
        Ok(path)
    }
}

fn show_label() -> &'static str {
    if cfg!(target_os = "macos") {
        t!("在 Finder 中顯示", "Show in Finder")
    } else {
        t!("顯示位置", "Show file")
    }
}

/// A file name for exports: the title without characters that file systems reserve.
fn export_name(title: &str) -> String {
    let name: String = title
        .chars()
        .map(|c| {
            if c.is_control() || r#"/\:*?"<>|"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let name: String = name
        .trim()
        .trim_matches('.')
        .trim()
        .chars()
        .take(80)
        .collect();
    if name.trim().is_empty() {
        "Cue".into()
    } else {
        name.trim().into()
    }
}
impl Render for Desk {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(settings) = &self.settings {
            return settings.render(self, window, cx);
        }
        if let Some(view) = &self.manager {
            return view.render(self, window, cx);
        }
        self.prepare_composers(window, cx);
        let count: usize = self.book.segments.iter().map(|s| s.marks.len()).sum();
        let mut view = div()
            .id("timeline")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) && s.gesture.is_some() {
                    s.drag_paper(
                        local(s.surface().bounds.get(), e.position),
                        e.modifiers.shift,
                        cx,
                    );
                }
            }))
            .on_scroll_wheel(cx.listener(|s, e: &ScrollWheelEvent, _, cx| {
                let delta = e.delta.pixel_delta(px(20.));
                if (s.follow || s.playback.is_some())
                    && !delta.y.is_zero()
                    && delta.y.abs() >= delta.x.abs()
                {
                    s.follow = false;
                    s.leave_playback();
                    cx.notify()
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish));
        view.style().restrict_scroll_to_axis = Some(true);
        let weak = cx.weak_entity();
        let viewport = self.scroll.bounds().size.height;
        let has_transcript = !self.book.segments.is_empty() || self.pending.is_some();
        // Row heights depend only on the text and the column width.
        let widths = self.widths(window);
        let width = widths.open;
        if self.sizes_width != width {
            for surface in &mut self.surfaces {
                surface.sizes.clear();
            }
            self.sizes_width = width;
        }
        if self.row_heights.width != width {
            self.row_heights = RowHeights {
                width,
                rows: Vec::new(),
            };
        }
        // Keep a viewport of rows above and below, so wheel scrolling and the
        // follow adjustment never reveal a spacer before the next frame.
        let top = -self.scroll.offset().y;
        let margin = viewport.max(px(400.));
        let (near_top, near_bottom) = (top - margin, top + viewport + margin);
        // What each child of the column is: Some((segment, text length)) for a
        // rendered row, None for hints, spacers and the live row.
        let mut children: Vec<Option<(usize, usize)>> = Vec::new();
        let mut transcript = div()
            .w(width)
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .flex_col()
            // Keep the space when following pauses, or GPUI will clamp the scroll
            // offset and move the canvas under the note being edited.
            .pt(TOP_SPACE)
            .when(has_transcript && !self.filter, |column| {
                column.pb(viewport * (1.0 - FOLLOW_POSITION))
            });
        let follow = move |rows: Vec<Bounds<Pixels>>,
                           children: &[Option<(usize, usize)>],
                           w: &mut Window,
                           cx: &mut App| {
            let measured: Vec<_> = children
                .iter()
                .zip(&rows)
                .filter_map(|(child, bounds)| child.map(|(i, len)| (i, len, bounds.size.height)))
                .collect();
            if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
                let end = TOP_SPACE + last.bottom() - first.top();
                let weak = weak.clone();
                w.defer(cx, move |_, cx| {
                    let _ = weak.update(cx, |s, cx| {
                        if s.row_heights.width == width {
                            for (i, len, height) in measured {
                                s.row_heights.set(i, len, height);
                            }
                        }
                        if !has_transcript {
                            return;
                        }
                        s.glide_to_spoken(cx);
                        if s.filter {
                            return;
                        }
                        let height = s.scroll.bounds().size.height;
                        // First layout, resizes and toolbar changes can all alter the viewport.
                        if height != viewport {
                            cx.notify();
                        }
                        if !s.follow {
                            return;
                        }
                        let y = (height * FOLLOW_POSITION - end)
                            .clamp(-s.scroll.max_offset().height, px(0.));
                        let gap = y - s.scroll.offset().y;
                        if gap.abs() > px(0.5) {
                            // Each notify draws the next frame.
                            let at = s.scroll.offset().y + glide(gap, height);
                            s.scroll.set_offset(point(px(0.), at));
                            cx.notify()
                        }
                    });
                });
            }
        };
        if !has_transcript && !self.filter {
            transcript = transcript.child(self.first_steps(cx));
            children.push(None);
        }
        if self.filter && count == 0 {
            transcript = transcript.child(
                manager::muted(t!(
                    "還沒有劃記。在逐字稿上拖曳選取文字，就能標出重點。",
                    "No highlights yet. Drag across the transcript to highlight it."
                ))
                .p_5(),
            );
            children.push(None);
        }
        let text_cell = || {
            div()
                .flex_1()
                .min_w_0()
                .px_4()
                .py(px(6.))
                .line_height(px(25.))
        };
        let transcript_row = |time: AnyElement, spoken: bool, left: Div| {
            div().flex().flex_shrink_0().justify_center().child(
                // Long lines are hard to read when the transcript is alone.
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(760.))
                    .flex()
                    .group("sentence")
                    .rounded_lg()
                    .when(spoken, |d| d.bg(rgb(playback::SPOKEN)))
                    .child(time)
                    .child(left),
            )
        };
        // A row's position is exact only while every row above it has been measured.
        let (mut y, mut exact, mut spacer) = (px(0.), true, px(0.));
        for (i, seg) in self.book.segments.iter().enumerate() {
            if self.filter && seg.marks.is_empty() {
                continue;
            }
            let known = self.row_heights.get(i, seg.text.len());
            if exact
                && let Some(height) = known
                && (y + height < near_top || y > near_bottom)
            {
                spacer += height;
                y += height;
                continue;
            }
            if spacer > px(0.) {
                transcript = transcript.child(div().flex_shrink_0().h(spacer));
                children.push(None);
                spacer = px(0.);
            }
            match known {
                Some(height) => y += height,
                None => exact = false,
            }
            children.push(Some((i, seg.text.len())));

            let ranges = if let Some(pair) = self.drag {
                seg.toggled(seg.selection(i, pair))
            } else {
                seg.marks.clone()
            };
            let styled =
                StyledText::new(seg.text.clone()).with_highlights(ranges.into_iter().map(|r| {
                    (
                        r,
                        HighlightStyle {
                            background_color: Some(rgb(0xffe799).into()),
                            ..Default::default()
                        },
                    )
                }));
            let layout = styled.layout().clone();
            let hit = move |p: Point<Pixels>, text: &str| {
                let raw = layout.index_for_position(p).unwrap_or_else(|idx| idx);
                let start = snap(text, raw);
                if start == text.len() {
                    return start;
                }
                use unicode_segmentation::UnicodeSegmentation;
                let end = start + text[start..].graphemes(true).next().unwrap().len();
                if let (Some(a), Some(b)) = (
                    layout.position_for_index(start),
                    layout.position_for_index(end),
                ) && a.y == b.y
                    && p.x > a.x + (b.x - a.x) * 0.5
                {
                    return end;
                }
                start
            };
            let down = hit.clone();
            let left = text_cell()
                .debug_selector(|| format!("segment-{i}"))
                .cursor_text()
                .child(styled)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                        let pos = (i, down(e.position, &s.book.segments[i].text));
                        s.drag = Some((pos, pos));
                        s.follow = false;
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                    if e.pressed_button == Some(MouseButton::Left)
                        && let Some((_, to)) = &mut s.drag
                    {
                        let pos = (i, hit(e.position, &s.book.segments[i].text));
                        if pos != *to {
                            *to = pos;
                            cx.notify()
                        }
                    }
                }));
            let spoken = self.playback.as_ref().is_some_and(|p| p.segment == Some(i));
            transcript =
                transcript.child(transcript_row(self.time_cell(i, seg.at, cx), spoken, left));
        }
        if spacer > px(0.) {
            transcript = transcript.child(div().flex_shrink_0().h(spacer));
            children.push(None);
        }
        if !self.filter
            && let Some(row) = &self.pending
        {
            let (at, text) = if row.preview.is_empty() {
                (self.now(), t!("聆聽中…", "Listening…").to_owned())
            } else {
                (row.at, row.preview.clone())
            };
            let left = text_cell()
                .debug_selector(|| "live-row".into())
                .text_color(rgb(0x6b7c77))
                .child(text);
            transcript = transcript.child(transcript_row(
                time_label(Some(at)).into_any_element(),
                false,
                left,
            ));
            children.push(None);
        }
        #[cfg(test)]
        {
            self.rendered_rows = children.iter().flatten().map(|(i, _)| *i).collect();
        }
        let transcript =
            transcript.on_children_prepainted(move |rows, w, cx| follow(rows, &children, w, cx));
        let folded = self.book.layout.transcript_folded;
        let mut page = div()
            .relative()
            .flex()
            .w_full()
            .min_h(relative(1.))
            .flex_shrink_0()
            .child(if folded {
                self.folded_space().into_any_element()
            } else {
                transcript.into_any_element()
            });
        for pane in &self.book.layout.panes {
            page = if pane.folded {
                page.child(self.folded_space())
            } else {
                match pane.view {
                    View::Canvas(i) => page.child(self.sheet(i, width, cx)),
                }
            };
        }
        let transcript = view.child(page);
        // Catching up belongs to the transcript, so the control floats at its foot.
        let player = (!folded).then(|| self.player(width, cx)).flatten();
        let behind = !folded
            && player.is_none()
            && (has_transcript || self.filter)
            && (!self.follow || self.filter);
        let timeline = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(transcript)
            .children(self.folded_strips(width, cx))
            .children(self.composers(width, cx))
            .children(player)
            .when(behind, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(18.))
                        .left_0()
                        .w(width)
                        .flex()
                        .justify_center()
                        .child(
                            button("resume", t!("回到最新", "Back to latest"), false)
                                .rounded_full()
                                .shadow_md()
                                .child(ui::glyph("arrow-down.svg", ui::TEXT))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    w.focus(&s.canvas_focus);
                                    s.filter = false;
                                    s.follow = true;
                                    cx.notify()
                                })),
                        ),
                )
            });

        let mut columns = div()
            .id("columns")
            .flex()
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .track_scroll(&self.across)
            .child(
                div()
                    .w(widths.total)
                    .flex_none()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.column_headers(width, count, cx))
                    .child(timeline),
            );
        columns.style().restrict_scroll_to_axis = Some(true);

        div()
            .track_focus(&self.canvas_focus)
            .capture_key_down(cx.listener(Self::canvas_key))
            .on_key_down(cx.listener(Self::shortcut))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xffffff))
            .text_color(rgb(0x233c38))
            .child(self.workspace_header(window, cx))
            .children(self.banners(cx))
            .when(self.canvas_open(), |d| {
                d.child(self.canvas_toolbar(window, cx))
            })
            .child(columns)
            // Toasts appear below the header, so they never cover the live controls.
            .children(Root::render_notification_layer(window, cx).map(|layer| {
                div()
                    .absolute()
                    .top(manager::header_height(window))
                    .right_0()
                    .child(layer)
            }))
    }
}
/// Show the interface in the chosen language, or in that of the system.
fn speak(choice: Option<Language>) {
    let language = choice.unwrap_or_else(Language::of_system);
    language.apply();
    // The menus of text fields.
    gpui_component::set_locale(match language {
        Language::Chinese => "zh-HK",
        Language::English => "en",
    });
}

fn language_hint() -> &'static str {
    t!(
        "自動偵測，或輸入語言代碼",
        "Detect, or enter language codes"
    )
}

fn init(cx: &mut App) {
    gpui_component::init(cx);
    // Keep input text legible on Cue's fixed light paper in system dark mode.
    Theme::change(ThemeMode::Light, None, cx);
}

struct StartupError(String);
impl Render for StartupError {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0xffffff))
            .text_color(rgb(0x233c38))
            .p_8()
            .child(tf!("無法開啟 Cue · {}", "Could not open Cue · {}", self.0))
    }
}

fn open_window(cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1080.), px(720.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        ..Default::default()
    };
    cx.open_window(options, |w, cx| {
        let view: AnyView = match Desk::startup() {
            Ok((library, key_path)) => cx.new(|cx| Desk::launch(library, key_path, w, cx)).into(),
            Err(message) => cx.new(|_| StartupError(message)).into(),
        };
        cx.new(|cx| Root::new(view, w, cx))
    })
    .unwrap();
    cx.activate(true);
}

fn main() {
    speak(None);
    let app = Application::new().with_assets(assets::Assets);
    // On macOS the app outlives its window. Clicking the Dock icon brings back
    // a hidden or minimized window, or opens a new one after it was closed.
    app.on_reopen(|cx| match cx.windows().first() {
        Some(window) => {
            let _ = window.update(cx, |_, w, _| w.activate_window());
        }
        None => open_window(cx),
    });
    app.run(|cx| {
        init(cx);
        // Other systems have no Dock icon to return through.
        if !cfg!(target_os = "macos") {
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        }
        open_window(cx);
    });
}
