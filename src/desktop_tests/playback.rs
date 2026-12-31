// Playing a recording from a sentence, and following it down the page.
use super::{begin_transcription, click, flush, open_example};
use crate::{Desk, playback::sound::silent::wav};
use cue_notes::{Book, Segment, live::Event};
use gpui::{
    Entity, Modifiers, MouseButton, ScrollDelta, ScrollWheelEvent, TestAppContext,
    VisualTestContext, point, px, size,
};
use std::{fs, path::Path};

const FILE: &str = "Cue-20261230-140200-0.wav";

/// Forty sentences, five seconds apart, with a recording of all of them.
fn recorded<'a>(
    root: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<Desk>, &'a mut VisualTestContext) {
    let (desk, cx) = open_example(cx, root.join("current.json"));
    let dir = root.join("current.recordings");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(FILE), wav(200)).unwrap();
    desk.update(cx, |s, cx| {
        s.book = Book {
            elapsed: 200,
            segments: (0..40)
                .map(|i| Segment {
                    at: Some(i * 5),
                    text: format!("sentence {i}"),
                    marks: vec![],
                })
                .collect(),
            ..Default::default()
        };
        s.reset_canvases();
        s.follow = false;
        s.find_clips();
        cx.notify();
    });
    cx.simulate_resize(size(px(1080.), px(720.)));
    cx.run_until_parked();
    (desk, cx)
}

fn play_on(desk: &Entity<Desk>, cx: &mut VisualTestContext, at: f64) {
    desk.update(cx, |s, cx| {
        s.playback.as_ref().unwrap().sound().at.set(at);
        s.poll_playback(cx);
    });
    cx.run_until_parked();
}

fn spoken(desk: &Entity<Desk>, cx: &mut VisualTestContext) -> Option<usize> {
    desk.read_with(cx, |s, _| s.playback.as_ref().unwrap().segment)
}

#[gpui::test]
fn a_sentence_plays_from_its_time_and_the_page_follows(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (desk, cx) = recorded(root.path(), cx);
    // The place of this older recording was worked out from its length.
    desk.read_with(cx, |s, _| assert_eq!(s.book.recordings[0].at, 0));
    assert!(cx.debug_bounds("player").is_none());
    click(cx, "time-3");
    desk.read_with(cx, |s, _| {
        let p = s.playback.as_ref().unwrap();
        assert!(p.playing && p.sound().on.get());
        assert_eq!(p.sound().at.get(), 15.);
        assert_eq!(p.segment, Some(3));
        assert_eq!(s.scroll.offset().y, px(0.));
        assert!(s.drag.is_none());
    });
    assert!(cx.debug_bounds("player").is_some());

    play_on(&desk, cx, 20.2);
    assert_eq!(spoken(&desk, cx), Some(4));
    play_on(&desk, cx, 151.);
    assert_eq!(spoken(&desk, cx), Some(30));
    let row = cx.debug_bounds("segment-30").unwrap();
    assert!(row.top() > px(90.) && row.bottom() < px(500.), "{row:?}");
    assert!(cx.debug_bounds("locate").is_none());

    // Looking elsewhere stops the page from following, until asked again.
    cx.simulate_event(ScrollWheelEvent {
        position: row.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(2000.))),
        ..Default::default()
    });
    cx.run_until_parked();
    play_on(&desk, cx, 171.);
    assert_eq!(spoken(&desk, cx), Some(34));
    desk.read_with(cx, |s, _| assert_eq!(s.scroll.offset().y, px(0.)));
    click(cx, "locate");
    let row = cx.debug_bounds("segment-34").unwrap();
    assert!(row.bottom() < px(700.), "{row:?}");

    cx.simulate_keystrokes("space");
    desk.read_with(cx, |s, _| assert!(!s.playback.as_ref().unwrap().playing));
    cx.simulate_keystrokes("space");
    click(cx, "speed");
    desk.read_with(cx, |s, _| {
        let p = s.playback.as_ref().unwrap();
        assert!(p.playing && p.sound().speed.get() == 1.25);
    });
    // The end stays in view and does not jump back to the start.
    desk.update(cx, |s, cx| {
        let p = s.playback.as_ref().unwrap();
        p.sound().at.set(199.9);
        s.poll_playback(cx);
        let sound = s.playback.as_ref().unwrap().sound();
        sound.at.set(0.);
        sound.on.set(false);
        s.poll_playback(cx);
        let p = s.playback.as_ref().unwrap();
        assert!(!p.playing && p.segment == Some(39));
    });
    click(cx, "play-pause");
    desk.read_with(cx, |s, _| {
        let p = s.playback.as_ref().unwrap();
        assert!(p.playing && p.sound().at.get() == 0.);
    });
    click(cx, "player-close");
    desk.read_with(cx, |s, _| assert!(s.playback.is_none()));
}

#[gpui::test]
fn the_line_can_be_dragged_past_its_ends(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (desk, cx) = recorded(root.path(), cx);
    click(cx, "time-0");
    let track = cx.debug_bounds("seek").unwrap();
    let at = |desk: &Entity<Desk>, cx: &mut VisualTestContext| {
        desk.read_with(cx, |s, _| s.playback.as_ref().unwrap().sound().at.get())
    };
    cx.simulate_mouse_down(track.center(), MouseButton::Left, Modifiers::none());
    assert_eq!(at(&desk, cx), 0.);
    let away = point(track.left() - px(300.), track.top() - px(200.));
    cx.simulate_mouse_move(away, MouseButton::Left, Modifiers::none());
    let quarter = point(track.left() + track.size.width / 4., track.top() - px(200.));
    cx.simulate_mouse_move(quarter, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(quarter, MouseButton::Left, Modifiers::none());
    assert!((at(&desk, cx) - 50.).abs() < 1.);
    assert_eq!(spoken(&desk, cx), Some(10));
    desk.read_with(cx, |s, _| {
        assert!(s.book.segments.iter().all(|s| s.marks.is_empty()))
    });
    cx.simulate_click(track.center(), Modifiers::none());
    assert!((at(&desk, cx) - 100.).abs() < 1.);
}

#[gpui::test]
fn a_new_recording_is_tied_to_its_sentences_once_it_has_stopped(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (desk, cx) = recorded(root.path(), cx);
    click(cx, "time-0");
    desk.update(cx, |s, cx| {
        let path = root
            .path()
            .join("current.recordings/Cue-20261231-090000-1.wav");
        s.close_playback();
        s.recording = Some(path.clone());
        let _stop = begin_transcription(s);
        s.tx.send(Event::TurnStarted(4)).unwrap();
        s.tx.send(Event::Final("the new one".into())).unwrap();
        s.poll(cx);
        // Sound would get into the microphone.
        assert!(s.clip_at(15).is_none());
        fs::write(&path, wav(10)).unwrap();
        s.toggle(cx);
        s.tx.send(Event::RecordingSaved(path)).unwrap();
        s.tx.send(Event::End(None)).unwrap();
        s.poll(cx);
        assert!(s.clip_at(15).is_some());
        assert_eq!(s.book.segments[40].at, Some(204));
    });
    flush(&desk, cx);
    cx.run_until_parked();
    let saved = fs::read(root.path().join("current.json")).unwrap();
    let saved: Vec<_> = (Book::load(&saved).unwrap().recordings.iter())
        .map(|r| r.at)
        .collect();
    assert_eq!(saved, [0, 200]);
    desk.update(cx, |s, cx| {
        s.follow = true;
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "time-40");
    desk.read_with(cx, |s, _| {
        let p = s.playback.as_ref().unwrap();
        assert!(p.path.ends_with("Cue-20261231-090000-1.wav"));
        assert_eq!(p.sound().at.get(), 4.);
    });
}

#[gpui::test]
fn the_player_fits_a_narrow_column_and_leaves_with_it(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (desk, cx) = recorded(root.path(), cx);
    click(cx, "time-2");
    desk.update(cx, |s, _| s.leave_playback());
    for width in [440., 700., 1080.] {
        cx.simulate_resize(size(px(width), px(600.)));
        cx.run_until_parked();
        let player = cx.debug_bounds("player").unwrap();
        let close = cx.debug_bounds("player-close").unwrap();
        let track = cx.debug_bounds("seek").unwrap();
        assert!(player.left() >= px(0.) && player.right() <= px(width / 2.));
        assert!(close.right() <= player.right() && track.size.width >= px(40.));
        assert!(track.right() <= close.left(), "{width}");
    }
    click(cx, "fold-0");
    desk.read_with(cx, |s, _| assert!(!s.playback.as_ref().unwrap().playing));
}
