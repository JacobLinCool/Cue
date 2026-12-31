//! The field at the foot of each canvas, for notes in the middle of a talk.
//! After a pause in typing it offers readable versions of the draft. A note
//! goes beside the sentence it is about, which a model chooses. Only when that
//! fails does the time decide.
use super::{Desk, FOLLOW_POSITION, TOP_SPACE, credentials, models::Work, ui};
use cue_notes::{
    assist::{Assistant, Line},
    layout::View,
    stamp,
};
use gpui::{prelude::*, *};
use gpui_component::input::{
    Enter, Escape, Input, InputEvent, InputState, MoveDown, MoveUp, Paste,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

/// Typing has paused for this long when suggestions are asked for.
pub(super) const PAUSE: Duration = Duration::from_millis(800);
/// A note written faster than this belongs to where its writing began.
const RECENT: Duration = Duration::from_secs(30);
/// How many sentences a note is matched against.
const NEARBY: usize = 10;
/// The field grows to this many lines, then scrolls.
const MAX_LINES: usize = 6;

/// A note file and one of its canvases.
pub(super) type Place = (PathBuf, usize);

pub(super) struct Composer {
    field: Entity<InputState>,
    text: String,
    // When the draft was begun, on the clock and in the note.
    begun: Option<(Instant, u64)>,
    // Readable versions of `text`, the most likely one first.
    options: Vec<String>,
    // The options belong to an earlier draft.
    stale: bool,
    pick: Option<usize>,
    asking: bool,
    message: Option<String>,
    // Waits for a pause and then for the answer. Replacing it cancels both.
    task: Option<Task<()>>,
}

pub(super) fn assistant() -> Assistant {
    // Tests answer the jobs themselves and never use the network.
    if cfg!(test) {
        Assistant::channel().0
    } else {
        Assistant::start()
    }
}

impl Composer {
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.text.is_empty() && self.options.is_empty() && self.begun.is_none()
    }

    #[cfg(test)]
    pub(super) fn backdate(&mut self, by: Duration) {
        self.begun.as_mut().unwrap().0 -= by;
    }

    fn forget_options(&mut self) {
        self.options.clear();
        self.stale = false;
        self.pick = None;
        self.asking = false;
        self.task = None;
    }
}

fn hint() -> &'static str {
    t!("隨手記下想法或疑問…", "Jot down a thought or question…")
}

impl Desk {
    /// Put the hints and messages of the input boxes into the language in use.
    pub(super) fn translate_composers(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        for composer in self.composers.values_mut() {
            composer.message = None;
            composer
                .field
                .update(cx, |f, cx| f.set_placeholder(hint(), w, cx));
        }
    }

    fn composer_place(&self, canvas: usize) -> Place {
        (self.library.active_path(), canvas)
    }

    /// Make the fields of the canvases on screen. They need a window.
    pub(super) fn prepare_composers(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let open: Vec<_> = self.book.layout.open_canvases().collect();
        for canvas in open {
            let place = self.composer_place(canvas);
            if self.composers.contains_key(&place) {
                continue;
            }
            let field = cx.new(|cx| {
                InputState::new(w, cx)
                    .auto_grow(1, MAX_LINES)
                    .placeholder(hint())
            });
            let owner = place.clone();
            cx.subscribe_in(&field, w, move |s, field, event: &InputEvent, w, cx| {
                match event {
                    InputEvent::Change => {
                        let text = field.read(cx).value().to_string();
                        s.draft_changed(&owner, text, w, cx);
                    }
                    InputEvent::Focus => s.activate(owner.1, cx),
                    _ => {}
                }
                cx.notify();
            })
            .detach();
            self.composers.insert(
                place,
                Composer {
                    field,
                    text: String::new(),
                    begun: None,
                    options: Vec::new(),
                    stale: false,
                    pick: None,
                    asking: false,
                    message: None,
                    task: None,
                },
            );
        }
    }

    fn draft_changed(
        &mut self,
        place: &Place,
        text: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = (Instant::now(), self.now());
        let Some(composer) = self.composers.get_mut(place) else {
            return;
        };
        if composer.text == text {
            return;
        }
        composer.text = text;
        composer.pick = None;
        if composer.text.trim().is_empty() {
            composer.begun = None;
            composer.forget_options();
            return;
        }
        let began = composer.begun.is_none();
        composer.begun.get_or_insert(now);
        composer.message = None;
        composer.asking = false;
        composer.stale = true;
        if began {
            self.warm_models();
        }
        let owner = place.clone();
        let Some(composer) = self.composers.get_mut(place) else {
            return;
        };
        composer.task = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let Ok(Some(answer)) = this.update_in(cx, |s, w, cx| s.ask(&owner, w, cx)) else {
                return;
            };
            let answer = answer.await;
            let _ = this.update(cx, |s, cx| {
                let Some(composer) = s.composers.get_mut(&owner) else {
                    return;
                };
                composer.forget_options();
                match answer {
                    Ok(Ok(options)) => {
                        // Repeating the draft offers nothing.
                        let draft = composer.text.trim();
                        composer.options = options.into_iter().filter(|o| o != draft).collect();
                    }
                    Ok(Err(error)) => composer.message = Some(error.to_string()),
                    Err(_) => {
                        composer.message = Some(t!("暫時沒有建議", "No suggestions for now").into())
                    }
                }
                cx.notify();
            });
        }));
    }

    fn ask(
        &mut self,
        place: &Place,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<tokio::sync::oneshot::Receiver<anyhow::Result<Vec<String>>>> {
        // Another note may have been opened during the pause.
        if *place != self.composer_place(place.1) || composing(&self.composers[place].field, w, cx)
        {
            return None;
        }
        let draft = self.composers[place].text.clone();
        let tools = self.tools(Work::Write);
        let composer = self.composers.get_mut(place)?;
        if tools.is_empty() {
            composer.options.clear();
            composer.stale = false;
            return None;
        }
        composer.asking = true;
        cx.notify();
        let row = self.usual_row(place);
        let (finder, lines) = (self.finder(), self.nearby(row));
        Some(self.assistant.suggest(tools, finder, draft, lines, row))
    }

    pub(super) fn assistant_key(&self) -> Option<String> {
        credentials::load(&self.key_path)
            .ok()
            .flatten()
            .or_else(|| std::env::var("GEMINI_API_KEY").ok())
            .filter(|key| !key.is_empty())
    }

    /// What has been said so far: finished sentences and the one being spoken.
    fn spoken(&self) -> usize {
        let live = self.pending.as_ref().is_some_and(|p| !p.preview.is_empty());
        self.book.segments.len() + usize::from(live)
    }

    fn spoken_at(&self, row: usize) -> Option<u64> {
        match self.book.segments.get(row) {
            Some(segment) => segment.at,
            None => self.pending.as_ref().map(|p| p.at),
        }
    }

    /// The row that a draft belongs to when no model has chosen one. Without a
    /// recording there is no present moment, so it is the row being looked at.
    fn usual_row(&self, place: &Place) -> Option<usize> {
        let last = self.spoken().checked_sub(1)?;
        if self.pending.is_none() {
            let middle =
                -self.scroll.offset().y + self.scroll.bounds().size.height * FOLLOW_POSITION;
            return (0..=last)
                .take_while(|&row| self.row_top(row).is_some_and(|top| top <= middle))
                .last();
        }
        let at = match self.composers.get(place).and_then(|c| c.begun) {
            Some((clock, at)) if clock.elapsed() <= RECENT => at,
            _ => self.now(),
        };
        (0..=last)
            .rev()
            .find(|&row| self.spoken_at(row).is_some_and(|start| start <= at))
            .or(Some(last))
    }

    /// The sentences around a row. While recording these are the latest ones.
    fn nearby(&self, row: Option<usize>) -> Vec<Line> {
        let Some(row) = row else { return Vec::new() };
        let end = if self.pending.is_some() {
            self.spoken()
        } else {
            self.spoken().min(row + NEARBY / 2)
        };
        (end.saturating_sub(NEARBY).min(row)..end)
            .map(|row| Line {
                row,
                at: self.spoken_at(row),
                text: match self.book.segments.get(row) {
                    Some(segment) => segment.text.clone(),
                    None => (self.pending.as_ref()).map_or_else(String::new, |p| p.preview.clone()),
                },
            })
            .collect()
    }

    /// Where a row begins on the page, if every row above has been laid out at
    /// this width. They have not while the transcript is folded.
    pub(super) fn row_top(&self, row: usize) -> Option<Pixels> {
        if self.book.layout.transcript_folded {
            return None;
        }
        self.book.segments[..row]
            .iter()
            .enumerate()
            .try_fold(TOP_SPACE, |y, (i, segment)| {
                Some(y + self.row_heights.get(i, segment.text.len())?)
            })
    }

    fn beside(&self, row: Option<usize>) -> Option<f32> {
        // The text of a note then lines up with the text of the row.
        Some(f32::from(self.row_top(row?)?) + 2.)
    }

    fn placed_message(&self, row: Option<usize>, y: Option<f32>) -> String {
        match row.and_then(|row| self.spoken_at(row)) {
            Some(at) if y.is_some() => tf!(
                "已放在 {} 那一句旁邊",
                "Placed beside the sentence at {}",
                stamp(at)
            ),
            _ => t!("已放到畫布上", "Placed on the canvas").into(),
        }
    }

    /// Put the draft, or the option taken instead, on the canvas. It is saved at
    /// once where the time puts it, so nothing is lost while the model chooses,
    /// and stays there only if the model fails.
    fn send_note(
        &mut self,
        canvas: usize,
        option: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = self.composer_place(canvas);
        let Some(composer) = self.composers.get(&place) else {
            return;
        };
        let draft = composer.text.trim().to_owned();
        let text = match option {
            Some(i) => composer.options.get(i).cloned().unwrap_or_default(),
            None => draft.clone(),
        };
        if text.is_empty() {
            return;
        }
        let row = self.usual_row(&place);
        let lines = self.nearby(row);
        let y = self.beside(row);
        let written = self.pending.as_ref().map(|_| {
            let now = self.now();
            (composer.begun.map_or(now, |(_, at)| at), now)
        });
        let by_time = self.placed_message(row, y);
        // The hasty words may name something that the chosen version left out.
        let about = if text == draft {
            draft
        } else {
            format!("{text}\n(first typed as: {draft})")
        };
        let tools = self.tools(Work::Place);
        let choose = !tools.is_empty() && y.is_some() && lines.len() > 1;
        let answer = choose.then(|| self.assistant.place(tools, about, lines, written));
        let note = self.add_note(canvas, y, text, w, cx);

        let composer = self.composers.get_mut(&place).unwrap();
        composer.text.clear();
        composer.begun = None;
        composer.forget_options();
        composer.message = Some(match answer {
            Some(_) => t!("正在找對應的句子…", "Finding the sentence it is about…").into(),
            None => by_time.clone(),
        });
        composer.field.clone().update(cx, |field, cx| {
            field.set_value("", w, cx);
            field.focus(w, cx);
        });

        let Some(answer) = answer else { return };
        cx.spawn_in(w, async move |this, cx| {
            let chosen = answer.await.ok().flatten();
            let _ = this.update_in(cx, |s, w, cx| {
                let mut message = by_time;
                if let Some(row) = chosen
                    && s.composer_place(canvas) == place
                    && let Some(y) = s.beside(Some(row))
                    && s.move_note(canvas, note, y, w, cx)
                {
                    message = s.placed_message(Some(row), Some(y));
                }
                if let Some(composer) = s.composers.get_mut(&place)
                    && composer.text.is_empty()
                {
                    composer.message = Some(message);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Up and down go through the options, which stand above the field with
    /// the most likely one nearest to it. Returns false if there are none.
    fn move_pick(&mut self, canvas: usize, up: bool, cx: &mut Context<Self>) -> bool {
        let place = self.composer_place(canvas);
        let Some(composer) = self.composers.get_mut(&place) else {
            return false;
        };
        if composer.stale || composer.options.is_empty() {
            return false;
        }
        composer.pick = match (composer.pick, up) {
            (None, true) => Some(0),
            (Some(i), true) => Some((i + 1).min(composer.options.len() - 1)),
            (None, false) => return false,
            (Some(i), false) => i.checked_sub(1),
        };
        cx.notify();
        true
    }

    /// Escape goes back one step: the picked option, the options, the field.
    fn leave_composer(&mut self, canvas: usize, w: &mut Window, cx: &mut Context<Self>) {
        let place = self.composer_place(canvas);
        if let Some(composer) = self.composers.get_mut(&place) {
            if composer.pick.take().is_none() {
                if composer.options.is_empty() && !composer.asking {
                    w.focus(&self.canvas_focus);
                }
                composer.forget_options();
            }
            cx.notify();
        }
    }

    pub(super) fn composers(&self, width: Pixels, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let layout = &self.book.layout;
        let column = |folded: bool| if folded { super::columns::STRIP } else { width };
        let mut left = column(layout.transcript_folded);
        let mut fields = Vec::new();
        for pane in &layout.panes {
            if !pane.folded {
                let View::Canvas(canvas) = pane.view;
                fields.extend(self.composer(canvas, left, width, cx));
            }
            left += column(pane.folded);
        }
        fields
    }

    fn composer(
        &self,
        canvas: usize,
        left: Pixels,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let composer = self.composers.get(&self.composer_place(canvas))?;
        let field = composer.field.clone();
        let options = (composer.options.iter().enumerate().rev()).map(|(i, text)| {
            let picked = composer.pick == Some(i);
            div()
                .id(("suggestion", i))
                .debug_selector(move || format!("suggestion-{canvas}-{i}"))
                .px(px(10.))
                .py(px(6.))
                .rounded_md()
                .line_height(px(21.))
                .when(picked, |d| d.bg(rgb(ui::TINT)))
                .map(|d| {
                    if composer.stale {
                        return d.opacity(0.45);
                    }
                    d.cursor_pointer()
                        .when(!picked, |d| d.hover(|s| s.bg(rgb(ui::HOVER))))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.send_note(canvas, Some(i), w, cx);
                        }))
                })
                .child(text.clone())
        });
        let hint: Option<SharedString> = if composer.asking {
            Some(t!("正在整理成看得懂的說法…", "Working out what you mean…").into())
        } else if let Some(message) = &composer.message {
            Some(message.clone().into())
        } else if composer.text.is_empty() {
            None
        } else if composer.pick.is_some() {
            Some(t!("Enter 放上選取的說法", "Enter to place the chosen version").into())
        } else if composer.options.is_empty() || composer.stale {
            Some(
                t!(
                    "Enter 放上畫布，⇧Enter 換行",
                    "Enter to place it, ⇧Enter for a new line"
                )
                .into(),
            )
        } else {
            Some(
                t!(
                    "Enter 放上原文，↑ 選擇說法",
                    "Enter to keep your words, ↑ to choose a version"
                )
                .into(),
            )
        };
        let card = div()
            .debug_selector(move || format!("composer-{canvas}"))
            .w_full()
            .max_w(px(620.))
            .flex()
            .flex_col()
            .p(px(4.))
            .text_sm()
            .rounded_lg()
            .border_1()
            .border_color(rgb(0xdce3e0))
            .bg(rgb(0xffffff))
            .shadow_md()
            // The canvas underneath must not take clicks meant for the field.
            .block_mouse_except_scroll()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when(!composer.options.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .pb(px(4.))
                        .mb(px(4.))
                        .border_b_1()
                        .border_color(rgb(ui::LINE))
                        .children(options),
                )
            })
            .child(
                div()
                    .debug_selector(move || format!("composer-input-{canvas}"))
                    .child(Input::new(&field).appearance(false)),
            )
            .children(hint.map(|hint| {
                div()
                    .px(px(10.))
                    .pb(px(4.))
                    .text_xs()
                    .text_color(rgb(ui::MUTED))
                    .child(hint)
            }));
        // The field handles these keys itself, so they are taken before it.
        // While an input method is composing they all belong to it.
        let on_enter = field.clone();
        let on_up = field.clone();
        let on_down = field.clone();
        let on_escape = field.clone();
        let on_key = field.clone();
        Some(
            div()
                .absolute()
                .bottom(px(12.))
                .left(left)
                .w(width)
                .px(px(12.))
                .flex()
                .justify_center()
                .capture_action(cx.listener(move |s, _: &Enter, w, cx| {
                    if !composing(&on_enter, w, cx) {
                        let place = s.composer_place(canvas);
                        let pick = s.composers.get(&place).and_then(|c| c.pick);
                        s.send_note(canvas, pick, w, cx);
                        cx.stop_propagation();
                    }
                }))
                .capture_action(cx.listener(move |s, _: &MoveUp, w, cx| {
                    if !composing(&on_up, w, cx) && s.move_pick(canvas, true, cx) {
                        cx.stop_propagation();
                    }
                }))
                .capture_action(cx.listener(move |s, _: &MoveDown, w, cx| {
                    if !composing(&on_down, w, cx) && s.move_pick(canvas, false, cx) {
                        cx.stop_propagation();
                    }
                }))
                .capture_action(cx.listener(move |s, _: &Escape, w, cx| {
                    if !composing(&on_escape, w, cx) {
                        s.leave_composer(canvas, w, cx);
                        cx.stop_propagation();
                    }
                }))
                // An image goes to the canvas, as anywhere else on it.
                .capture_action(cx.listener(move |s, _: &Paste, w, cx| {
                    s.activate(canvas, cx);
                    if s.paste_clipboard_image(w, cx) {
                        cx.stop_propagation();
                    }
                }))
                // No action is bound to a line break, only to Enter.
                .capture_key_down(cx.listener(move |_, e: &KeyDownEvent, w, cx| {
                    let keys = e.keystroke.modifiers;
                    if e.keystroke.key == "enter"
                        && (keys.shift || keys.alt)
                        && !composing(&on_key, w, cx)
                    {
                        on_key.update(cx, |field, cx| field.replace("\n", w, cx));
                        cx.stop_propagation();
                    }
                }))
                .child(card)
                .into_any_element(),
        )
    }
}

fn composing(field: &Entity<InputState>, w: &mut Window, cx: &mut App) -> bool {
    field.update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
}
