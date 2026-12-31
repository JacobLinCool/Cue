use super::{Desk, button, credentials, manager::muted};
use cue_notes::{
    Book,
    import::{self, Event},
};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputState};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError},
};
use tokio::sync::oneshot;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct FileImport {
    path: Option<PathBuf>,
    state: State,
    warning: Option<String>,
    // The recording's language, which can differ from the open note's.
    language: Option<Entity<InputState>>,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Picking,
    Running {
        events: Receiver<Event>,
        cancel: Option<oneshot::Sender<()>>,
        progress: String,
        language: String,
    },
    Unsaved {
        book: Book,
        error: String,
    },
    Finished(Uuid),
    Error(String),
    Cancelled,
}

impl FileImport {
    /// What the header says about an import, when there is something to say.
    pub fn progress(&self) -> Option<&'static str> {
        match self.state {
            State::Running { .. } => Some(t!("匯入中", "Importing")),
            State::Finished(_) => Some(t!("匯入完成", "Imported")),
            State::Unsaved { .. } => Some(t!("尚未儲存", "Not saved")),
            State::Error(_) => Some(t!("匯入失敗", "Import failed")),
            _ => None,
        }
    }

    pub fn can_pick(&self) -> bool {
        !matches!(
            self.state,
            State::Picking | State::Running { .. } | State::Unsaved { .. }
        )
    }

    pub fn pick(&mut self, path: PathBuf) {
        self.warning = None;
        match import::validate(&path) {
            Ok(()) => {
                self.path = Some(path);
                self.state = State::Idle;
            }
            Err(e) => {
                self.path = None;
                self.state = State::Error(e);
            }
        }
    }

    fn save(&mut self, library: &mut super::Library, book: Book) {
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .unwrap_or_default()
            .to_string_lossy();
        let title: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
        let title = if title.trim().is_empty() {
            t!("音檔轉錄", "Audio transcript")
        } else {
            title.trim()
        };
        self.state = match library.create(title, &book, false) {
            Ok(id) => State::Finished(id),
            Err(error) => State::Unsaved { book, error },
        };
    }

    fn retry(&mut self, library: &mut super::Library) {
        if matches!(self.state, State::Unsaved { .. })
            && let State::Unsaved { book, .. } = std::mem::take(&mut self.state)
        {
            self.save(library, book);
        }
    }

    pub fn render(&self, desk: &Desk, cx: &mut Context<Desk>) -> Div {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("匯入音檔", "Import audio")),
            )
            .child(muted(
                t!("轉錄現有的音檔。完成後會以檔名建立新筆記，你可以繼續使用即時轉錄。", "Transcribe a file you already have. It becomes a new note named after the file. You can go on transcribing live meanwhile."),
            ))
            .child(
                div()
                    .mt_3()
                    .border_t_1()
                    .border_color(rgb(0xe3e8e5))
                    .pt_5()
                    .child(div().font_weight(FontWeight::MEDIUM).child(t!("音訊來源", "Audio file")))
                    .child(
                        muted(tf!(
                            "{}　·　最多 2 GB、8 小時", "{} · up to 2 GB and 8 hours",
                            import::EXTENSIONS.join(t!("、", ", ")).to_uppercase()
                        ))
                        .mt_2(),
                    ),
            );
        if let Some(path) = &self.path {
            body = body.child(
                div().text_ellipsis().child(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                ),
            );
        }
        match &self.state {
            State::Picking => body = body.child(muted(t!("正在選擇檔案…", "Choosing a file…"))),
            State::Running {
                progress, cancel, ..
            } => {
                body = body
                    .child(muted(if cancel.is_some() {
                        progress.clone()
                    } else {
                        t!("正在取消匯入…", "Canceling…").into()
                    }))
                    .when(cancel.is_some(), |d| {
                        d.child(
                            div().flex().child(
                                button("cancel-import", t!("取消匯入", "Cancel import"), false)
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let State::Running { cancel, .. } =
                                            &mut s.file_import.state
                                            && let Some(stop) = cancel.take()
                                        {
                                            let _ = stop.send(());
                                            cx.notify();
                                        }
                                    })),
                            ),
                        )
                    });
            }
            State::Unsaved { error, .. } => {
                body = body
                    .child(
                        muted(tf!(
                            "轉錄已完成，請重試儲存。{error}",
                            "The transcript is ready but was not saved. Try again. {error}"
                        ))
                        .text_color(rgb(0xa43b28)),
                    )
                    .child(div().flex().child(
                        button("retry-import", t!("重新儲存", "Save again"), true).on_click(
                            cx.listener(|s, _, _, cx| {
                                s.file_import.retry(&mut s.library);
                                cx.notify();
                            }),
                        ),
                    ))
            }
            _ => {
                let done = matches!(self.state, State::Finished(_));
                match &self.state {
                    State::Finished(_) => {
                        body = body.child(
                            muted(t!("已存入筆記庫。", "Saved to the library."))
                                .text_color(rgb(0x13594e)),
                        )
                    }
                    State::Error(error) => {
                        body = body.child(muted(error.clone()).text_color(rgb(0xa43b28)))
                    }
                    State::Cancelled => {
                        body = body.child(muted(t!("已取消匯入。", "Import canceled.")))
                    }
                    _ => {}
                }
                if !done {
                    if let Some(field) = &self.language {
                        body = body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(div().font_weight(FontWeight::MEDIUM).child(t!("轉錄語言", "Transcription language")))
                                .child(
                                    div()
                                        .debug_selector(|| "import-language".into())
                                        .max_w(px(360.))
                                        .child(Input::new(field)),
                                )
                                .child(muted(
                                    t!("預設與目前的筆記相同。留白會自動偵測，多個語言以逗號分隔。", "Starts as in the current note. Leave it empty to detect the language, or separate several with commas."),
                                )),
                        );
                    }
                    body = body.child(muted(if desk.imports_locally() {
                        t!("在這台電腦上轉錄，音檔不會傳出去。", "Transcribed on this computer. The file is not sent anywhere.")
                    } else {
                        t!("按「上傳並轉錄」才會將所選音檔傳送到 Google，可能產生 API 費用。Cue 會在作業結束後要求刪除雲端檔案與轉錄作業。", "The file is sent to Google only when you press “Upload and transcribe”, which may cost money. Afterwards Cue asks Google to delete the file and the job.")
                    }));
                }
                let mut actions = div().flex().gap_2().flex_wrap().child(
                    button(
                        "pick-audio",
                        if self.path.is_none() {
                            t!("選擇音檔", "Choose a file")
                        } else {
                            t!("選擇其他音檔", "Choose another file")
                        },
                        self.path.is_none(),
                    )
                    .on_click(cx.listener(|s, _, _, cx| s.pick_audio(cx))),
                );
                if let State::Finished(id) = self.state {
                    if !desk.busy {
                        actions = actions.child(
                            button("open-import", t!("開啟筆記", "Open note"), true)
                                .on_click(cx.listener(move |s, _, w, cx| s.open_note(id, w, cx))),
                        );
                    }
                } else if self.path.is_some() {
                    actions = actions.child(
                        button(
                            "start-import",
                            if desk.imports_locally() {
                                t!("開始轉錄", "Transcribe")
                            } else {
                                t!("上傳並轉錄", "Upload and transcribe")
                            },
                            true,
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.start_import(cx))),
                    );
                }
                body = body.child(actions);
            }
        }
        body.when_some(self.warning.clone(), |d, msg| {
            d.child(muted(msg).text_color(rgb(0xa43b28)))
        })
    }

    /// The language typed on the import page, if the page has been opened.
    pub fn language_value(&self, cx: &App) -> Option<String> {
        self.language
            .as_ref()
            .map(|field| field.read(cx).value().trim().to_string())
    }

    /// Whether an import still needs a file in this place.
    pub fn uses(&self, place: &Path) -> bool {
        matches!(self.state, State::Running { .. })
            && self.path.as_ref().is_some_and(|p| p.starts_with(place))
    }

    /// Drop a choice that has been deleted.
    pub fn forget(&mut self, place: &Path) {
        if self.can_pick() && self.path.as_ref().is_some_and(|p| p.starts_with(place)) {
            self.path = None;
            self.state = State::Idle;
        }
    }

    pub fn opened(&mut self, id: Uuid) {
        if matches!(self.state,State::Finished(done) if done==id) {
            self.state = State::Idle;
            self.path = None;
        }
    }
}

impl Desk {
    /// Start each visit to the import page from the open note's language.
    pub(super) fn prepare_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.file_import.state, State::Running { .. }) {
            return;
        }
        let language = self.book.language.clone();
        self.file_import.language = Some(cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(super::language_hint())
                .default_value(language)
        }));
    }

    fn pick_audio(&mut self, cx: &mut Context<Self>) {
        if !self.file_import.can_pick() {
            return;
        }
        let previous = std::mem::replace(&mut self.file_import.state, State::Picking);
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t!("選擇要轉錄的音檔", "Choose an audio file to transcribe").into()),
        });
        cx.spawn(async move |this, cx| {
            let selection = picker.await;
            let _ = this.update(cx, |s, cx| {
                match selection {
                    Ok(Ok(Some(mut paths))) if paths.len() == 1 => {
                        s.file_import.pick(paths.remove(0))
                    }
                    Ok(Ok(None)) => s.file_import.state = previous,
                    _ => {
                        s.file_import.state =
                            State::Error(t!("無法選取音檔。", "Could not choose the file.").into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn start_import(&mut self, cx: &mut Context<Self>) {
        if !matches!(
            self.file_import.state,
            State::Idle | State::Error(_) | State::Cancelled
        ) {
            return;
        }
        let Some(path) = self.file_import.path.clone() else {
            return;
        };
        let key = match credentials::load(&self.key_path) {
            Ok(key) => Some(key.unwrap_or_default()),
            Err(_) if self.imports_locally() => None,
            Err(_) => {
                self.file_import.state = State::Error(
                    t!(
                        "無法讀取金鑰，請檢查設定。",
                        "Could not read the key. Check the settings."
                    )
                    .into(),
                );
                cx.notify();
                return;
            }
        };
        let language = self
            .file_import
            .language_value(cx)
            .unwrap_or_else(|| self.book.language.clone());
        let (events, cancel) =
            import::start(path, self.import_engines(key), super::languages(&language));
        self.file_import.warning = None;
        self.file_import.state = State::Running {
            events,
            cancel: Some(cancel),
            progress: t!("準備中…", "Preparing…").into(),
            language,
        };
        cx.notify();
    }

    pub(super) fn poll_import(&mut self, cx: &mut Context<Self>) {
        let job = &mut self.file_import;
        while let State::Running {
            events,
            progress,
            language,
            ..
        } = &mut job.state
        {
            let event = match events.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => Event::Error(
                    t!("音檔匯入意外中止。", "The import stopped unexpectedly.").into(),
                ),
            };
            match event {
                Event::Progress(message) => *progress = message,
                Event::Warning(message) => job.warning = Some(message),
                Event::Error(message) => job.state = State::Error(message),
                Event::Cancelled => job.state = State::Cancelled,
                Event::Done { segments, elapsed } => {
                    let book = Book {
                        segments,
                        elapsed,
                        language: language.clone(),
                        ..Default::default()
                    };
                    job.save(&mut self.library, book);
                }
            }
            cx.notify();
        }
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests;
