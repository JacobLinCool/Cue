// Copying the path of a note's folder, also while transcribing.
use super::{begin_transcription, click, open_example};
use cue_notes::{language::Language, live::Event};
use gpui::{TestAppContext, px, size};
use std::{fs, path::PathBuf};

#[gpui::test]
fn the_copied_folder_has_what_was_said_so_far(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, root.path().join("current.json"));
    let _stop = desk.update(cx, |s, cx| {
        s.library.publish_to(root.path().join("Cue"));
        let stop = begin_transcription(s);
        s.tx.send(Event::Final("just said".into())).unwrap();
        s.poll(cx);
        stop
    });
    cx.run_until_parked();
    let copied = |cx: &mut gpui::VisualTestContext| {
        let text = cx.read_from_clipboard().unwrap().text().unwrap();
        fs::read_to_string(PathBuf::from(text).join("transcript.txt")).unwrap()
    };
    click(cx, "copy-folder");
    assert!(copied(cx).contains("just said"));
    desk.update(cx, |s, cx| {
        s.tx.send(Event::Final("and this".into())).unwrap();
        s.poll(cx);
        s.library.flush_folders();
    });
    // The same path stays good as the talk goes on.
    assert!(copied(cx).contains("and this"));
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
    click(cx, "library");
    click(cx, "copy-path-0");
    assert!(copied(cx).contains("and this"));
}

#[gpui::test]
fn a_note_opened_from_a_file_offers_no_folder(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, root.path().join("talk.cue.json"));
    desk.update(cx, |s, _| {
        s.library.publish_to(root.path().join("Cue"));
        s.save();
    });
    assert!(cx.debug_bounds("copy-folder").is_none());
}

#[gpui::test]
fn the_toolbar_has_room_for_the_folder_button(cx: &mut TestAppContext) {
    Language::English.apply();
    let root = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, root.path().join("current.json"));
    let _stop = desk.update(cx, |s, cx| {
        let stop = begin_transcription(s);
        s.poll(cx);
        stop
    });
    // The header has one row from 720 on, and two below that.
    for width in [480., 719., 720., 1080.] {
        cx.simulate_resize(size(px(width), px(640.)));
        cx.run_until_parked();
        let at = |cx: &mut gpui::VisualTestContext, id| cx.debug_bounds(id).unwrap();
        let folder = at(cx, "copy-folder");
        assert_eq!(folder.size.width, px(28.));
        assert!(at(cx, "new-note").right() <= at(cx, "import").left());
        assert!(at(cx, "import").right() <= folder.left());
        assert!(folder.right() <= at(cx, "export").left());
        assert!(at(cx, "settings").right() <= px(width), "{width}");
    }
}
