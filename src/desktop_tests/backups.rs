// Backup transcribers in the settings, and what the workspace says when one of
// them, or nothing at all, is transcribing.
use super::{begin_transcription, click, open_example};
use crate::credentials;
use cue_notes::live::{Engine, Event, Transcriber};
use gpui::{TestAppContext, px, size};

#[gpui::test]
fn backup_services_are_added_ordered_and_removed_with_their_keys(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    cx.simulate_resize(size(px(1080.), px(1400.)));
    click(cx, "settings");
    click(cx, "service-add");
    // Without a key a known service cannot work, so it is not stored.
    click(cx, "service-save");
    desk.read_with(cx, |s, _| assert!(s.library.services().is_empty()));
    click(cx, "service-key");
    cx.simulate_keystrokes("o n e enter");
    click(cx, "service-add");
    click(cx, "preset-1");
    click(cx, "service-key");
    cx.simulate_keystrokes("t w o enter");
    let names = |s: &crate::Desk| -> Vec<(String, String)> {
        let all = s.transcribers(None).into_iter();
        all.map(|t| match t {
            Transcriber::Service(service, key) => (service.name, key),
            _ => panic!("only services"),
        })
        .collect()
    };
    let pair = |name: &str, key: &str| (name.to_owned(), key.to_owned());
    desk.read_with(cx, |s, _| {
        assert_eq!(names(s), [pair("OpenAI", "one"), pair("Groq", "two")]);
    });
    let catalog = std::fs::read_to_string(dir.path().join("library.json")).unwrap();
    assert!(catalog.contains("Groq") && !catalog.contains("\"two\""));

    // Below Gemini, which has no key here.
    click(cx, "settings-models");
    click(cx, "transcribe-up-2");
    desk.read_with(cx, |s, _| {
        assert_eq!(names(s), [pair("Groq", "two"), pair("OpenAI", "one")]);
    });
    click(cx, "settings-gemini");
    click(cx, "service-remove-1");
    click(cx, "service-keep-1");
    click(cx, "service-remove-1");
    click(cx, "service-confirm-1");
    desk.read_with(cx, |s, _| assert_eq!(names(s), [pair("OpenAI", "one")]));
    let keys = std::fs::read_dir(dir.path().join("credentials")).unwrap();
    assert_eq!(keys.count(), 1, "the key goes with its service");
}

#[gpui::test]
fn a_custom_service_must_be_encrypted_and_needs_no_key(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    cx.simulate_resize(size(px(1080.), px(1400.)));
    click(cx, "settings");
    click(cx, "service-add");
    click(cx, "preset-2");
    for (field, text) in [
        ("service-name", "home"),
        ("service-url", "http://example.com/v1"),
        ("service-model", "whisper"),
    ] {
        click(cx, field);
        cx.simulate_input(text);
    }
    click(cx, "service-save");
    desk.read_with(cx, |s, _| assert!(s.library.services().is_empty()));
    click(cx, "service-url");
    cx.simulate_keystrokes("secondary-a");
    cx.simulate_input("http://localhost:8000/v1");
    click(cx, "service-save");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.library.services().len(), 1);
        assert!(s.key_ready, "a backup alone is enough to start");
    });
    assert!(credentials::load(&dir.path().join("credentials/gemini.key")).is_ok());
}

#[gpui::test]
fn the_status_names_the_stand_in_and_the_recording(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    desk.update(cx, |s, cx| {
        let _stop = begin_transcription(s);
        s.recording = Some(dir.path().join("a.wav"));
        s.tx.send(Event::Connecting).unwrap();
        s.poll(cx);
        assert_eq!(s.status_text(), "連線中");
        assert!(s.clock.is_some(), "the clock and the recording already run");
        s.tx.send(Event::Using(Engine::Local)).unwrap();
        s.poll(cx);
        assert_eq!(s.status_text(), "轉錄中");
        s.tx.send(Event::RecordingDelayed("retry".into())).unwrap();
        s.tx.send(Event::Refused("no".into())).unwrap();
        s.tx.send(Event::Using(Engine::Nothing)).unwrap();
        s.poll(cx);
        assert_eq!(s.status_text(), "僅錄音");
        assert!(s.busy && s.clock.is_some() && s.recording.is_some());
        assert_eq!(s.recording_error.as_deref(), Some("retry"));
        assert!(s.notice.as_ref().unwrap().settings);
    });
    cx.run_until_parked();
    click(cx, "notice-dismiss");
    desk.read_with(cx, |s, _| assert!(s.notice.is_none() && s.busy));
}

#[gpui::test]
fn sources_and_recording_toggle_with_one_click(cx: &mut TestAppContext) {
    use cue_notes::audio::Source;
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    for width in [1080., 540., 440.] {
        cx.simulate_resize(size(px(width), px(720.)));
        click(cx, "system");
        desk.read_with(cx, |s, _| assert_eq!(s.source, Source::Both));
        click(cx, "record");
        desk.read_with(cx, |s, _| assert!(s.library.save_recording()));
        click(cx, "record");
        click(cx, "system");
        desk.read_with(cx, |s, _| {
            assert_eq!(s.source, Source::Mic);
            assert!(!s.library.save_recording());
        });
        for id in [
            "library", "new-note", "import", "export", "settings", "live",
        ] {
            let bounds = cx.debug_bounds(id).unwrap();
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= px(width),
                "{id}"
            );
        }
    }
}

#[gpui::test]
fn a_shortcut_finds_a_note_by_name(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("current.json"));
    click(cx, "new-note");
    let first = desk.read_with(cx, |s, _| {
        s.library
            .notes()
            .iter()
            .find(|n| n.title == "我的筆記")
            .unwrap()
            .id
    });
    cx.simulate_keystrokes("secondary-k");
    cx.simulate_input("我的");
    cx.simulate_keystrokes("enter");
    desk.read_with(cx, |s, _| {
        assert!(s.manager.is_none());
        assert_eq!(s.library.current(), Some(first));
    });
}
