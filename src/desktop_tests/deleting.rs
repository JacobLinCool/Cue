// Deleting notes and recordings from the library, and bringing them back.
use super::{click, open_example};
use crate::playback::sound::silent::wav;
use gpui::{TestAppContext, px, size};
use std::fs;
use uuid::Uuid;

#[gpui::test]
fn the_open_note_can_be_deleted_and_brought_back(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("current.json");
    let (desk, cx) = open_example(cx, path.clone());
    let original = desk.read_with(cx, |s, _| s.book.clone());
    // It is the only note, so an empty one takes its place.
    click(cx, "library");
    assert!(cx.debug_bounds("undo-bar").is_none());
    click(cx, "delete-0");
    assert!(cx.debug_bounds("undo-bar").is_some());
    desk.read_with(cx, |s, _| {
        assert!(!path.exists() && s.manager.is_some());
        assert_eq!(s.library.notes().len(), 1);
        assert_ne!(s.library.current(), Some(Uuid::nil()));
        assert!(s.book.segments.is_empty());
    });
    click(cx, "undelete");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.library.notes().len(), 1);
        assert_eq!(s.library.current(), Some(Uuid::nil()));
        assert!(s.book == original && path.exists());
        assert!(s.library.last_deleted().is_none());
    });

    // With another note, that one opens behind the library.
    click(cx, "library-new");
    cx.simulate_keystrokes("n e x t enter");
    click(cx, "library");
    click(cx, "delete-0");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.library.current(), Some(Uuid::nil()));
        assert!(s.book == original && s.manager.is_some());
    });
    cx.simulate_keystrokes("cmd-z");
    desk.read_with(cx, |s, _| assert_eq!(s.library.name(), "next"));
    click(cx, "delete-0");
    let stash = root.path().join("deleted");
    assert_eq!(fs::read_dir(&stash).unwrap().count(), 1);
    // Leaving the library ends the way back.
    cx.simulate_keystrokes("escape");
    desk.read_with(cx, |s, _| assert!(s.library.last_deleted().is_none()));
    assert_eq!(fs::read_dir(&stash).unwrap().count(), 0);
}

#[gpui::test]
fn recordings_play_in_the_list_and_can_be_deleted_one_by_one(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, root.path().join("current.json"));
    let dir = root.path().join("current.recordings");
    fs::create_dir(&dir).unwrap();
    for (name, length) in [
        ("Cue-20261230-140200-0.wav", 60),
        ("Cue-20261230-150200-1.wav", 30),
    ] {
        fs::write(dir.join(name), wav(length)).unwrap();
    }
    desk.update(cx, |s, _| {
        s.book.elapsed = 90;
        s.find_clips();
        assert_eq!(s.clips.len(), 2);
    });
    click(cx, "library");
    click(cx, "manager-recordings");
    for width in [480., 1080.] {
        cx.simulate_resize(size(px(width), px(600.)));
        cx.run_until_parked();
        let shown = cx.debug_bounds("delete-0").unwrap();
        assert!(shown.right() <= px(width));
    }
    click(cx, "play-0");
    assert!(cx.debug_bounds("seek").is_some());
    cx.simulate_keystrokes("space");
    desk.read_with(cx, |s, _| assert!(!s.playback.as_ref().unwrap().playing));
    click(cx, "play-0");
    // The newest comes first. Deleting it stops its sound.
    click(cx, "delete-0");
    desk.read_with(cx, |s, _| {
        assert!(s.playback.is_none());
        assert_eq!(s.manager.as_ref().unwrap().recordings.len(), 1);
        // The other one keeps its place, though the lengths no longer add up.
        assert_eq!(s.clips.len(), 1);
        assert_eq!(s.clips[0].at, 0);
    });
    click(cx, "undelete");
    desk.read_with(cx, |s, _| {
        let places: Vec<_> = s.clips.iter().map(|c| c.at).collect();
        assert_eq!(places, [0, 60]);
        assert_eq!(s.manager.as_ref().unwrap().recordings.len(), 2);
    });
    // Another page has nothing to stop the sound with.
    click(cx, "play-1");
    click(cx, "manager-notes");
    desk.read_with(cx, |s, _| assert!(!s.playback.as_ref().unwrap().playing));
}
