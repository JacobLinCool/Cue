use super::{
    Desk, button,
    deleted::{Deleted, What},
    library::Note,
    playback::sound,
    settings::nav,
    ui,
};
use chrono::{DateTime, Local, NaiveDateTime};
use cue_notes::{Book, paper::Tool, recordings::seconds, stamp};
use gpui::{prelude::*, *};
use gpui_component::{
    WindowExt,
    input::{Input, InputEvent, InputState},
    kbd::Kbd,
    tooltip::Tooltip,
};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Page {
    Notes,
    Archive,
    Import,
    Recordings,
}

struct NameEdit {
    field: Entity<InputState>,
    target: Option<Uuid>,
    /// The name a new note gets when the field is left empty, shown as its placeholder.
    fallback: String,
}

/// New notes without a name are named by when they were made.
fn dated_name() -> String {
    Local::now()
        .format(t!("%-m/%-d %H:%M 筆記", "Note %b %-d %H:%M"))
        .to_string()
}

pub(super) struct Manager {
    focus: FocusHandle,
    page: Page,
    search: Entity<InputState>,
    edit: Option<NameEdit>,
    pub error: Option<String>,
    pub recordings: Vec<PathBuf>,
    /// How much room the recordings of each note take, in bytes.
    sizes: HashMap<Uuid, u64>,
    /// The note whose folder path was just copied.
    copied: Option<Uuid>,
}

pub(super) fn recordings(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    if !dir.try_exists()? {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        if item.file_type()?.is_file() && item.path().extension().is_some_and(|s| s == "wav") {
            files.push(item.path());
        }
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    Ok(files)
}

/// When a recording was made, which is what its file is named after.
fn recording_name(path: &Path) -> String {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    file.strip_prefix("Cue-")
        .and_then(|name| name.get(..15))
        .and_then(|time| NaiveDateTime::parse_from_str(time, "%Y%m%d-%H%M%S").ok())
        .map_or_else(
            || file.to_string(),
            |time| time.format("%Y/%m/%d  %H:%M").to_string(),
        )
}

fn file_size(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |m| m.len())
}

/// A size as Finder shows it.
fn megabytes(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        mb if mb >= 1000. => format!("{:.1} GB", mb / 1000.),
        mb if mb >= 10. => format!("{mb:.0} MB"),
        mb => format!("{mb:.1} MB"),
    }
}

pub(super) fn muted(text: impl Into<SharedString>) -> Div {
    div()
        .text_sm()
        .text_color(rgb(ui::MUTED))
        .child(text.into())
}

fn rule() -> Div {
    div().border_b_1().border_color(rgb(ui::LINE))
}

/// Below this width the header takes two rows.
const SMALL: Pixels = px(720.);

/// Where messages may appear without covering the live controls.
pub(super) fn header_height(w: &Window) -> Pixels {
    px(if w.viewport_size().width < SMALL {
        88.
    } else {
        52.
    })
}

pub(super) fn action(id: &'static str, index: usize, label: &'static str) -> Stateful<Div> {
    div()
        .id((id, index))
        .debug_selector(move || format!("{id}-{index}"))
        .px_2()
        .py_1()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .text_color(rgb(0x35665c))
        .hover(|d| d.bg(rgb(ui::TINT)))
        .child(label)
}

/// Deleting looks like the other actions until the pointer is on it.
fn delete_action(index: usize) -> Stateful<Div> {
    div()
        .id(("delete", index))
        .debug_selector(move || format!("delete-{index}"))
        .px_2()
        .py_1()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .text_color(rgb(0x35665c))
        .hover(|d| d.bg(rgb(0xfbeeea)).text_color(rgb(0xa43b28)))
        .child(t!("刪除", "Delete"))
}

impl Desk {
    pub(super) fn workspace_header(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let small = w.viewport_size().width < SMALL;
        let library = div()
            .flex()
            .min_w_0()
            .flex_1()
            .items_center()
            .gap_1()
            .child(
                div()
                    .id("library")
                    .debug_selector(|| "library".into())
                    .min_w_0()
                    .h(ui::CONTROL)
                    .flex_shrink()
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .px_2()
                    .rounded_md()
                    .hover(|d| d.bg(rgb(ui::HOVER)))
                    .tooltip(|w, cx| {
                        Tooltip::new(t!("筆記庫", "Library"))
                            .key_binding(Keystroke::parse("secondary-k").ok().map(Kbd::new))
                            .build(w, cx)
                    })
                    .child(ui::glyph("library.svg", ui::ACCENT))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.note_title()),
                    )
                    .on_click(cx.listener(|s, _, w, cx| s.show_manager(Page::Notes, w, cx))),
            )
            .child({
                let idle = !self.busy && !self.unavailable;
                ui::icon_button(
                    "new-note",
                    "plus.svg",
                    if idle {
                        t!("新筆記", "New note")
                    } else {
                        t!(
                            "即時轉錄結束後即可新建筆記",
                            "You can create a note once transcription has stopped"
                        )
                    },
                )
                .debug_selector(|| "new-note".into())
                .when(!idle, |d| d.opacity(0.45).cursor_default())
                .when(idle, |d| {
                    d.on_click(cx.listener(|s, _, w, cx| s.quick_note(w, cx)))
                })
            });
        // An import in progress is worth a word. Otherwise the icon is enough.
        let importing = self.file_import.progress();
        let tools = div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .child(
                ui::icon_button("import", "import.svg", t!("匯入音檔", "Import audio"))
                    .debug_selector(|| "import".into())
                    .when_some(importing, |d, text| {
                        d.w_auto().px_2().gap_1().text_xs().child(text)
                    })
                    .on_click(cx.listener(|s, _, w, cx| s.show_manager(Page::Import, w, cx))),
            )
            .when(self.library.current().is_some() && !self.unavailable, |d| {
                d.child(
                    ui::icon_button(
                        "copy-folder",
                        "folder.svg",
                        t!("複製筆記資料夾的路徑", "Copy the path of the note’s folder"),
                    )
                    .debug_selector(|| "copy-folder".into())
                    .on_click(cx.listener(|s, _, w, cx| s.copy_open_folder(w, cx))),
                )
            })
            .child(
                ui::icon_button(
                    "export",
                    "upload.svg",
                    t!(
                        "匯出 Markdown、圖片與可編輯檔",
                        "Export Markdown, images and an editable file"
                    ),
                )
                .debug_selector(|| "export".into())
                .on_click(cx.listener(|s, _, w, cx| s.export(w, cx))),
            )
            .child(
                ui::icon_button("settings", "settings-2.svg", t!("設定", "Settings"))
                    .debug_selector(|| "settings".into())
                    .on_click(cx.listener(|s, _, w, cx| s.open_settings(w, cx))),
            );
        let sources = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .flex_shrink_0()
            .child(self.source_switch(0, cx))
            .child(self.source_switch(1, cx))
            .child(self.record_switch(cx));
        let live = self.live_controls(cx);
        let row = || {
            div()
                .flex()
                .items_center()
                .gap_2()
                .w_full()
                .px(px(if small { 8. } else { 12. }))
        };
        let header = rule().flex_shrink_0();
        if small {
            header
                .child(row().h(px(44.)).child(library).child(tools))
                .child(
                    row()
                        .h(px(40.))
                        .pb_1()
                        .justify_between()
                        .child(sources)
                        .child(live),
                )
        } else {
            header.child(
                row()
                    .h(px(48.))
                    .child(library)
                    .child(sources)
                    .child(live.flex_shrink_0())
                    .child(ui::divider())
                    .child(tools),
            )
        }
    }

    /// Whether the next session is also saved as an audio file.
    fn record_switch(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = if self.busy {
            self.recording.is_some()
        } else {
            self.library.save_recording()
        };
        let tip = match (self.busy, on) {
            (true, true) => t!("這次會保存錄音", "This session is being recorded"),
            (true, false) => t!(
                "這次不會保存錄音，停止後才能變更",
                "This session is not recorded. Stop first to change that"
            ),
            (false, true) => t!("保存錄音 · 開", "Save recording · On"),
            (false, false) => t!("保存錄音 · 關", "Save recording · Off"),
        };
        ui::icon_button("record", "record.svg", tip)
            .debug_selector(|| "record".into())
            .when(on, |d| d.bg(rgb(ui::TINT)))
            .when(self.busy, |d| d.cursor_default())
            .when(!self.busy, |d| {
                d.on_click(cx.listener(move |s, _, _, cx| {
                    s.recording_error = s.library.set_save_recording(!on).err();
                    cx.notify();
                }))
            })
    }

    /// Shortcuts that work anywhere in the workspace.
    pub(super) fn shortcut(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if e.keystroke.modifiers.secondary() && e.keystroke.key == "k" {
            cx.stop_propagation();
            self.show_manager(Page::Notes, w, cx);
            if let Some(view) = &self.manager {
                view.search.update(cx, |field, cx| field.focus(w, cx));
            }
        } else if e.keystroke.key == "space"
            && !e.keystroke.modifiers.modified()
            && self.playback.is_some()
            && !self.book.layout.transcript_folded
            && self.canvas_focus.is_focused(w)
        {
            cx.stop_propagation();
            self.toggle_playback(cx);
        }
    }

    /// One click to a fresh note for the next meeting. It is named by date and
    /// time, and can be renamed in the library.
    pub(super) fn quick_note(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let name = dated_name();
        let book = Book {
            language: self.book.language.clone(),
            ..Default::default()
        };
        match self
            .can_leave()
            .and_then(|_| self.library.create(&name, &book, true))
        {
            Ok(_) => {
                self.display_book(book, w, cx);
                w.push_notification(
                    tf!(
                        "已建立「{name}」。可在筆記庫重新命名。",
                        "Created “{name}”. You can rename it in the library."
                    ),
                    cx,
                );
            }
            Err(error) => w.push_notification(error, cx),
        }
    }

    pub(super) fn show_manager(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        w.focus(&focus);
        self.drag = None;
        self.gesture = None;
        let search = cx
            .new(|cx| InputState::new(w, cx).placeholder(t!("搜尋筆記名稱", "Search note names")));
        cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        // Elsewhere there would be no way to stop the sound.
        if page != Page::Recordings {
            self.pause_playback();
        }
        if page == Page::Import {
            self.prepare_import(w, cx);
        }
        self.manager = Some(Manager {
            focus,
            page,
            search,
            edit: None,
            error: None,
            recordings: Vec::new(),
            sizes: HashMap::new(),
            copied: None,
        });
        self.list_recordings();
        cx.notify();
    }

    /// Look up which recordings there are, for the page that is open.
    fn list_recordings(&mut self) {
        let files = recordings(&self.library.recordings()).map(|mut files| {
            files.retain(|p| self.recording.as_ref() != Some(p));
            files
        });
        let size = |note: &Note| {
            let dir = self.library.path(note.id).with_extension("recordings");
            let files = recordings(&dir).unwrap_or_default();
            (note.id, files.iter().map(|f| file_size(f)).sum())
        };
        let sizes = self.library.notes().iter().map(size).collect();
        if let Some(view) = &mut self.manager {
            view.sizes = sizes;
            match files {
                Ok(files) => view.recordings = files,
                Err(e) => {
                    view.recordings.clear();
                    view.error = Some(tf!(
                        "無法讀取錄音資料夾 · {e}",
                        "Could not read the recording folder · {e}"
                    ));
                }
            }
        }
    }

    /// Show what came of a change in the library.
    fn changed(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.list_recordings();
        if let Some(view) = &mut self.manager {
            view.copied = None;
            // An error of the list itself is worth keeping.
            view.error = result.err().or(view.error.take());
        }
        cx.notify();
    }

    fn delete_note(&mut self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        let result = self.try_delete_note(id, w, cx);
        self.changed(result, cx);
    }

    fn try_delete_note(
        &mut self,
        id: Uuid,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.clear_error();
        let path = self.library.path(id);
        if self.file_import.uses(&path.with_extension("recordings")) {
            return Err(being_imported());
        }
        let open = self.library.current() == Some(id);
        if open {
            self.can_leave()?;
        }
        let blank = Book {
            language: self.book.language.clone(),
            ..Default::default()
        };
        let mut next = None;
        let mut stand_in = None;
        let neighbors = self.library.neighbors(id);
        if open {
            // The note that takes its place. A damaged one is passed over.
            next = neighbors.iter().find_map(|&n| self.library.switch(n).ok());
        }
        if neighbors.is_empty() || (open && next.is_none()) {
            stand_in = Some(self.library.create(&dated_name(), &blank, open)?);
            next = open.then_some(blank);
        }
        if let Some(book) = next {
            self.show_book(book, w, cx);
        }
        self.library.delete(id, open, stand_in)?;
        self.file_import.opened(id);
        self.file_import.forget(&path.with_extension("recordings"));
        Ok(())
    }

    fn delete_recording(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.clear_error();
        let result = if self.file_import.uses(path) {
            Err(being_imported())
        } else {
            if self.playback.as_ref().is_some_and(|p| p.path == path) {
                self.close_playback();
            }
            // The places of the others may have been worked out from this one.
            if !self.unavailable {
                self.save();
            }
            let title = tf!("{} 的錄音", "Recording of {}", recording_name(path));
            self.library.delete_recording(path, title)
        };
        if result.is_ok() {
            self.file_import.forget(path);
        }
        self.find_clips();
        self.changed(result, cx);
    }

    /// Bring back what was deleted last.
    fn undelete(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.clear_error();
        let result = self.library.undelete().and_then(|what| {
            if let Some(What::Note {
                note,
                open,
                stand_in,
                ..
            }) = what
            {
                if open && !self.busy {
                    self.can_leave()?;
                    let book = self.library.switch(note.id)?;
                    self.show_book(book, w, cx);
                }
                if let Some(id) = stand_in {
                    self.library.drop_empty(id);
                }
            }
            Ok(())
        });
        self.find_clips();
        self.changed(result, cx);
    }

    fn clear_error(&mut self) {
        if let Some(view) = &mut self.manager {
            view.error = None;
        }
    }

    fn close_manager(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.unavailable {
            return;
        }
        self.manager = None;
        self.library.forget_deleted();
        w.focus(&self.canvas_focus);
        cx.notify();
    }

    fn manage_error(&mut self, error: String, cx: &mut Context<Self>) {
        if let Some(view) = &mut self.manager {
            view.error = Some(error);
        }
        cx.notify();
    }

    pub(super) fn can_leave(&mut self) -> Result<(), String> {
        if self.busy {
            return Err(t!(
                "請等即時轉錄停止並完成定稿後再切換。",
                "Wait until transcription has stopped and the last sentence is final."
            )
            .into());
        }
        // A note must be fully on disk before another one is read or created.
        if !self.unavailable && !self.flush_saves() {
            self.save();
            if !self.flush_saves() {
                return Err(t!(
                    "目前筆記尚未儲存，請檢查磁碟空間和檔案權限。",
                    "The current note is not saved. Check the disk space and file permissions."
                )
                .into());
            }
        }
        Ok(())
    }

    fn display_book(&mut self, book: Book, w: &mut Window, cx: &mut Context<Self>) {
        self.show_book(book, w, cx);
        self.close_manager(w, cx);
    }

    /// Open a note behind the library.
    fn show_book(&mut self, book: Book, w: &mut Window, cx: &mut Context<Self>) {
        self.close_playback();
        self.book = book;
        self.unavailable = false;
        self.save_error = false;
        self.reset_canvases();
        self.across = ScrollHandle::new();
        self.row_heights = Default::default();
        self.scroll = ScrollHandle::new();
        self.tool = Tool::Text;
        self.filter = false;
        self.follow = self.book.segments.is_empty();
        self.drag = None;
        self.warnings = [None, None];
        self.gap_warning = None;
        self.recording_error = None;
        self.status = super::status::Status::Ready;
        self.language.update(cx, |field, cx| {
            field.set_value(self.book.language.clone(), w, cx)
        });
        self.find_clips();
    }

    pub(super) fn open_note(&mut self, id: Uuid, w: &mut Window, cx: &mut Context<Self>) {
        if self.library.current() == Some(id) && !self.unavailable {
            self.close_manager(w, cx);
            return;
        }
        match self.can_leave().and_then(|_| self.library.switch(id)) {
            Ok(book) => {
                self.file_import.opened(id);
                self.display_book(book, w, cx)
            }
            Err(e) => self.manage_error(e, cx),
        }
    }

    /// Enter in the search field opens the note at the top of the list.
    fn open_first(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &self.manager else { return };
        let search = view.search.read(cx).value().trim().to_lowercase();
        let first = (self.library.notes().iter())
            .find(|n| !n.archived && n.title.to_lowercase().contains(&search))
            .map(|n| n.id);
        if view.page == Page::Notes
            && let Some(id) = first
        {
            self.open_note(id, w, cx);
        }
    }

    fn begin_name(&mut self, target: Option<Uuid>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &mut self.manager else {
            return;
        };
        let old = self
            .library
            .notes()
            .iter()
            .find(|n| Some(n.id) == target)
            .map(|n| n.title.clone())
            .unwrap_or_default();
        let fallback = dated_name();
        let placeholder = if target.is_some() {
            t!("筆記名稱", "Note name").to_owned()
        } else {
            fallback.clone()
        };
        let field = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(placeholder)
                .default_value(old)
        });
        field.update(cx, |f, cx| f.focus(w, cx));
        view.edit = Some(NameEdit {
            field,
            target,
            fallback,
        });
        view.error = None;
        cx.notify();
    }

    fn cancel_name(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &mut self.manager {
            view.edit = None;
            view.error = None;
            w.focus(&view.focus);
            cx.notify();
        }
    }

    fn commit_name(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.manager.as_ref().and_then(|view| view.edit.as_ref()) else {
            return;
        };
        let mut name = edit.field.read(cx).value().to_string();
        if edit.target.is_none() && name.trim().is_empty() {
            name = edit.fallback.clone();
        }
        if let Some(id) = edit.target {
            match self.library.rename(id, &name) {
                Ok(()) => self.cancel_name(w, cx),
                Err(e) => self.manage_error(e, cx),
            }
        } else {
            let book = Book {
                language: self.book.language.clone(),
                ..Default::default()
            };
            match self
                .can_leave()
                .and_then(|_| self.library.create(&name, &book, true))
            {
                Ok(_) => self.display_book(book, w, cx),
                Err(e) => self.manage_error(e, cx),
            }
        }
    }
}

impl Manager {
    pub(super) fn render(&self, desk: &Desk, w: &Window, cx: &mut Context<Desk>) -> Div {
        let compact = w.viewport_size().width < px(760.);
        let mut menu = div()
            .flex()
            .gap_1()
            .flex_shrink_0()
            .when(!compact, |d| d.flex_col().w(px(200.)).px_2().py_4())
            .when(compact, |d| d.p_2().flex_wrap().items_center())
            .when(!desk.unavailable, |d| {
                d.child(
                    nav(
                        "manager-back",
                        t!("返回筆記", "Back to note"),
                        "back.svg",
                        false,
                    )
                    .on_click(cx.listener(|s, _, w, cx| s.close_manager(w, cx))),
                )
            })
            .when(!compact, |d| {
                d.child(
                    muted(t!("筆記庫", "Library"))
                        .text_xs()
                        .mt_6()
                        .px_2()
                        .mb_1(),
                )
            });
        for (page, id, title, icon) in [
            (
                Page::Notes,
                "manager-notes",
                t!("所有筆記", "All notes"),
                "library.svg",
            ),
            (
                Page::Archive,
                "manager-archive",
                t!("已封存", "Archived"),
                "archive.svg",
            ),
            (
                Page::Import,
                "manager-import",
                t!("匯入音檔", "Import audio"),
                "import.svg",
            ),
            (
                Page::Recordings,
                "manager-recordings",
                t!("錄音檔", "Recordings"),
                "audio.svg",
            ),
        ] {
            menu = menu.child(
                nav(id, title, icon, self.page == page)
                    .on_click(cx.listener(move |s, _, w, cx| s.show_manager(page, w, cx))),
            );
        }
        let mut body = match self.page {
            Page::Notes | Page::Archive => self.list(desk, cx),
            Page::Import => desk.file_import.render(desk, cx),
            Page::Recordings => self.audio_files(desk, cx),
        };
        if let Some(error) = &self.error {
            body = body.child(muted(error.clone()).mt_3().text_color(rgb(0xa43b28)));
        }
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .bg(rgb(ui::SIDE))
            .text_color(rgb(ui::TEXT))
            .when(compact, |d| d.flex_col())
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                let key = e.keystroke.key.as_str();
                let plain = !e.keystroke.modifiers.modified();
                let Some(view) = &s.manager else { return };
                if view.focus.is_focused(w) {
                    if key == "z" && e.keystroke.modifiers.secondary() {
                        cx.stop_propagation();
                        s.undelete(w, cx);
                        return;
                    }
                    if key == "space" && plain && view.page == Page::Recordings {
                        cx.stop_propagation();
                        s.toggle_playback(cx);
                        return;
                    }
                }
                if key == "escape" {
                    cx.stop_propagation();
                    if s.manager.as_ref().is_some_and(|m| m.edit.is_some()) {
                        s.cancel_name(w, cx)
                    } else {
                        s.close_manager(w, cx)
                    }
                }
            }))
            .child(menu)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                div()
                    .id("library-content")
                    .overflow_y_scroll()
                    .flex_1()
                    .min_h_0()
                    .bg(rgb(0xffffff))
                    .when(!compact, |d| {
                        d.px_10().py_8().border_l_1().border_color(rgb(ui::LINE))
                    })
                    .when(compact, |d| d.p_4())
                    .child(
                        div()
                            .max_w(px(720.))
                            .mx_auto()
                            .when(desk.busy, |d| {
                                d.child(
                                    rule()
                                        .flex()
                                        .gap_3()
                                        .items_center()
                                        .pb_3()
                                        .mb_5()
                                        .child(muted(t!("即時轉錄結束後即可切換筆記。", "You can switch notes once transcription has stopped.")).flex_1())
                                        .when(desk.stop.is_some(), |d| {
                                            d.child(
                                                button("manager-stop", t!("停止", "Stop"), false).on_click(
                                                    cx.listener(|s, _, _, cx| s.toggle(cx)),
                                                ),
                                            )
                                        }),
                                )
                            })
                            // Room to scroll the last row above the way back.
                            .when(desk.library.last_deleted().is_some(), |d| d.pb(px(64.)))
                            .child(body),
                    ),
                    )
                    .children(desk.library.last_deleted().map(|gone| undo_bar(gone, cx))),
            )
    }

    fn list(&self, desk: &Desk, cx: &mut Context<Desk>) -> Div {
        let archived = self.page == Page::Archive;
        let mut body = div().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .mb_5()
                .child(
                    div().flex().flex_col().gap_1().min_w_0().child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if archived {
                                t!("已封存", "Archived")
                            } else {
                                t!("所有筆記", "All notes")
                            }),
                    ),
                )
                .when(!archived && !desk.busy && self.edit.is_none(), |d| {
                    d.child(
                        button("library-new", t!("新筆記", "New note"), true)
                            .on_click(cx.listener(|s, _, w, cx| s.begin_name(None, w, cx))),
                    )
                }),
        );
        if let Some(edit) = &self.edit {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .mb_4()
                    .child(
                        div()
                            .debug_selector(|| "note-name".into())
                            .flex_1()
                            .min_w_0()
                            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                                if e.keystroke.key == "enter" {
                                    cx.stop_propagation();
                                    s.commit_name(w, cx)
                                }
                            }))
                            .child(Input::new(&edit.field)),
                    )
                    .child(
                        button("name-cancel", t!("取消", "Cancel"), false)
                            .on_click(cx.listener(|s, _, w, cx| s.cancel_name(w, cx))),
                    )
                    .child(
                        button(
                            "name-save",
                            if edit.target.is_some() {
                                t!("儲存", "Save")
                            } else {
                                t!("建立", "Create")
                            },
                            true,
                        )
                        .on_click(cx.listener(|s, _, w, cx| s.commit_name(w, cx))),
                    ),
            );
        } else {
            body = body.child(
                div()
                    .debug_selector(|| "note-search".into())
                    .mb_3()
                    .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                        if e.keystroke.key == "enter" {
                            cx.stop_propagation();
                            s.open_first(w, cx);
                        }
                    }))
                    .child(Input::new(&self.search).prefix(ui::glyph("search.svg", ui::MUTED))),
            );
        }
        let search = self.search.read(cx).value().trim().to_lowercase();
        let mut count = 0;
        for (index, n) in desk.library.notes().iter().enumerate() {
            if n.archived != archived || !n.title.to_lowercase().contains(&search) {
                continue;
            }
            body = body.child(self.row(index, n, desk, cx));
            count += 1;
        }
        if count == 0 {
            body = body.child(
                muted(if search.is_empty() {
                    t!("沒有封存的筆記。", "No archived notes.")
                } else {
                    t!("找不到符合的筆記。", "No matching notes.")
                })
                .py_6(),
            );
        }
        body
    }

    fn row(&self, index: usize, n: &Note, desk: &Desk, cx: &mut Context<Desk>) -> Div {
        let id = n.id;
        let current = desk.library.current() == Some(id) && !desk.unavailable;
        let archived = n.archived;
        let modified = fs::metadata(desk.library.path(id))
            .and_then(|m| m.modified())
            .map(|time| {
                DateTime::<Local>::from(time)
                    .format("%Y/%m/%d  %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|_| t!("無法讀取檔案", "Could not read the file").into());
        let modified = match self.sizes.get(&id) {
            Some(&bytes) if bytes > 0 => {
                let size = megabytes(bytes);
                tf!(
                    "{modified} · 錄音 {size}",
                    "{modified} · {size} of recordings"
                )
            }
            _ => modified,
        };
        let mut title = div()
            .id(("note", index))
            .debug_selector(move || format!("note-{index}"))
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(2.))
            .py_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(n.title.clone()),
            )
            .child(
                muted(if current {
                    tf!("目前開啟 · {modified}", "Open now · {modified}")
                } else {
                    modified
                })
                .text_xs(),
            );
        if !archived && (!desk.busy || current) {
            title = title
                .cursor_pointer()
                .on_click(cx.listener(move |s, _, w, cx| s.open_note(id, w, cx)));
        }
        // The actions of a row appear with the pointer, so the names stand alone.
        let actions = |d: Div| {
            d.flex()
                .flex_shrink_0()
                .opacity(0.)
                .group_hover("note-row", |d| d.opacity(1.))
        };
        div()
            .group("note-row")
            .flex()
            .items_center()
            .gap_2()
            .mx(px(-12.))
            .px_3()
            .rounded_lg()
            .hover(|d| d.bg(rgb(ui::HOVER)))
            .child(title)
            .when(self.edit.is_none(), |d| {
                d.child(
                    actions(div())
                        .child(
                            action(
                                "copy-path",
                                index,
                                if self.copied == Some(id) {
                                    t!("已複製", "Copied")
                                } else {
                                    t!("複製路徑", "Copy path")
                                },
                            )
                            .on_click(cx.listener(
                                move |s, _, _, cx| {
                                    let result = s.copy_folder(id, cx);
                                    if let Some(view) = &mut s.manager {
                                        view.copied = result.is_ok().then_some(id);
                                        view.error = result.err();
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                        .child(action("rename", index, t!("重新命名", "Rename")).on_click(
                            cx.listener(move |s, _, w, cx| s.begin_name(Some(id), w, cx)),
                        ))
                        .when(!current, |d| {
                            d.child(
                                action(
                                    "archive",
                                    index,
                                    if archived {
                                        t!("還原", "Restore")
                                    } else {
                                        t!("封存", "Archive")
                                    },
                                )
                                .on_click(cx.listener(
                                    move |s, _, _, cx| {
                                        let result = s.library.archive(id, !archived);
                                        if let Some(view) = &mut s.manager {
                                            view.error = result.err();
                                        }
                                        cx.notify();
                                    },
                                )),
                            )
                        })
                        .when(!current || !desk.busy, |d| {
                            d.child(
                                delete_action(index).on_click(
                                    cx.listener(move |s, _, w, cx| s.delete_note(id, w, cx)),
                                ),
                            )
                        }),
                )
            })
    }

    fn audio_files(&self, desk: &Desk, cx: &mut Context<Desk>) -> Div {
        let mut body = div()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("錄音檔", "Recordings")),
            )
            .child(
                muted(tf!(
                    "{}  ·  每次即時轉錄會分開儲存。",
                    "{}  ·  Each session is saved separately.",
                    desk.library.name()
                ))
                .mt_2()
                .mb_5(),
            );
        if self.recordings.is_empty() {
            body = body.child(muted(
                t!("這份筆記還沒有錄音。在右上方打開「保存錄音」，下次開始時就會存成音檔。", "This note has no recordings. Turn on “Save recording” at the top right, and the next session will be kept as an audio file."),
            ));
        }
        for (i, path) in self.recordings.iter().enumerate() {
            body = body.child(self.recording_row(i, path, desk, cx));
        }
        body
    }

    fn recording_row(
        &self,
        i: usize,
        path: &Path,
        desk: &Desk,
        cx: &mut Context<Desk>,
    ) -> impl IntoElement {
        let (file, folder, source, gone) = (
            path.to_owned(),
            path.to_owned(),
            path.to_owned(),
            path.to_owned(),
        );
        let loaded = desk.playback.as_ref().filter(|p| p.path == path);
        let size = megabytes(file_size(path));
        let details = match seconds(path) {
            Some(length) => format!("{} · {size}", stamp(length as u64)),
            None => size,
        };
        let can_play = !desk.busy;
        div()
            .group("recording-row")
            .mx(px(-12.))
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .rounded_lg()
            .hover(|d| d.bg(rgb(ui::HOVER)))
            .child(
                desk.play_button(loaded.is_some_and(|p| p.playing))
                    .id(("play", i))
                    .debug_selector(move || format!("play-{i}"))
                    .rounded_full()
                    .bg(rgb(ui::TINT))
                    .when(!can_play, |d| d.opacity(0.45).cursor_default())
                    .when(can_play, |d| {
                        d.on_click(cx.listener(move |s, _, _, cx| {
                            if sound::AVAILABLE {
                                let result = s.play_file(&file, cx);
                                if let Some(view) = &mut s.manager {
                                    view.error = result.err();
                                }
                                cx.notify();
                            } else {
                                cx.open_with_system(&file);
                            }
                        }))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(recording_name(path)),
                    )
                    // The details give way to the position, so the rows below stay put.
                    .child(
                        div()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .map(|d| match loaded {
                                Some(p) => d.child(desk.transport(p, false, cx)),
                                None => d.child(muted(details).text_xs()),
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .opacity(0.)
                    .group_hover("recording-row", |d| d.opacity(1.))
                    .when(desk.file_import.can_pick(), |d| {
                        d.child(
                            action("transcribe", i, t!("重新轉錄", "Transcribe again")).on_click(
                                cx.listener(move |s, _, w, cx| {
                                    if s.file_import.can_pick() {
                                        s.file_import.pick(source.clone());
                                        s.show_manager(Page::Import, w, cx);
                                    }
                                }),
                            ),
                        )
                    })
                    .child(
                        action("reveal", i, t!("顯示位置", "Show file"))
                            .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&folder))),
                    )
                    .child(
                        delete_action(i).on_click(
                            cx.listener(move |s, _, _, cx| s.delete_recording(&gone, cx)),
                        ),
                    ),
            )
    }
}

fn being_imported() -> String {
    t!(
        "正在重新轉錄這個錄音，完成或取消後才能刪除。",
        "This recording is being transcribed again. Delete it when that is done or canceled."
    )
    .into()
}

/// Says what was deleted, and brings it back.
fn undo_bar(gone: &Deleted, cx: &mut Context<Desk>) -> impl IntoElement {
    let hint = if cfg!(target_os = "macos") {
        t!(
            "離開筆記庫後會移到垃圾桶",
            "Goes to the Trash when you leave the library"
        )
    } else {
        t!(
            "離開筆記庫後會永久刪除",
            "Gone for good when you leave the library"
        )
    };
    div()
        .absolute()
        .left_0()
        .right_0()
        .px_3()
        .flex()
        .justify_center()
        .child(
            div()
                .debug_selector(|| "undo-bar".into())
                .occlude()
                .min_w_0()
                .max_w(px(520.))
                .flex()
                .items_center()
                .gap_4()
                .pl_4()
                .pr_2()
                .py_2()
                .rounded_xl()
                .border_1()
                .border_color(rgb(0xdce3e0))
                .bg(rgb(0xffffff))
                .shadow_md()
                .child(
                    div()
                        .min_w_0()
                        .child(div().text_sm().truncate().child(tf!(
                            "已刪除「{}」",
                            "Deleted “{}”",
                            gone.title
                        )))
                        .child(muted(hint).text_xs().truncate()),
                )
                .child(
                    button("undelete", t!("復原", "Undo"), false)
                        .on_click(cx.listener(|s, _, w, cx| s.undelete(w, cx))),
                ),
        )
        .with_animation(
            // Each deletion comes in anew.
            ElementId::Name(gone.stash.display().to_string().into()),
            Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
            |d, t| d.opacity(t).bottom(px(8. + 10. * t)),
        )
}
