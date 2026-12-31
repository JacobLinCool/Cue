//! What the workspace tells people about the live session: the state beside
//! the live button, messages that need attention, and the first steps of an
//! empty note.
use super::{Desk, button, manager::Page, manager::muted, ui};
use cue_notes::{audio::Source, live, stamp};
use gpui::{prelude::*, *};
use gpui_component::input::Input;

/// What the live session is doing, apart from passing trouble.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Status {
    Ready,
    Connecting,
    Transcribing,
    /// Stop was pressed, the last sentence is not final yet.
    Finishing,
    Stopped,
    Interrupted,
}

impl Status {
    pub fn text(self) -> &'static str {
        match self {
            Self::Ready => t!("就緒", "Ready"),
            Self::Connecting => t!("連線中", "Connecting"),
            Self::Transcribing => t!("轉錄中", "Transcribing"),
            Self::Finishing => t!("等待定稿", "Waiting for the last sentence"),
            Self::Stopped => t!("已停止", "Stopped"),
            Self::Interrupted => t!("已中斷", "Interrupted"),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Live,
    Waiting,
    Problem,
    Quiet,
}

impl Desk {
    fn live_tone(&self) -> Tone {
        if self.save_error || (!self.busy && self.status == Status::Interrupted) {
            Tone::Problem
        } else if self.clock.is_some() && self.source == Source::Muted {
            Tone::Quiet
        } else if self.busy
            && (self.reconnecting
                || self.connecting
                || self.engine == Some(live::Engine::Nothing)
                || self.clock.is_none()
                || self.stop.is_none()
                || self.source != self.active)
        {
            Tone::Waiting
        } else if self.clock.is_some() {
            Tone::Live
        } else {
            Tone::Quiet
        }
    }

    /// The live state, then the one button that starts, stops or waits for the last final.
    pub(super) fn live_controls(&self, cx: &mut Context<Self>) -> Div {
        let finalizing = self.busy && self.stop.is_none();
        let label = self.status_text();
        let only_recording = label == t!("僅錄音", "Recording only");
        let color = match self.live_tone() {
            Tone::Live => 0x1f9d72,
            Tone::Waiting => 0xd08b1d,
            Tone::Problem => 0xc4452f,
            Tone::Quiet => 0x8a9893,
        };
        let mut text = label.to_owned();
        if self.clock.is_some() && !finalizing {
            text = format!("{text} · {}", stamp(self.now()));
        }
        if self.recording.is_some() && self.clock.is_some() && !only_recording {
            text += t!(" · 錄音中", " · Recording");
        }
        // Gemini is what people expect, so only a stand-in is named.
        match &self.engine {
            Some(live::Engine::Service(name)) => text += &format!(" · {name}"),
            Some(live::Engine::Local) => text += t!(" · 本機模型", " · Local model"),
            _ => {}
        }
        let chip = (self.status != Status::Ready || self.save_error || self.busy).then(|| {
            div()
                .debug_selector(|| "live-status".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .min_w_0()
                .text_xs()
                .text_color(rgb(ui::MUTED))
                .child(
                    div()
                        .size(px(7.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(color)),
                )
                .child(div().min_w_0().truncate().child(text))
        });
        let caption = if finalizing {
            t!("定稿中…", "Finishing…")
        } else if self.busy {
            t!("停止", "Stop")
        } else {
            t!("開始", "Start")
        };
        let live = button("live", caption, true)
            .when(finalizing, |d| d.opacity(0.6).cursor_default())
            .when(!finalizing, |d| {
                d.on_click(cx.listener(|s, _, w, cx| s.press_live(w, cx)))
            });
        div()
            .flex()
            .items_center()
            .gap_3()
            .min_w_0()
            .children(chip)
            .child(live)
    }

    /// Device, network and storage problems, each with the way out when there is one.
    pub(super) fn banners(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let banner = |text: String, urgent: bool| {
            div()
                .flex()
                .items_center()
                .gap_2()
                .flex_shrink_0()
                .px_4()
                .py_1()
                .bg(rgb(if urgent { 0xfdece8 } else { 0xfff7e8 }))
                .text_sm()
                .child(div().flex_1().min_w_0().child(text))
        };
        let warnings = [
            &self.warnings[0],
            &self.warnings[1],
            &self.gap_warning,
            &self.recording_error,
        ];
        let mut out: Vec<AnyElement> = (warnings.into_iter().enumerate())
            .filter_map(|(i, message)| Some((i, message.clone()?)))
            .map(|(i, message)| {
                let close = ui::icon_button(("warning-dismiss", i), "x.svg", t!("關閉", "Close"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        match i {
                            0 | 1 => s.warnings[i] = None,
                            2 => s.gap_warning = None,
                            _ => s.recording_error = None,
                        }
                        cx.notify();
                    }));
                banner(message, false).child(close).into_any_element()
            })
            .collect();
        if self.save_error && !self.unavailable {
            out.push(
                banner(
                    t!("這份筆記無法存到這台裝置。請檢查磁碟空間和檔案權限，再重試。", "This note cannot be saved on this device. Check the disk space and file permissions, then try again.").into(),
                    true,
                )
                .child(button("retry-save", t!("重試儲存", "Try again"), true).on_click(cx.listener(
                    |s, _, _, cx| {
                        s.save();
                        s.flush_saves();
                        cx.notify();
                    },
                )))
                .into_any_element(),
            );
        }
        if let Some(notice) = &self.notice {
            out.push(
                banner(notice.message.clone(), true)
                    .when(notice.settings, |d| {
                        d.child(
                            button("notice-settings", t!("前往設定", "Open Settings"), false)
                                .on_click(cx.listener(|s, _, w, cx| s.open_settings(w, cx))),
                        )
                    })
                    .child(
                        button("notice-dismiss", t!("知道了", "OK"), false).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.notice = None;
                                cx.notify();
                            },
                        )),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    /// Shown in place of an empty transcript: what a first session needs, in order.
    pub(super) fn first_steps(&self, cx: &mut Context<Self>) -> Div {
        let step = |n: &'static str, title: &'static str, body: AnyElement| {
            div()
                .flex()
                .gap_3()
                .child(
                    div()
                        .size(px(22.))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(0xe3eeea))
                        .text_xs()
                        .text_color(rgb(0x13594e))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(n),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(body),
                )
        };
        let key = if self.key_ready {
            muted(t!("已設定，可以開始。", "Set up. You can start.")).into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(muted(t!(
                    "用 Gemini 金鑰，或下載本機模型離線轉錄。",
                    "Use a Gemini key, or download a local model to work offline."
                )))
                .child(
                    button("first-key", t!("前往設定", "Open Settings"), true).on_click(
                        cx.listener(|s, _, w, cx| {
                            s.open_settings(w, cx);
                            if let Some(settings) = &mut s.settings {
                                settings.require_key(w, cx);
                            }
                        }),
                    ),
                )
                .into_any_element()
        };
        let language = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .debug_selector(|| "first-language".into())
                    .child(Input::new(&self.language)),
            )
            .child(muted(
                t!("留白會自動偵測。多個語言以逗號分隔，例如 zh-TW, en-US。", "Leave it empty to detect the language. Separate several with commas, such as zh-TW, en-US."),
            ))
            .into_any_element();
        div()
            .debug_selector(|| "first-steps".into())
            .px_4()
            .py_3()
            .max_w(px(470.))
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("開始這份筆記", "Start this note")),
            )
            .child(step("1", t!("轉錄服務", "Transcription"), key))
            .child(step(
                "2",
                t!("音源", "Sound"),
                muted(t!("在右上方選擇麥克風或電腦播放的聲音，線上會議可以兩者都開，建議戴耳機。打開「保存錄音」會把聲音存成音檔，轉錄中斷時也會繼續錄。", "Choose the microphone or the computer’s sound at the top right. For online meetings turn on both and wear headphones. “Save recording” keeps the sound as a file, even while transcription fails."))
                    .into_any_element(),
            ))
            .child(step("3", t!("轉錄語言", "Transcription language"), language))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .pt_1()
                    .child(muted(t!("確認參與者同意後，按「開始」。", "When everyone agrees, press “Start”.")))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(muted(t!("已經有錄音？", "Already have a recording?")))
                            .child(button("first-import", t!("匯入音檔", "Import audio"), false).on_click(
                                cx.listener(|s, _, w, cx| s.show_manager(Page::Import, w, cx)),
                            )),
                    ),
            )
    }
}

/// Live errors that a different key or language could resolve. The messages
/// come from `live` and `live::stream`.
pub(super) fn points_to_settings(message: &str) -> bool {
    ["金鑰", "API Key", "API key"]
        .iter()
        .any(|word| message.contains(word))
}
