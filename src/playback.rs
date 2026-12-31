//! Listening to a recording beside its transcript. A click on the time of a
//! sentence plays from there, and the page follows what is being said.
use super::{Desk, TOP_SPACE, manager, ui};
use cue_notes::{recordings, stamp};
use gpui::{prelude::*, *};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

pub(super) mod sound;
use sound::{Player, Sound};

const SPEEDS: [f32; 4] = [1., 1.25, 1.5, 2.];
/// Behind the sentence that is being played.
pub(super) const SPOKEN: u32 = 0xf0f6f4;
/// Below this width the player leaves out what is less needed.
const NARROW: Pixels = px(340.);

/// A recording of the open note that has a place in it.
pub(super) struct Clip {
    pub path: PathBuf,
    /// The time in the note at which it starts.
    pub at: u64,
    pub seconds: f64,
}

/// The way of the page to the sentence that is being played.
#[derive(Clone, Copy, PartialEq)]
enum Glide {
    No,
    Wanted,
    To(Pixels),
}

pub(super) struct Playback {
    pub path: PathBuf,
    /// The time in the note at which the recording starts, if it is known.
    base: Option<u64>,
    sound: Sound,
    pub playing: bool,
    position: f64,
    length: f64,
    pub segment: Option<usize>,
    /// Whether the page follows. It stops when someone scrolls away.
    follow: bool,
    glide: Glide,
    /// Where the handle is held at the moment, from 0 to 1.
    scrub: Option<f32>,
    track: Rc<Cell<Bounds<Pixels>>>,
    /// What the last drawn frame showed, to draw only when that changes.
    shown: (u64, i32),
}

impl Playback {
    fn fraction(&self) -> f32 {
        (self.scrub).unwrap_or((self.position / self.length.max(0.001)) as f32)
    }

    fn seek(&mut self, seconds: f64) {
        // A player that is asked for its very end starts over instead.
        self.position = seconds.clamp(0., (self.length - 0.05).max(0.));
        self.sound.seek(self.position);
    }

    fn play(&mut self, speed: f32) -> bool {
        if self.position >= self.length - 0.1 {
            self.seek(0.);
        }
        self.sound.set_speed(speed);
        self.playing = self.sound.play();
        self.playing
    }

    fn pause(&mut self) {
        self.sound.pause();
        self.position = self.sound.position();
        self.playing = false;
    }

    #[cfg(all(test, feature = "ui-tests"))]
    pub fn sound(&self) -> &Sound {
        &self.sound
    }
}

impl Desk {
    /// Look up the recordings of the open note and where they belong.
    pub(super) fn find_clips(&mut self) {
        self.clips.clear();
        if !sound::AVAILABLE {
            return;
        }
        let Ok(mut files) = manager::recordings(&self.library.recordings()) else {
            return;
        };
        files.reverse();
        let files: Vec<_> = (files.into_iter())
            .filter(|path| self.recording.as_ref() != Some(path))
            .filter_map(|path| Some((recordings::seconds(&path)?, path)))
            .collect();
        let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
        if !self.busy {
            // Those from before their places were kept come before all others.
            let first = self.book.recordings.first();
            let end = first.map_or(self.book.elapsed, |r| r.at);
            let earlier: Vec<_> = (files.iter())
                .map(|(seconds, path)| (name(path), *seconds))
                .take_while(|(file, _)| first.is_none_or(|r| *file != r.file))
                .collect();
            let earlier = recordings::place(&earlier, end);
            self.book.recordings.splice(0..0, earlier);
        }
        for (seconds, path) in files {
            let file = name(&path);
            if let Some(known) = self.book.recordings.iter().find(|r| r.file == file) {
                self.clips.push(Clip {
                    at: known.at,
                    path,
                    seconds,
                });
            }
        }
        self.clips.sort_by_key(|clip| clip.at);
    }

    /// The recording in which a time of the note can be heard.
    pub(super) fn clip_at(&self, at: u64) -> Option<&Clip> {
        // A sound would get into the microphone while transcribing.
        if self.busy {
            return None;
        }
        let next = self.clips.partition_point(|clip| clip.at <= at);
        let clip = self.clips.get(next.checked_sub(1)?)?;
        (((at - clip.at) as f64) < clip.seconds).then_some(clip)
    }

    fn load(&mut self, path: &Path) -> Result<&mut Playback, String> {
        if self.busy {
            return Err(t!(
                "轉錄時不能播放錄音，以免聲音又被錄進去。",
                "Recordings cannot be played while transcribing, as the sound would be picked up again."
            )
            .into());
        }
        if self.playback.as_ref().is_none_or(|p| p.path != path) {
            let sound = Sound::open(path).ok_or(t!(
                "無法播放這個錄音，檔案可能不完整。",
                "Could not play this recording. The file may be incomplete."
            ))?;
            self.playback = Some(Playback {
                path: path.into(),
                base: (self.clips.iter())
                    .find(|clip| clip.path == path)
                    .map(|clip| clip.at),
                length: sound.duration(),
                sound,
                playing: false,
                position: 0.,
                segment: None,
                follow: true,
                glide: Glide::No,
                scrub: None,
                track: Rc::default(),
                shown: Default::default(),
            });
        }
        // The page follows the recording now, not the end of the transcript.
        self.follow = false;
        Ok(self.playback.as_mut().unwrap())
    }

    /// Play from a sentence on.
    pub(super) fn play_segment(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some((path, from)) = (self.book.segments[i].at)
            .and_then(|at| self.clip_at(at).map(|c| (c.path.clone(), at - c.at)))
        else {
            return;
        };
        let speed = self.speed;
        let started = self.load(&path).map(|p| {
            p.seek(from as f64);
            p.segment = Some(i);
            p.follow = true;
            p.glide = Glide::Wanted;
            p.play(speed)
        });
        self.started(started, w, cx);
    }

    /// Play a recording of the list, or pause it.
    pub(super) fn play_file(&mut self, path: &Path, cx: &mut Context<Self>) -> Result<(), String> {
        if self.playback.as_ref().is_some_and(|p| p.path == path) {
            self.toggle_playback(cx);
            return Ok(());
        }
        let speed = self.speed;
        if !self.load(path)?.play(speed) {
            self.playback = None;
            return Err(cannot_play());
        }
        self.follow_playback();
        cx.notify();
        Ok(())
    }

    fn started(&mut self, result: Result<bool, String>, w: &mut Window, cx: &mut Context<Self>) {
        let error = match result {
            Ok(true) => None,
            Ok(false) => Some(cannot_play()),
            Err(error) => Some(error),
        };
        if let Some(error) = error {
            self.playback = None;
            gpui_component::WindowExt::push_notification(
                w,
                gpui_component::notification::Notification::error(error),
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        let speed = self.speed;
        if let Some(p) = &mut self.playback {
            if p.playing {
                p.pause();
            } else {
                p.play(speed);
            }
            cx.notify();
        }
    }

    /// Nothing may be heard where there is no way to stop it.
    pub(super) fn pause_playback(&mut self) {
        if let Some(p) = &mut self.playback
            && p.playing
        {
            p.pause();
        }
    }

    pub(super) fn close_playback(&mut self) {
        self.pause_playback();
        self.playback = None;
    }

    fn next_speed(&mut self) {
        let at = SPEEDS.iter().position(|s| *s == self.speed).unwrap_or(0);
        self.speed = SPEEDS[(at + 1) % SPEEDS.len()];
        if let Some(p) = &self.playback {
            p.sound.set_speed(self.speed);
        }
    }

    /// Stop following when someone looks elsewhere on the page.
    pub(super) fn leave_playback(&mut self) {
        if let Some(p) = &mut self.playback {
            p.follow = false;
            p.glide = Glide::No;
        }
    }

    /// The sentence that is being said at this point of the recording.
    fn segment_playing(&self) -> Option<usize> {
        let p = self.playback.as_ref()?;
        let base = p.base?;
        // A player may stop a little short of where it was sent.
        let now = base + (p.position + 0.05) as u64;
        let segments = &self.book.segments;
        let last = segments
            .iter()
            .rposition(|s| s.at.is_some_and(|at| at >= base && at <= now))?;
        let at = segments[last].at;
        // Short sentences can begin in the same second. Keep the chosen one.
        (p.segment
            .filter(|&i| segments.get(i).is_some_and(|s| s.at == at)))
        .or_else(|| segments.iter().position(|s| s.at == at))
    }

    fn follow_playback(&mut self) {
        let spoken = self.segment_playing();
        // Notes do not move under the person who writes them.
        let writing = self.editor.is_some();
        if let Some(p) = &mut self.playback
            && p.segment != spoken
        {
            p.segment = spoken;
            if p.follow && !writing {
                p.glide = Glide::Wanted;
            }
        }
    }

    pub(super) fn poll_playback(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.playback else { return };
        if !p.playing {
            return;
        }
        if p.sound.playing() {
            p.position = p.sound.position();
        } else {
            // It has ended, or the system stopped it halfway.
            p.playing = false;
            if p.position > p.length - 1. {
                p.position = p.length;
            } else {
                p.sound.seek(p.position);
            }
            cx.notify();
        }
        let before = p.segment;
        self.follow_playback();
        let p = self.playback.as_mut().unwrap();
        let width = f32::from(p.track.get().size.width);
        let shown = (p.position as u64, (p.fraction() * width) as i32);
        if shown != p.shown || before != p.segment {
            p.shown = shown;
            cx.notify();
        }
    }

    /// Move the page a step towards the sentence that is being played, if it is
    /// not in good view already.
    pub(super) fn glide_to_spoken(&mut self, cx: &mut Context<Self>) {
        let Some((glide, Some(i))) = self.playback.as_ref().map(|p| (p.glide, p.segment)) else {
            return;
        };
        let (top, height) = (-self.scroll.offset().y, self.scroll.bounds().size.height);
        let next = match glide {
            Glide::No => return,
            Glide::Wanted => {
                let shown = |i: usize| !self.filter || !self.book.segments[i].marks.is_empty();
                let row = |i| self.row_heights.get(i, self.book.segments[i].text.len());
                let above: Option<Pixels> = (0..i)
                    .filter(|&i| shown(i))
                    .try_fold(px(0.), |sum, i| Some(sum + row(i)?));
                // The heights are known once the rows have been drawn.
                let (Some(above), Some(own)) = (above, row(i)) else {
                    return;
                };
                let start = TOP_SPACE + above;
                let in_view = start >= top + height * 0.05 && start + own <= top + height * 0.7;
                if in_view || !shown(i) {
                    Glide::No
                } else {
                    let end = self.scroll.max_offset().height;
                    Glide::To((start - height * 0.3).clamp(px(0.), end))
                }
            }
            Glide::To(goal) => {
                let gap = goal - top;
                self.scroll
                    .set_offset(point(px(0.), -(top + super::glide(gap, height))));
                if gap.abs() < px(2.) || gap.abs() > height {
                    Glide::No
                } else {
                    glide
                }
            }
        };
        self.playback.as_mut().unwrap().glide = next;
        cx.notify();
    }

    fn scrub(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.playback {
            let track = p.track.get();
            let at = (x - track.left()) / track.size.width.max(px(1.));
            p.scrub = Some(at.clamp(0., 1.));
            cx.notify();
        }
    }

    fn end_scrub(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.playback
            && let Some(at) = p.scrub.take()
        {
            p.seek(f64::from(at) * p.length);
            p.follow = true;
            self.follow_playback();
            cx.notify();
        }
    }

    /// The position as a line with a handle that can be dragged.
    fn track(&self, p: &Playback, cx: &mut Context<Self>) -> impl IntoElement {
        let at = relative(p.fraction());
        let bounds = p.track.clone();
        let held = p.scrub.is_some();
        let (moved, released) = (cx.weak_entity(), cx.weak_entity());
        div()
            .id("seek")
            .debug_selector(|| "seek".into())
            .group("seek")
            .relative()
            .flex_1()
            .min_w(px(40.))
            .h(px(20.))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(rgb(0xdce3e0))
                    .child(div().h_full().w(at).rounded_full().bg(rgb(ui::ACCENT))),
            )
            .child(
                div()
                    .absolute()
                    .top(px(5.))
                    .left(at)
                    .ml(px(-5.))
                    .size(px(10.))
                    .rounded_full()
                    .bg(rgb(ui::ACCENT))
                    .when(!held, |d| {
                        d.opacity(0.).group_hover("seek", |d| d.opacity(1.))
                    }),
            )
            .child(
                // The hand may leave the line while it drags, so listen everywhere.
                canvas(
                    move |b, _, _| bounds.set(b),
                    move |_, _, w, _| {
                        w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase.bubble() {
                                let _ = moved.update(cx, |s, cx| {
                                    if s.playback.as_ref().is_some_and(|p| p.scrub.is_some()) {
                                        s.scrub(e.position.x, cx);
                                    }
                                });
                            }
                        });
                        w.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase.bubble() {
                                let _ = released.update(cx, |s, cx| s.end_scrub(cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, _, cx| s.scrub(e.position.x, cx)),
            )
    }

    /// The time, the line and the speed, for the player and the list alike.
    pub(super) fn transport(&self, p: &Playback, narrow: bool, cx: &mut Context<Self>) -> Div {
        // In the times of the note, which stand beside the sentences.
        let time = |seconds: f64| stamp(p.base.unwrap_or(0) + seconds as u64);
        let now = time(f64::from(p.fraction()) * p.length);
        let label = |text: String| {
            div()
                .flex_none()
                .min_w(px(34.))
                .text_xs()
                .text_color(rgb(ui::MUTED))
                .child(text)
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_2()
            .child(label(now))
            .child(self.track(p, cx))
            .when(!narrow, |d| {
                let speed = self.speed;
                d.child(label(time(p.length))).child(
                    div()
                        .id("speed")
                        .debug_selector(|| "speed".into())
                        .flex_none()
                        .w(px(42.))
                        .py_1()
                        .rounded_md()
                        .text_xs()
                        .text_center()
                        .text_color(rgb(if speed == 1. { ui::MUTED } else { ui::ACCENT }))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(ui::HOVER)))
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new(t!("播放速度", "Speed"))
                                .build(w, cx)
                        })
                        .child(format!("{speed}×"))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.next_speed();
                            cx.notify();
                        })),
                )
            })
    }

    pub(super) fn play_button(&self, playing: bool) -> Stateful<Div> {
        let (icon, tip) = if playing {
            ("pause.svg", t!("暫停", "Pause"))
        } else {
            ("play.svg", t!("播放", "Play"))
        };
        ui::icon_button("play-pause", icon, tip)
    }

    /// The player at the foot of the transcript.
    pub(super) fn player(&self, width: Pixels, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.playback.as_ref()?;
        let narrow = width < NARROW;
        let bar = div()
            .debug_selector(|| "player".into())
            // Clicks on it are not for the text below.
            .occlude()
            .flex_1()
            .min_w_0()
            .max_w(px(460.))
            .h(px(40.))
            .px(px(6.))
            .flex()
            .items_center()
            .gap_1()
            .rounded_full()
            .border_1()
            .border_color(rgb(0xdce3e0))
            .bg(rgb(0xffffff))
            .shadow_md()
            .child(
                self.play_button(p.playing)
                    .debug_selector(|| "play-pause".into())
                    .rounded_full()
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_playback(cx))),
            )
            .child(self.transport(p, narrow, cx))
            .when(!p.follow && p.segment.is_some(), |d| {
                d.child(
                    ui::icon_button(
                        "locate",
                        "locate-fixed.svg",
                        t!("回到正在播放的句子", "Go to the sentence being played"),
                    )
                    .debug_selector(|| "locate".into())
                    .rounded_full()
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.filter = false;
                        if let Some(p) = &mut s.playback {
                            p.follow = true;
                            p.glide = Glide::Wanted;
                        }
                        cx.notify();
                    })),
                )
            })
            .child(
                ui::icon_button("player-close", "x.svg", t!("關閉播放", "Close player"))
                    .debug_selector(|| "player-close".into())
                    .rounded_full()
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.close_playback();
                        cx.notify();
                    })),
            );
        Some(
            div()
                .absolute()
                .left_0()
                .w(width)
                .px_3()
                .flex()
                .justify_center()
                .child(bar)
                .with_animation(
                    "player-in",
                    Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                    |d, t| d.opacity(t).bottom(px(6. + 10. * t)),
                )
                .into_any_element(),
        )
    }

    /// The time beside a sentence. Where there is a recording, it plays from here.
    pub(super) fn time_cell(
        &self,
        i: usize,
        at: Option<u64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cell = super::time_label(at);
        if at.and_then(|at| self.clip_at(at)).is_none() {
            return cell.into_any_element();
        }
        let current = self.playback.as_ref().is_some_and(|p| p.segment == Some(i));
        let tip = t!("從這句開始播放", "Play from here");
        cell.id(("time", i))
            .debug_selector(move || format!("time-{i}"))
            .relative()
            .cursor_pointer()
            .hover(|d| d.text_color(rgb(ui::ACCENT)))
            .when(current, |d| d.text_color(rgb(ui::ACCENT)))
            .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
            .child(
                ui::glyph("play.svg", ui::ACCENT)
                    .absolute()
                    .left(px(3.))
                    .top(px(14.))
                    .size(px(9.))
                    .when(!current, |d| {
                        d.opacity(0.).group_hover("sentence", |d| d.opacity(1.))
                    }),
            )
            .on_click(cx.listener(move |s, _, w, cx| s.play_segment(i, w, cx)))
            .into_any_element()
    }
}

fn cannot_play() -> String {
    t!(
        "無法播放，請檢查聲音輸出裝置。",
        "Could not play. Check the sound output."
    )
    .into()
}
