// The paths a first session, a failed session and a new meeting take through the app.
use super::{begin_transcription, click, launch_example, open_example};
use crate::credentials;
use cue_notes::{Book, live::Event};
use gpui::TestAppContext;
use std::fs;

#[gpui::test]
fn starting_without_a_key_leads_to_the_key_and_back_to_the_note(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("credentials/gemini.key");
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    desk.update(cx, |s, cx| {
        s.env_key = false;
        s.refresh_key();
        cx.notify();
    });
    click(cx, "live");
    desk.read_with(cx, |s, _| {
        assert!(s.settings.is_some(), "the key comes first");
        assert!(!s.busy, "no session starts without a key");
    });
    assert!(cx.debug_bounds("key-get").is_some());
    click(cx, "key-input");
    cx.simulate_keystrokes("t e s t k e y enter");
    assert_eq!(
        credentials::load(&key_path).unwrap().as_deref(),
        Some("testkey")
    );
    // Starting from here would open a real connection, so only its presence is checked.
    assert!(cx.debug_bounds("key-start").is_some());
    click(cx, "settings-back");
    desk.read_with(cx, |s, _| assert!(s.settings.is_none() && s.key_ready));
}

#[gpui::test]
fn an_empty_note_lists_the_first_steps_and_sets_its_language(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("current.json"));
    desk.update(cx, |s, _| s.env_key = false);
    click(cx, "new-note");
    desk.read_with(cx, |s, _| {
        assert!(s.book.segments.is_empty());
        assert!(!s.key_ready);
    });
    assert!(cx.debug_bounds("first-steps").is_some());
    click(cx, "first-language");
    cx.simulate_keystrokes("e n - U S");
    super::flush(&desk, cx);
    desk.read_with(cx, |s, _| {
        assert_eq!(s.book.language, "en-US");
        assert_eq!(s.library.load().unwrap().language, "en-US");
    });
    click(cx, "first-key");
    desk.read_with(cx, |s, _| assert!(s.settings.is_some()));
    cx.simulate_keystrokes("escape");
    click(cx, "first-import");
    assert!(cx.debug_bounds("pick-audio").is_some());
}

#[gpui::test]
fn stopping_waits_for_the_last_final_and_ignores_extra_presses(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    let mut stop = desk.update(cx, |s, cx| {
        let stop = begin_transcription(s);
        s.poll(cx);
        stop
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("live-status").is_some());
    click(cx, "live");
    assert_eq!(stop.try_recv(), Ok(()));
    desk.read_with(cx, |s, _| {
        assert_eq!(s.status_text(), "等待定稿");
        assert!(s.busy && s.stop.is_none());
    });
    // Pressing again while the last turn is finalized neither starts nor fails.
    click(cx, "live");
    desk.update(cx, |s, cx| {
        assert!(s.busy && s.stop.is_none() && s.settings.is_none());
        s.tx.send(Event::Final("最後一句".into())).unwrap();
        s.tx.send(Event::End(None)).unwrap();
        s.poll(cx);
        assert!(!s.busy && s.notice.is_none());
        assert_eq!(s.status_text(), "已停止");
        assert_eq!(s.book.segments.last().unwrap().text, "最後一句");
    });
}

#[gpui::test]
fn a_failed_session_explains_why_and_offers_the_settings_only_when_they_help(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    for (message, settings) in [
        ("Gemini 拒絕請求，請檢查金鑰、語言和配額", true),
        ("無法連線至 Gemini", false),
    ] {
        desk.update(cx, |s, cx| {
            let _stop = begin_transcription(s);
            s.poll(cx);
            s.tx.send(Event::End(Some(message.into()))).unwrap();
            s.poll(cx);
            assert_eq!(s.status_text(), "已中斷");
            let notice = s.notice.as_ref().unwrap();
            assert_eq!(
                (notice.message.as_str(), notice.settings),
                (message, settings)
            );
        });
        cx.run_until_parked();
        if settings {
            click(cx, "notice-settings");
            desk.read_with(cx, |s, _| assert!(s.settings.is_some()));
            click(cx, "settings-back");
        }
        click(cx, "notice-dismiss");
        desk.read_with(cx, |s, _| assert!(s.notice.is_none()));
    }
}

#[gpui::test]
fn new_note_is_one_click_and_waits_for_a_live_session(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("current.json");
    let (desk, cx) = open_example(cx, path.clone());
    let before = Book::load(&fs::read(&path).unwrap()).unwrap();
    let stop = desk.update(cx, |s, cx| {
        let stop = begin_transcription(s);
        s.poll(cx);
        stop
    });
    cx.run_until_parked();
    click(cx, "new-note");
    desk.read_with(cx, |s, _| assert_eq!(s.library.notes().len(), 1));
    drop(stop);
    desk.update(cx, |s, cx| {
        s.tx.send(Event::End(None)).unwrap();
        s.poll(cx);
    });
    cx.run_until_parked();
    click(cx, "new-note");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.library.notes().len(), 2);
        assert_eq!(s.library.current(), Some(s.library.notes()[0].id));
        assert!(s.library.name().ends_with("筆記"));
        assert!(s.book.segments.is_empty() && s.book.paper.is_empty());
        assert_eq!(s.book.language, before.language);
    });
    // The earlier note keeps everything, including the final segment saved on stop.
    let earlier = Book::load(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(earlier.segments, before.segments);
}

#[gpui::test]
fn exports_are_named_after_the_note_and_never_replace_a_file(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("practice.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    let original = fs::read(&path).unwrap();
    let exports = desk.update(cx, |s, _| {
        [
            s.export_to(dir.path()).unwrap(),
            s.export_to(dir.path()).unwrap(),
        ]
    });
    assert_eq!(fs::read(&path).unwrap(), original);
    let names: Vec<_> = exports
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["practice 2.md", "practice 3.md"]);
    let markdown = fs::read_to_string(&exports[0]).unwrap();
    assert!(markdown.starts_with("# practice\n\n"));
    // A file name with a space is a valid link only inside angle brackets.
    assert!(markdown.contains("![畫布](<practice 2-canvas.svg>)"));
    assert!(dir.path().join("practice 3-canvas.svg").exists());
}

#[test]
fn export_names_avoid_reserved_characters() {
    for (title, name) in [
        ("部門／週會", "部門／週會"),
        ("a/b:c*d?", "a-b-c-d-"),
        ("  .hidden.  ", "hidden"),
        ("...", "Cue"),
        ("", "Cue"),
    ] {
        assert_eq!(crate::export_name(title), name);
    }
}

#[gpui::test]
fn import_language_starts_from_the_open_note(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("current.json"));
    desk.update(cx, |s, cx| {
        s.book.language = "ja-JP".into();
        cx.notify();
    });
    click(cx, "import");
    assert!(cx.debug_bounds("import-language").is_some());
    let value = |cx: &mut gpui::VisualTestContext| {
        desk.read_with(cx, |s, cx| {
            s.file_import.language_value(cx).unwrap_or_default()
        })
    };
    assert_eq!(value(cx), "ja-JP");
    click(cx, "import-language");
    cx.simulate_keystrokes("cmd-a k o - K R");
    assert_eq!(value(cx), "ko-KR");
    desk.read_with(cx, |s, _| assert_eq!(s.book.language, "ja-JP"));
}

#[gpui::test]
fn every_launch_starts_in_the_library_and_a_blank_name_dates_the_note(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = launch_example(cx, dir.path().join("current.json"));
    desk.read_with(cx, |s, _| {
        assert!(s.manager.is_some(), "the note list comes first");
        assert!(!s.book.segments.is_empty(), "the last note waits behind it");
    });
    assert!(cx.debug_bounds("note-0").is_some());
    // Back to the last note, then into the list again for a new meeting.
    cx.simulate_keystrokes("escape");
    desk.read_with(cx, |s, _| assert!(s.manager.is_none()));
    click(cx, "library");
    click(cx, "library-new");
    cx.simulate_keystrokes("enter");
    desk.read_with(cx, |s, _| {
        assert!(s.manager.is_none(), "the new note opens at once");
        assert_eq!(s.library.notes().len(), 2);
        assert_eq!(s.library.current(), Some(s.library.notes()[0].id));
        assert!(s.library.name().ends_with("筆記"));
        assert!(s.book.segments.is_empty());
    });
}

#[gpui::test]
fn a_note_opened_by_path_skips_the_library(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = launch_example(cx, dir.path().join("practice.cue.json"));
    desk.read_with(cx, |s, _| {
        assert!(s.manager.is_none());
        assert!(!s.book.segments.is_empty());
    });
}
