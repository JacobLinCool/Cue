use super::{begin_transcription, click, open_example};
use crate::Library;
use cue_notes::{Book, live::Event};
use gpui::{Modifiers, TestAppContext, px, size};
use std::fs;
use uuid::Uuid;

#[gpui::test]
fn switching_keeps_notebooks_independent_and_restores_last_opened(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("current.json");
    let (desk, cx) = open_example(cx, path.clone());
    cx.simulate_resize(size(px(1080.), px(720.)));
    cx.run_until_parked();
    let first = fs::read(&path).unwrap();
    click(cx, "library");
    click(cx, "library-new");
    cx.simulate_keystrokes("m e e t i n g enter");
    let id = desk.read_with(cx, |s, _| {
        assert!(s.manager.is_none());
        assert!(s.book.paper.is_empty() && s.book.segments.is_empty());
        assert_eq!(s.library.name(), "meeting");
        s.library.current().unwrap()
    });
    click(cx, "write");
    cx.simulate_keystrokes("n o t e escape");
    super::flush(&desk, cx);
    assert_eq!(fs::read(&path).unwrap(), first);
    let reopened = Library::open(dir.path().into(), None).unwrap();
    assert_eq!(reopened.current(), Some(id));
    assert_eq!(reopened.load().unwrap().paper.blocks[0].text, "note");
    click(cx, "library");
    click(cx, "rename-0");
    cx.simulate_keystrokes("cmd-a t e a m enter");
    click(cx, "note-1");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.library.current(), Some(Uuid::nil()));
        assert_eq!(s.book.paper.blocks.len(), 4);
        assert!(!s.history().can_undo());
        assert!(s.selection.is_none() && s.editor.is_none());
    });
    click(cx, "library");
    click(cx, "archive-0");
    desk.read_with(cx, |s, _| assert!(s.library.notes()[0].archived));
    click(cx, "manager-archive");
    click(cx, "archive-0");
    click(cx, "manager-notes");
    click(cx, "note-search");
    cx.simulate_keystrokes("t e a m");
    click(cx, "note-0");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.library.name(), "team");
        assert_eq!(s.book.paper.blocks[0].text, "note");
    });
}

#[gpui::test]
fn recording_preference_persists_but_never_leaks_into_exports(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("current.json"));
    desk.read_with(cx, |s, _| {
        assert!(!s.library.save_recording());
        assert!(s.library.new_recording().unwrap().is_none());
        assert!(!s.library.recordings().exists());
    });
    click(cx, "settings");
    click(cx, "settings-transcription");
    click(cx, "save-recording");
    click(cx, "settings-back");
    let library = Library::open(dir.path().into(), None).unwrap();
    assert!(library.save_recording());
    let wav = library.new_recording().unwrap().unwrap();
    fs::write(&wav, b"synthetic-test").unwrap();
    assert_ne!(library.new_recording().unwrap().unwrap(), wav);
    click(cx, "library");
    click(cx, "manager-recordings");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.manager.as_ref().unwrap().recordings, [wav])
    });
    assert!(cx.debug_bounds("play-0").is_some());
    click(cx, "transcribe-0");
    assert!(cx.debug_bounds("start-import").is_some());
    desk.read_with(cx, |s, _| assert_eq!(s.file_import.progress(), None));
    cx.simulate_keystrokes("escape");
    let export = desk.update(cx, |s, _| s.export_to(&dir.path().join("exports")).unwrap());
    let bytes = fs::read(export.with_extension("cue.json")).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains("recording") && !text.contains(".wav"));
    assert_eq!(Book::load(text.as_bytes()).unwrap().segments.len(), 4);
    click(cx, "settings");
    click(cx, "settings-transcription");
    click(cx, "save-recording");
    assert!(
        !Library::open(dir.path().into(), None)
            .unwrap()
            .save_recording()
    );
}

#[gpui::test]
fn library_cannot_steal_pending_transcript_or_clear_an_open_external_file(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("outside.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    let stop = desk.update(cx, |s, cx| {
        let stop = begin_transcription(s);
        s.poll(cx);
        stop
    });
    click(cx, "library");
    click(cx, "note-0");
    desk.read_with(cx, |s, _| assert!(s.library.current().is_none() && s.busy));
    click(cx, "manager-stop");
    drop(stop);
    click(cx, "note-0");
    desk.update(cx, |s, cx| {
        assert!(s.library.current().is_none() && s.busy);
        s.tx.send(Event::Final("last words".into())).unwrap();
        s.tx.send(Event::End(Some("done".into()))).unwrap();
        s.poll(cx);
    });
    cx.run_until_parked();
    super::flush(&desk, cx);
    click(cx, "note-0");
    desk.read_with(cx, |s, _| {
        assert!(s.book.segments.is_empty() && s.library.current().is_some())
    });
    assert_eq!(
        Book::load(&fs::read(path).unwrap())
            .unwrap()
            .segments
            .last()
            .unwrap()
            .text,
        "last words"
    );
}

#[gpui::test]
fn import_and_library_navigation_fit_narrow_and_regular_windows(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("current.json"));
    for (width, live) in [
        (540., false),
        (540., true),
        (900., true),
        (925., false),
        (1000., true),
        (1080., true),
    ] {
        // A live session adds its state beside the live button.
        let _stop = desk.update(cx, |s, cx| {
            let stop = live.then(|| super::begin_transcription(s));
            s.poll(cx);
            stop
        });
        cx.simulate_resize(size(px(width), px(720.)));
        cx.run_until_parked();
        let mut controls = vec![];
        let ids: &[&str] = if live {
            &[
                "library",
                "new-note",
                "import",
                "settings",
                "export",
                "live-status",
                "live",
            ]
        } else {
            &[
                "library", "new-note", "import", "settings", "export", "live",
            ]
        };
        for &id in ids {
            let bounds = cx.debug_bounds(id).unwrap();
            assert!(
                bounds.left() >= px(0.)
                    && bounds.right() <= px(width)
                    && bounds.size.width >= px(28.),
                "{id} at {width}: {bounds:?}"
            );
            assert!(
                controls.iter().all(|other| !bounds.intersects(other)),
                "overlap {id} at {width}"
            );
            controls.push(bounds);
        }
        if live {
            desk.update(cx, |s, cx| {
                s.toggle(cx);
                s.tx.send(Event::End(None)).unwrap();
                s.poll(cx);
            });
            cx.run_until_parked();
        }
        click(cx, "import");
        assert!(cx.debug_bounds("pick-audio").is_some());
        click(cx, "manager-notes");
        click(cx, "library-new");
        cx.simulate_keystrokes("escape escape");
        desk.read_with(cx, |s, _| {
            assert!(s.manager.is_none() && s.library.notes().len() == 1)
        });
        let label = super::audio_label(&desk, cx);
        cx.simulate_click(label, Modifiers::none());
        cx.simulate_keystrokes("escape");
    }
}
