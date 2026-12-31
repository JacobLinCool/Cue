//! Closing the window ends the live session, so ask first, then wait for the
//! last final before the window goes away.
use super::Desk;
use gpui::*;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) enum Closing {
    #[default]
    No,
    /// The question is on screen.
    Asking,
    /// The session is stopping. The window closes once it has ended.
    Waiting,
}

impl Desk {
    pub(super) fn guard_close(w: &mut Window, cx: &mut Context<Self>) {
        let desk = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            desk.update(cx, |s, cx| s.may_close(w, cx)).unwrap_or(true)
        });
    }

    /// Whether the window may close now. During a live session it asks instead.
    fn may_close(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.busy {
            return true;
        }
        match self.closing {
            Closing::Asking => return false,
            // A second attempt does not wait for the last final.
            Closing::Waiting => return true,
            Closing::No => (),
        }
        if self.stop.is_none() {
            // Already stopped by hand, only the last final is missing.
            self.closing = Closing::Waiting;
            return false;
        }
        self.closing = Closing::Asking;
        let answer = w.prompt(
            PromptLevel::Warning,
            t!("正在轉錄，要停止並關閉視窗嗎？", "Transcription is running. Stop and close the window?"),
            Some(t!("關閉視窗會結束這次轉錄。Cue 會先等最後一段定稿並存好筆記。", "Closing the window ends this session. Cue first waits for the last sentence and saves the note.")),
            // The safe choice comes first, so Return never ends a meeting.
            &[PromptButton::cancel(t!("繼續轉錄", "Keep transcribing")),
                PromptButton::ok(t!("停止並關閉", "Stop and close")),
            ],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            let stop = answer.await == Ok(1);
            let _ = this.update_in(cx, |s, w, cx| {
                if !stop {
                    s.closing = Closing::No;
                } else if s.busy {
                    s.closing = Closing::Waiting;
                    if s.stop.is_some() {
                        s.toggle(cx);
                    }
                } else {
                    // The session ended by itself while the question was open.
                    s.close_window(w);
                }
            });
        })
        .detach();
        false
    }

    /// Close the window, unless the note could not be saved.
    pub(super) fn close_window(&mut self, w: &mut Window) {
        self.closing = Closing::No;
        if self.flush_saves() {
            w.remove_window();
        }
    }
}
