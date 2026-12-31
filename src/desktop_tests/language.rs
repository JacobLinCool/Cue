// The interface in English, and changing its language while Cue is open.
use super::{begin_transcription, click, open_example};
use crate::{Library, status::Status};
use cue_notes::{language::Language, live::Event};
use gpui::{TestAppContext, px, size};

#[gpui::test]
fn the_language_changes_at_once_and_is_remembered(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (desk, cx) = open_example(cx, root.join("talk.cue.json"));
    desk.read_with(cx, |s, _| {
        assert_eq!(s.status_text(), "就緒");
        assert_eq!(s.library.interface(), None);
    });
    let choose = |cx: &mut _, choice| {
        click(cx, "settings");
        click(cx, "settings-transcription");
        click(cx, choice);
        click(cx, "settings-back");
    };
    choose(cx, "interface-2");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.status_text(), "Ready");
        let again = Library::open(root.into(), None).unwrap();
        assert_eq!(again.interface(), Some(Language::English));
    });
    choose(cx, "interface-1");
    desk.read_with(cx, |s, _| assert_eq!(s.status_text(), "就緒"));
    choose(cx, "interface-0");
    desk.read_with(cx, |s, _| {
        assert_eq!(Language::current(), Language::of_system());
        let again = Library::open(root.into(), None).unwrap();
        assert_eq!(again.interface(), None);
        assert_eq!(s.library.interface(), None);
    });
}

#[gpui::test]
fn a_session_in_english_ends_with_a_way_to_the_settings(cx: &mut TestAppContext) {
    Language::English.apply();
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    // English labels are longer, and still leave room for the live button.
    cx.simulate_resize(size(px(760.), px(640.)));
    let _stop = desk.update(cx, |s, cx| {
        let stop = begin_transcription(s);
        s.poll(cx);
        assert_eq!(s.status_text(), "Transcribing");
        stop
    });
    cx.run_until_parked();
    let button = cx.debug_bounds("live").unwrap();
    assert!(button.right() < px(760.) && button.left() > px(0.));
    desk.update(cx, |s, cx| {
        let message = "Gemini refused the request. Check the API key, the language and the quota";
        s.tx.send(Event::End(Some(message.into()))).unwrap();
        s.poll(cx);
        assert_eq!(s.status, Status::Interrupted);
        assert_eq!(s.status_text(), "Interrupted");
    });
    cx.run_until_parked();
    click(cx, "notice-settings");
    desk.read_with(cx, |s, _| assert!(s.settings.is_some()));
}
