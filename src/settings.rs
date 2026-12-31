use super::{Desk, backups, button, credentials, ui};
use cue_notes::language::Language;
use gpui::{prelude::*, *};
use gpui_component::{
    WindowExt,
    input::{Input, InputState},
    notification::Notification,
    switch::Switch,
};
use std::{io, path::Path};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Gemini,
    Models,
    Transcription,
}

enum KeyView {
    Saved,
    Edit {
        field: Entity<InputState>,
        replacing: bool,
    },
    ConfirmRemoval,
}

pub(super) struct Settings {
    page: Page,
    focus: FocusHandle,
    pub services: backups::Services,
    key: KeyView,
    error: Option<&'static str>,
    recording_error: Option<String>,
    // Opened because a session could not start without a key.
    start_after_key: bool,
}

const KEY_PAGE: &str = "https://aistudio.google.com/apikey";

fn key_hint() -> &'static str {
    t!("貼上 Gemini API 金鑰", "Paste your Gemini API key")
}

fn new_input(w: &mut Window, cx: &mut Context<Desk>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(w, cx).masked(true).placeholder(key_hint()))
}

impl Desk {
    pub(super) fn open_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        w.focus(&focus);
        self.drag = None;
        self.gesture = None;
        self.pause_playback();
        self.settings = Some(Settings::load(&self.key_path, focus, w, cx));
        self.look_for_apple(cx);
        cx.notify();
    }

    /// Change the language of the interface at once, everywhere in the window.
    fn choose_interface(
        &mut self,
        choice: Option<Language>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.library.set_interface(choice) {
            w.push_notification(Notification::error(error), cx);
            return;
        }
        super::speak(choice);
        self.language
            .update(cx, |f, cx| f.set_placeholder(super::language_hint(), w, cx));
        self.translate_composers(w, cx);
        if let Some(settings) = &self.settings {
            settings.services.translate(w, cx);
            if let KeyView::Edit { field, .. } = &settings.key {
                field.update(cx, |f, cx| f.set_placeholder(key_hint(), w, cx));
            }
        }
        cx.notify();
    }

    pub(super) fn show_services(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(settings) = &mut self.settings {
            settings.page = Page::Gemini;
            w.focus(&settings.focus);
        }
        cx.notify();
    }

    fn close_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.canvas_focus);
        self.settings = None;
        self.refresh_key();
        cx.notify();
    }

    fn save_key(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &mut self.settings else {
            return;
        };
        let KeyView::Edit { field, .. } = &settings.key else {
            return;
        };
        match credentials::save(&self.key_path, field.read(cx).value().trim()) {
            Ok(()) => {
                w.focus(&settings.focus);
                settings.key = KeyView::Saved;
                settings.error = None;
            }
            Err(e) => {
                settings.error = Some(if e.kind() == io::ErrorKind::InvalidInput {
                    t!(
                        "請輸入完整的 API 金鑰，只能包含英文字母、數字、連字號與底線。",
                        "Enter the whole API key. It has only letters, digits, hyphens and underscores."
                    )
                } else {
                    t!(
                        "無法儲存金鑰，請檢查 Cue 設定資料夾的權限。",
                        "Could not save the key. Check the permissions of the Cue settings folder."
                    )
                });
            }
        }
        self.refresh_key();
        cx.notify();
    }

    fn remove_key(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = &mut self.settings else {
            return;
        };
        if !matches!(settings.key, KeyView::ConfirmRemoval) {
            return;
        }
        match credentials::clear(&self.key_path) {
            Ok(()) => *settings = Settings::load(&self.key_path, settings.focus.clone(), w, cx),
            Err(_) => {
                settings.error = Some(t!(
                    "無法移除金鑰，請檢查 Cue 設定資料夾的權限。",
                    "Could not remove the key. Check the permissions of the Cue settings folder."
                ))
            }
        }
        self.refresh_key();
        cx.notify();
    }
}

pub(super) fn caption(text: &'static str) -> Div {
    div().text_sm().text_color(rgb(ui::MUTED)).child(text)
}

pub(super) fn heading(title: &'static str, subtitle: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .mb_6()
        .child(
            div()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(caption(subtitle))
}

pub(super) fn section() -> Div {
    div()
        .border_t_1()
        .border_color(rgb(ui::LINE))
        .py_5()
        .flex()
        .flex_col()
        .gap_3()
}

fn line() -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .flex_wrap()
}

pub(super) fn label(text: &'static str) -> Div {
    div()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// One of a few choices, of which exactly one is on.
pub(super) fn choice(
    id: (&'static str, usize),
    label: &'static str,
    selected: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || format!("{}-{}", id.0, id.1))
        .h(ui::CONTROL)
        .px(px(10.))
        .flex()
        .items_center()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .hover(|d| d.bg(rgb(ui::HOVER)))
        .when(selected, |d| {
            d.bg(rgb(ui::TINT)).text_color(rgb(ui::ACCENT))
        })
        .child(label)
}

pub(super) fn nav(
    id: &'static str,
    title: &'static str,
    icon: &'static str,
    selected: bool,
) -> Stateful<Div> {
    let color = rgb(if selected { 0x0a564b } else { 0x2b413c });
    div()
        .id(id)
        .debug_selector(|| id.into())
        .flex()
        .items_center()
        .gap_2()
        .text_sm()
        .text_color(color)
        .cursor_pointer()
        .rounded_md()
        .px_2()
        .h(px(30.))
        .hover(|d| d.bg(rgb(ui::HOVER)))
        .when(selected, |d| {
            d.bg(rgb(ui::TINT)).font_weight(FontWeight::MEDIUM)
        })
        .child(
            gpui::svg()
                .flex_shrink_0()
                .path(icon)
                .text_color(color)
                .size(px(16.)),
        )
        .child(title)
}

impl Settings {
    fn load(path: &Path, focus: FocusHandle, w: &mut Window, cx: &mut Context<Desk>) -> Self {
        // Never put a stored credential in a text field or its undo history.
        let (key, error) = match credentials::load(path) {
            Ok(Some(_)) => (KeyView::Saved, None),
            Ok(None) => (
                KeyView::Edit {
                    field: new_input(w, cx),
                    replacing: false,
                },
                None,
            ),
            Err(_) => (
                KeyView::Edit {
                    field: new_input(w, cx),
                    replacing: false,
                },
                Some(t!(
                    "無法讀取本機金鑰。請檢查檔案權限或重新儲存。",
                    "Could not read the saved key. Check the file permissions or save it again."
                )),
            ),
        };
        Self {
            page: Page::Gemini,
            focus,
            services: Default::default(),
            key,
            error,
            recording_error: None,
            start_after_key: false,
        }
    }

    pub(super) fn focus(&self, w: &mut Window) {
        w.focus(&self.focus);
    }

    /// Show the key first and explain that it is needed to start.
    pub(super) fn require_key(&mut self, w: &mut Window, cx: &mut Context<Desk>) {
        self.page = Page::Gemini;
        self.start_after_key = true;
        if let KeyView::Edit { field, .. } = &self.key {
            field.update(cx, |input, cx| input.focus(w, cx));
        }
    }

    pub(super) fn render(&self, desk: &Desk, w: &Window, cx: &mut Context<Desk>) -> Div {
        let compact = w.viewport_size().width < px(720.);
        let mut navigation = div()
            .flex()
            .gap_1()
            .flex_shrink_0()
            .when(!compact, |d| d.flex_col().w(px(200.)).px_2().py_4())
            .when(compact, |d| d.p_2().flex_wrap().items_center())
            .child(
                nav(
                    "settings-back",
                    t!("返回筆記", "Back to note"),
                    "back.svg",
                    false,
                )
                .on_click(cx.listener(|s, _, w, cx| s.close_settings(w, cx))),
            )
            .when(!compact, |d| {
                d.child(
                    caption(t!("設定", "Settings"))
                        .mt_6()
                        .mb_1()
                        .px_2()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM),
                )
            });
        for (page, id, title, icon) in [
            (
                Page::Gemini,
                "settings-gemini",
                t!("雲端服務", "Cloud services"),
                "key.svg",
            ),
            (
                Page::Models,
                "settings-models",
                t!("模型", "Models"),
                "settings-2.svg",
            ),
            (
                Page::Transcription,
                "settings-transcription",
                t!("語言與錄音", "General"),
                "mic.svg",
            ),
        ] {
            navigation = navigation.child(nav(id, title, icon, self.page == page).on_click(
                cx.listener(move |desk, _, w, cx| {
                    if let Some(settings) = &mut desk.settings {
                        settings.page = page;
                        w.focus(&settings.focus);
                        cx.notify();
                    }
                }),
            ));
        }
        if desk.busy {
            navigation = navigation
                .when(!compact, |d| d.child(div().flex_1()))
                .child(
                    line()
                        .px_3()
                        .child(div().text_sm().child(desk.status_text().to_owned()))
                        .when(desk.stop.is_some(), |d| {
                            d.child(
                                button("settings-stop", t!("停止", "Stop"), false)
                                    .on_click(cx.listener(|s, _, _, cx| s.toggle(cx))),
                            )
                        }),
                );
        }
        let body = match self.page {
            Page::Gemini => self.gemini(desk, cx),
            Page::Models => desk.model_page(cx),
            Page::Transcription => self.transcription(desk, cx),
        };
        div()
            .size_full()
            .flex()
            .bg(rgb(ui::SIDE))
            .text_color(rgb(0x233c38))
            .when(compact, |d| d.flex_col())
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|desk, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    desk.close_settings(w, cx);
                }
            }))
            .child(navigation)
            .child(
                div()
                    .id("settings-content")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .bg(rgb(0xffffff))
                    .border_color(rgb(ui::LINE))
                    .when(!compact, |d| d.border_l_1().px_10().py_8())
                    .when(compact, |d| d.border_t_1().p_5())
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(body.flex_shrink_0().w_full().max_w(px(600.))),
            )
    }

    fn gemini(&self, desk: &Desk, cx: &mut Context<Desk>) -> Div {
        let env = desk.env_key;
        let get_key = || {
            button("key-get", t!("取得金鑰", "Get a key"), false)
                .on_click(cx.listener(|_, _, _, cx| cx.open_url(KEY_PAGE)))
        };
        // Coming from 開始: say why, and continue to the session once the key is in.
        let reason = self.start_after_key.then(|| {
            let saved = desk.key_ready;
            line()
                .p_4()
                .mb_6()
                .rounded_lg()
                .bg(rgb(if saved { 0xe4f1ec } else { 0xfff2dc }))
                .child(caption(if saved {
                    t!("已可開始。請先確認參與者同意轉錄。", "Ready to start. First make sure that everyone agrees to be transcribed.")
                } else {
                    t!("還沒有可用的轉錄模型。貼上 Gemini 金鑰、在下方加入其他服務，或到「模型」下載本機模型。", "Nothing can transcribe yet. Paste a Gemini key, add another service below, or download a local model under “Models”.")
                }))
                .when(saved && !desk.busy, |d| {
                    d.child(
                        button("key-start", t!("返回並開始轉錄", "Go back and start"), true).on_click(cx.listener(
                            |s, _, w, cx| {
                                s.close_settings(w, cx);
                                s.toggle(cx);
                            },
                        )),
                    )
                })
        });
        let cancel = || {
            button("key-cancel", t!("取消", "Cancel"), false).on_click(cx.listener(
                |s, _, w, cx| {
                    if let Some(settings) = &mut s.settings {
                        w.focus(&settings.focus);
                        *settings = Self::load(&s.key_path, settings.focus.clone(), w, cx);
                        cx.notify();
                    }
                },
            ))
        };
        let controls = match &self.key {
            KeyView::Saved => line()
                .child(
                    caption(t!("已儲存在此裝置", "Saved on this device")).text_color(rgb(0x13594e)),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            button("key-replace", t!("更換", "Replace"), false).on_click(
                                cx.listener(|s, _, w, cx| {
                                    if let Some(settings) = &mut s.settings {
                                        let field = new_input(w, cx);
                                        field.update(cx, |input, cx| input.focus(w, cx));
                                        settings.key = KeyView::Edit {
                                            field,
                                            replacing: true,
                                        };
                                        cx.notify();
                                    }
                                }),
                            ),
                        )
                        .child(
                            button("key-remove", t!("移除", "Remove"), false)
                                .text_color(rgb(0xa43b28))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    if let Some(settings) = &mut s.settings {
                                        settings.key = KeyView::ConfirmRemoval;
                                        cx.notify();
                                    }
                                })),
                        ),
                ),
            KeyView::ConfirmRemoval => line()
                .child(caption(if env {
                    t!(
                        "移除本機金鑰後，將使用環境變數。確定移除？",
                        "Without the saved key, Cue uses the environment variable. Remove it?"
                    )
                } else {
                    t!(
                        "確定要從這台裝置移除金鑰嗎？",
                        "Remove the key from this device?"
                    )
                }))
                .child(
                    div().flex().gap_2().child(cancel()).child(
                        button("key-confirm-remove", t!("確認移除", "Remove"), false)
                            .bg(rgb(0xfbe8e5))
                            .text_color(rgb(0x9e2f22))
                            .on_click(cx.listener(|s, _, w, cx| s.remove_key(w, cx))),
                    ),
                ),
            KeyView::Edit { field, replacing } => div()
                .flex()
                .flex_col()
                .gap_2()
                .when(env && !*replacing && self.error.is_none(), |d| {
                    d.child(caption(t!(
                        "目前使用環境變數 GEMINI_API_KEY。儲存後將優先使用本機金鑰。",
                        "Using the environment variable GEMINI_API_KEY. A saved key comes first."
                    )))
                })
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .debug_selector(|| "key-input".into())
                                .flex_1()
                                .min_w(px(150.))
                                .capture_key_down(cx.listener(|desk, e: &KeyDownEvent, w, cx| {
                                    if e.keystroke.key == "enter" {
                                        cx.stop_propagation();
                                        desk.save_key(w, cx);
                                    }
                                }))
                                .child(Input::new(field)),
                        )
                        .when(*replacing, |d| d.child(cancel()))
                        .child(
                            button("key-save", t!("儲存", "Save"), true)
                                .on_click(cx.listener(|s, _, w, cx| s.save_key(w, cx))),
                        ),
                )
                .child(
                    line()
                        .child(caption(t!(
                            "還沒有金鑰？可在 Google AI Studio 建立。",
                            "No key yet? Create one in Google AI Studio."
                        )))
                        .child(get_key()),
                ),
        };
        div()
            .child(heading(
                t!("雲端服務", "Cloud services"),
                t!("只有加入金鑰的服務才會收到資料。使用順序在「模型」調整。", "Only services with a key receive data. Set their order under “Models”."),
            ))
            .children(reason)
            .child(
                section()
                    .child(label("Gemini"))
                    .child(caption(t!("可用於轉錄、整理筆記和找對應的句子。", "For transcription, tidying up notes and finding the sentence.")))
                    .child(controls)
                    .when_some(self.error, |d, msg| {
                        d.child(caption(msg).text_color(rgb(0xa43b28)))
                    }),
            )
            .child(
                section()
                    .child(label(t!("其他轉錄服務", "Other transcription services")))
                    .child(caption(
                        t!("輪到這裡的服務時，會把每句話的錄音傳給它，並可能產生費用。", "When its turn comes, a service here receives the sound of each sentence, which may cost money."),
                    ))
                    .child(desk.backup_services(&self.services, cx)),
            )
    }

    fn transcription(&self, desk: &Desk, cx: &mut Context<Desk>) -> Div {
        let language = div()
            .debug_selector(|| "language-input".into())
            .child(Input::new(&desk.language));
        let recording = Switch::new("save-recording")
            .checked(desk.library.save_recording())
            .on_click(cx.listener(|s, checked: &bool, _, cx| {
                let result = s.library.set_save_recording(*checked);
                if let Some(settings) = &mut s.settings {
                    settings.recording_error = result.err();
                }
                cx.notify();
            }));
        let mut interface = div().flex().flex_wrap().gap_1();
        // Each language is named in itself, for those who cannot read the other.
        for (i, (name, language)) in [
            (t!("跟隨系統", "Same as system"), None),
            ("繁體中文", Some(Language::Chinese)),
            ("English", Some(Language::English)),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = desk.library.interface() == language;
            interface = interface.child(
                choice(("interface", i), name, selected)
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_interface(language, w, cx))),
            );
        }
        let note = desk.note_title();
        div()
            .child(heading(t!("語言與錄音", "General"), t!("轉錄語言只屬於目前這份筆記，其他設定適用於這台裝置。", "The transcription language belongs to the current note. The rest applies to this device.")))
            .child(section()
                .child(label(t!("介面語言", "Interface language")))
                .child(interface))
            .child(section()
                .child(label(t!("轉錄語言", "Transcription language")))
                .child(div().text_sm().text_color(rgb(0x586c66)).child(tf!("「{note}」使用的語言。", "The language of “{note}”.")))
                .child(language)
                .child(caption(
                    t!("留白即可自動偵測。多個語言代碼請用逗號分隔，例如 zh-TW, en-US。下次開始轉錄時生效。", "Leave it empty to detect the language. Separate several codes with commas, such as zh-TW, en-US. Applies from the next start."),
                )))
            .child(section()
                .child(line().child(label(t!("保存錄音", "Save recording"))).child(div().debug_selector(|| "save-recording".into()).child(recording)))
                .child(caption(t!("把聲音存成 WAV，每小時約 115 MB。即使所有轉錄服務都中斷，錄音也會繼續，之後可在「筆記庫」的「錄音檔」重新轉錄。", "Keeps the sound as WAV, about 115 MB an hour. Recording goes on even if every transcription service fails, and you can transcribe it again later under “Recordings” in the library.")))
                .when_some(self.recording_error.clone(), |d,msg| d.child(div().text_sm().child(msg).text_color(rgb(0xa43b28)))))
    }
}
