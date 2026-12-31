// Which models are asked for each kind of work, and how people change that.
use super::{begin_transcription, click, open_example};
use crate::{Desk, composer::PAUSE, credentials, models::Work};
use cue_notes::{
    assist::{Assistant, Job, Tool},
    import,
    live::Transcriber,
    local::{CHOOSER, Package, SPEECH, WRITER},
};
use gpui::{TestAppContext, px, size};
use std::{fs, path::Path};

/// Files of the right size, which is all that is looked at before a model runs.
fn install(package: &Package, root: &Path, files: &[(&str, u64)]) {
    let dir = package.folder(root);
    fs::create_dir_all(&dir).unwrap();
    for (name, size) in files {
        fs::File::create(dir.join(name))
            .unwrap()
            .set_len(*size)
            .unwrap();
    }
    let runtime = root.join("models/llama-b13805");
    fs::create_dir_all(&runtime).unwrap();
    fs::write(runtime.join("llama-server"), "").unwrap();
    assert!(package.installed(root));
}

fn kinds(s: &Desk) -> Vec<&'static str> {
    let kind = |t| match t {
        Transcriber::Gemini(_) => "gemini",
        Transcriber::Service(..) => "service",
        Transcriber::Local(_) => "local",
    };
    s.transcribers(Some("testkey".into()))
        .into_iter()
        .map(kind)
        .collect()
}

#[gpui::test]
fn a_local_model_can_come_first_or_replace_the_cloud(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    install(&CHOOSER, root, &[("d1-2B-Q4_K_M.gguf", 1_099_636_928)]);
    install(&WRITER, root, &[("Qwen3.5-4B-Q4_K_M.gguf", 2_740_937_888)]);
    let (desk, cx) = open_example(cx, root.join("talk.cue.json"));
    cx.simulate_resize(size(px(1080.), px(1600.)));
    let (gemini, writer, chooser) = (
        Tool::Gemini("testkey".into()),
        Tool::Local(&WRITER, root.into()),
        Tool::Local(&CHOOSER, root.into()),
    );
    let mut jobs = desk.update(cx, |s, _| {
        credentials::save(&s.key_path, "testkey").unwrap();
        let (assistant, jobs) = Assistant::channel();
        s.assistant = assistant;
        assert_eq!(s.tools(Work::Write), [gemini.clone(), writer.clone()]);
        assert_eq!(s.tools(Work::Place), [gemini.clone(), chooser.clone()]);
        jobs
    });
    click(cx, "settings");
    click(cx, "settings-models");
    click(cx, "write-up-1");
    click(cx, "place-on-0");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.tools(Work::Write), [writer.clone(), gemini.clone()]);
        assert_eq!(s.tools(Work::Place), std::slice::from_ref(&chooser));
        let again = crate::Library::open(root.into(), None).unwrap();
        assert_eq!(again.order(Work::Write), s.choices(Work::Write));
    });
    click(cx, "settings-back");
    let _stop = desk.update(cx, |s, cx| {
        let stop = begin_transcription(s);
        s.poll(cx);
        stop
    });
    cx.run_until_parked();
    // Loaded at the first letter, so that they are ready at the pause.
    click(cx, "composer-input-0");
    cx.simulate_keystrokes("w h y");
    let Ok(Job::Warm(tools)) = jobs.try_recv() else {
        panic!("nothing was loaded")
    };
    assert_eq!(tools, [writer, chooser.clone()]);
    assert!(jobs.try_recv().is_err(), "once is enough");
    cx.executor().advance_clock(PAUSE);
    cx.run_until_parked();
    let Ok(Job::Suggest { finder, .. }) = jobs.try_recv() else {
        panic!("no suggestions asked for")
    };
    assert_eq!(finder, Some(chooser));
}

#[gpui::test]
fn what_is_turned_off_receives_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    install(
        &SPEECH,
        root,
        &[
            ("tokens.txt", 58_806),
            ("encoder-epoch-99-avg-1.int8.onnx", 161_744_450),
            ("decoder-epoch-99-avg-1.onnx", 11_309_084),
            ("joiner-epoch-99-avg-1.int8.onnx", 2_581_422),
        ],
    );
    let (desk, cx) = open_example(cx, root.join("talk.cue.json"));
    cx.simulate_resize(size(px(1080.), px(1600.)));
    desk.update(cx, |s, _| {
        credentials::save(&s.key_path, "testkey").unwrap();
        assert_eq!(kinds(s), ["gemini", "local"]);
        assert!(!s.imports_locally());
        assert_eq!(s.import_engines(Some("testkey".into())).len(), 2);
    });
    click(cx, "settings");
    click(cx, "settings-models");
    click(cx, "transcribe-up-1");
    desk.read_with(cx, |s, _| {
        assert_eq!(kinds(s), ["local", "gemini"]);
        assert!(s.imports_locally());
        // A file meant for this computer is not sent when that fails.
        let engines = s.import_engines(Some("testkey".into()));
        assert!(matches!(engines[..], [import::Engine::Local(_)]));
    });
    click(cx, "transcribe-on-1");
    for i in ["write-on-0", "place-on-0"] {
        click(cx, i);
    }
    desk.read_with(cx, |s, _| {
        assert_eq!(kinds(s), ["local"]);
        assert!(s.tools(Work::Write).is_empty() && s.tools(Work::Place).is_empty());
        assert!(s.key_ready);
    });
    click(cx, "transcribe-on-0");
    desk.read_with(cx, |s, _| assert!(!s.key_ready && !s.can_transcribe()));
}

#[gpui::test]
fn a_model_is_removed_after_a_second_click_and_the_page_fits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    install(&CHOOSER, root, &[("d1-2B-Q4_K_M.gguf", 1_099_636_928)]);
    let (desk, cx) = open_example(cx, root.join("talk.cue.json"));
    desk.update(cx, |s, _| s.env_key = false);
    cx.simulate_resize(size(px(1080.), px(1600.)));
    click(cx, "settings");
    click(cx, "settings-models");
    click(cx, "place-act-1");
    click(cx, "model-keep");
    assert!(CHOOSER.installed(root));
    click(cx, "place-act-1");
    click(cx, "model-confirm");
    assert!(!CHOOSER.installed(root));
    cx.simulate_resize(size(px(440.), px(1800.)));
    cx.run_until_parked();
    for id in ["transcribe-on-0", "write-on-3", "place-up-2"] {
        let bounds = cx.debug_bounds(id).unwrap();
        assert!(
            bounds.left() >= px(0.) && bounds.right() <= px(440.),
            "{id}"
        );
    }
    // Gemini has no key, so its row leads to where one is entered.
    click(cx, "place-act-0");
    assert!(cx.debug_bounds("key-input").is_some());
}
