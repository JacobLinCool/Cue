use super::Library;
use cue_notes::{Book, Segment, image_note::ImageNote, paper::Block};
use serde_json::{Value, json};
use std::{fs, io::Cursor};
use tempfile::{TempDir, tempdir};
use uuid::Uuid;

fn open(dir: &TempDir) -> Library {
    Library::open(dir.path().into(), None).unwrap()
}

fn sample(text: &str) -> Book {
    let mut book = Book {
        language: "zh-TW".into(),
        elapsed: 42,
        segments: vec![Segment {
            at: Some(12),
            text: text.into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    book.paper
        .blocks
        .push(Block::new([10., 18.], format!("筆記 {text}")));
    book
}

#[test]
fn first_open_preserves_the_existing_note_and_switches_survive_restart() {
    let dir = tempdir().unwrap();
    let primary = dir.path().join("current.json");
    let original = serde_json::to_vec_pretty(&sample("原稿")).unwrap();
    fs::write(&primary, &original).unwrap();
    let mut lib = open(&dir);
    let first = lib.current().unwrap();
    assert_eq!(lib.active_path(), primary);
    assert_eq!(fs::read(&primary).unwrap(), original);
    assert_eq!(lib.load().unwrap(), sample("原稿"));

    let second = lib.create("  討論  ", &sample("第二份"), true).unwrap();
    assert_eq!(lib.name(), "討論");
    assert_eq!(lib.current(), Some(second));
    assert_ne!(lib.active_path(), primary);
    let second_path = lib.active_path();
    lib.rename(second, "部門／週會").unwrap();
    assert_eq!(lib.active_path(), second_path);
    let imported = lib.create("匯入", &sample("離線內容"), false).unwrap();
    assert_eq!(lib.current(), Some(second));

    let mut reopened = open(&dir);
    assert_eq!(reopened.name(), "部門／週會");
    assert_eq!(reopened.load().unwrap(), sample("第二份"));
    assert_eq!(reopened.switch(imported).unwrap(), sample("離線內容"));
    assert_eq!(reopened.switch(first).unwrap(), sample("原稿"));
    assert_eq!(open(&dir).active_path(), primary);
    assert_eq!(fs::read(&primary).unwrap(), original);
}

#[test]
fn title_limits_count_characters_and_invalid_mutations_do_not_touch_the_index() {
    let dir = tempdir().unwrap();
    let mut lib = open(&dir);
    let id = lib.current().unwrap();
    let limit = "會".repeat(120);
    lib.rename(id, &limit).unwrap();
    let index = dir.path().join("library.json");
    let original = fs::read(&index).unwrap();
    for invalid in ["  ", "含\n換行", "中\t間", &"會".repeat(121)] {
        assert!(lib.create(invalid, &Book::default(), true).is_err());
        assert!(lib.rename(id, invalid).is_err());
    }
    let unknown = Uuid::new_v4();
    assert!(lib.rename(unknown, "不存在").is_err());
    assert!(lib.archive(unknown, true).is_err());
    assert_eq!(lib.name(), limit);
    assert_eq!(lib.notes().len(), 1);
    assert_eq!(fs::read(&index).unwrap(), original);
}

#[test]
fn malformed_or_inconsistent_index_is_rejected_without_silent_reset() {
    let dir = tempdir().unwrap();
    open(&dir);
    let index = dir.path().join("library.json");
    let valid: Value = serde_json::from_slice(&fs::read(&index).unwrap()).unwrap();
    let mut invalid = Vec::new();
    for (pointer, replacement) in [
        ("/notes", json!([])),
        ("/notes", json!([valid["notes"][0], valid["notes"][0]])),
        ("/notes/0/title", json!("  ")),
        ("/notes/0/archived", json!(true)),
        ("/active", json!(Uuid::new_v4())),
        ("/save_recording", json!("false")),
    ] {
        let mut catalog = valid.clone();
        *catalog.pointer_mut(pointer).unwrap() = replacement;
        invalid.push(serde_json::to_vec(&catalog).unwrap());
    }
    invalid.push(b"{invalid".to_vec());
    for bytes in invalid {
        fs::write(&index, &bytes).unwrap();
        assert!(Library::open(dir.path().into(), None).is_err());
        assert_eq!(fs::read(&index).unwrap(), bytes);
    }
}

#[test]
fn archive_is_reversible_and_cannot_hide_the_current_note() {
    let dir = tempdir().unwrap();
    let mut lib = open(&dir);
    let first = lib.current().unwrap();
    assert!(lib.archive(first, true).is_err());
    let other = lib.create("封存測試", &sample("保留"), false).unwrap();
    let path = lib.path(other);
    let bytes = fs::read(&path).unwrap();
    lib.archive(other, true).unwrap();
    let mut reopened = open(&dir);
    assert!(reopened.notes().iter().any(|n| n.id == other && n.archived));
    assert!(reopened.switch(other).is_err());
    assert_eq!(reopened.current(), Some(first));
    reopened.archive(other, false).unwrap();
    assert_eq!(open(&dir).switch(other).unwrap(), sample("保留"));
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn recording_opt_in_is_persistent_and_files_are_scoped_to_the_note() {
    let dir = tempdir().unwrap();
    let mut lib = open(&dir);
    assert!(!lib.save_recording());
    assert!(lib.new_recording().unwrap().is_none());
    assert!(!lib.recordings().exists());
    lib.set_save_recording(true).unwrap();
    let mut lib = open(&dir);
    let first = lib.new_recording().unwrap().unwrap();
    assert_eq!(first.parent().unwrap(), lib.recordings());
    assert_eq!(first.extension().unwrap(), "wav");
    assert!(!first.exists());
    fs::write(&first, b"retained").unwrap();
    assert_ne!(lib.new_recording().unwrap().unwrap(), first);
    lib.create("另一份", &Book::default(), true).unwrap();
    let second = lib.new_recording().unwrap().unwrap();
    assert_ne!(first.parent(), second.parent());
    lib.set_save_recording(false).unwrap();
    assert!(open(&dir).new_recording().unwrap().is_none());
    assert_eq!(fs::read(first).unwrap(), b"retained");
}

#[test]
fn missing_or_corrupt_switch_target_never_becomes_the_autosave_destination() {
    let dir = tempdir().unwrap();
    let mut lib = open(&dir);
    let first = lib.current().unwrap();
    let id = lib.create("待開啟", &sample("原始"), false).unwrap();
    let path = lib.path(id);
    fs::rename(&path, dir.path().join("backup.json")).unwrap();
    assert!(lib.switch(id).is_err());
    assert_eq!(lib.current(), Some(first));
    fs::write(&path, b"{bad note").unwrap();
    assert!(lib.switch(id).is_err());
    assert!(lib.switch(Uuid::new_v4()).is_err());
    lib.save(&sample("下一次自動儲存")).unwrap();
    let reopened = open(&dir);
    assert_eq!(reopened.current(), Some(first));
    assert_eq!(reopened.load().unwrap(), sample("下一次自動儲存"));
    assert_eq!(fs::read(path).unwrap(), b"{bad note");
}

#[test]
fn a_failed_catalog_replacement_keeps_the_previous_selection_and_preferences() {
    let dir = tempdir().unwrap();
    let mut lib = open(&dir);
    let original = lib.current();
    let id = lib.create("目標", &sample("保持原樣"), false).unwrap();
    let index = dir.path().join("library.json");
    let backup = dir.path().join("backup.json");
    // Force atomic persist to fail without relying on platform permission bits.
    fs::rename(&index, &backup).unwrap();
    fs::create_dir(&index).unwrap();
    assert!(lib.switch(id).is_err());
    assert!(lib.set_save_recording(true).is_err());
    assert_eq!(lib.current(), original);
    assert!(!lib.save_recording());
    lib.save(&sample("新內容")).unwrap();
    fs::rename(&index, dir.path().join("blocked")).unwrap();
    fs::rename(backup, index).unwrap();
    let mut reopened = open(&dir);
    assert_eq!(reopened.load().unwrap(), sample("新內容"));
    assert_eq!(reopened.switch(id).unwrap(), sample("保持原樣"));
}

#[test]
fn a_failed_attachment_write_preserves_the_last_readable_note() {
    let dir = tempdir().unwrap();
    let lib = open(&dir);
    lib.save(&sample("原文")).unwrap();
    let path = lib.active_path();
    let previous = fs::read(&path).unwrap();
    fs::write(path.with_extension("images"), b"occupied").unwrap();
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(2, 3)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut replacement = sample("新文字與截圖");
    replacement
        .paper
        .images
        .push(ImageNote::from_clipboard(png.into_inner(), 1., 500.).unwrap());
    assert!(lib.save(&replacement).is_err());
    assert_eq!(fs::read(path).unwrap(), previous);
    assert_eq!(open(&dir).load().unwrap(), sample("原文"));
}

#[test]
fn an_external_file_and_background_import_leave_the_default_launch_note_alone() {
    let dir = tempdir().unwrap();
    let mut lib = open(&dir);
    let id = lib.create("預設", &sample("留在筆記庫"), true).unwrap();
    let external = dir.path().join("external.cue.json");
    fs::write(&external, serde_json::to_vec(&sample("外部")).unwrap()).unwrap();
    let mut separate = Library::open(dir.path().into(), Some(external.clone())).unwrap();
    assert_eq!(separate.current(), None);
    assert_eq!(separate.name(), "external.cue.json");
    assert_eq!(separate.load().unwrap(), sample("外部"));
    separate.create("匯入", &sample("背景匯入"), false).unwrap();
    separate.save(&sample("更新外部")).unwrap();
    assert_eq!(
        Book::load(&fs::read(external).unwrap()).unwrap(),
        sample("更新外部")
    );
    assert_eq!(open(&dir).current(), Some(id));
    assert_eq!(separate.switch(id).unwrap(), sample("留在筆記庫"));
    assert_eq!(separate.current(), Some(id));
}

#[test]
fn autosave_keeps_the_newest_snapshot_per_note_and_reports_failures() {
    let dir = tempdir().unwrap();
    let lib = open(&dir);
    let first = lib.active_path();
    let second = dir.path().join("notes/second.json");
    let mut autosave = super::Autosave::new();
    for i in 0..50 {
        autosave.save(first.clone(), sample(&format!("第{i}版")), false);
    }
    autosave.save(second.clone(), sample("另一份"), false);
    autosave.save(first.clone(), sample("最後"), false);
    assert_eq!(autosave.flush(), Some(true));
    let load = |path: &std::path::Path| Book::load_local(path, &fs::read(path).unwrap()).unwrap();
    assert_eq!(load(&first), sample("最後"));
    assert_eq!(load(&second), sample("另一份"));
    assert_eq!(autosave.flush(), None);

    // A file in place of the notes directory makes the write fail.
    let blocked = dir.path().join("blocked");
    fs::write(&blocked, "").unwrap();
    autosave.save(blocked.join("note.json"), sample("失敗"), false);
    assert_eq!(autosave.flush(), Some(false));
    autosave.save(first.clone(), sample("恢復"), false);
    assert_eq!(autosave.flush(), Some(true));
    assert_eq!(load(&first), sample("恢復"));
}

#[test]
fn dropping_autosave_finishes_queued_writes() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("portable.cue.json");
    let mut autosave = super::Autosave::new();
    for i in 0..20 {
        autosave.save(path.clone(), sample(&format!("{i}")), true);
    }
    drop(autosave);
    assert_eq!(Book::load(&fs::read(&path).unwrap()).unwrap(), sample("19"));
}

fn stashes(dir: &TempDir) -> usize {
    fs::read_dir(dir.path().join("deleted")).map_or(0, |d| d.count())
}

#[test]
fn a_deleted_note_comes_back_whole_until_it_is_forgotten() {
    let dir = tempdir().unwrap();
    let mut lib = open(&dir);
    let first = lib.current().unwrap();
    let id = lib.create("會議／一", &sample("內容"), false).unwrap();
    let recordings = lib.path(id).with_extension("recordings");
    fs::create_dir(&recordings).unwrap();
    fs::write(recordings.join("a.wav"), "sound").unwrap();
    let before: Vec<_> = lib.notes().iter().map(|n| n.id).collect();

    lib.delete(id, false, None).unwrap();
    assert!(!lib.path(id).exists() && !recordings.exists());
    assert_eq!(open(&dir).notes().len(), 1);
    assert_eq!(lib.last_deleted().unwrap().title, "會議／一");
    lib.undelete().unwrap();
    assert_eq!(lib.notes().iter().map(|n| n.id).collect::<Vec<_>>(), before);
    assert_eq!(fs::read(recordings.join("a.wav")).unwrap(), b"sound");
    assert_eq!(lib.switch(id).unwrap(), sample("內容"));
    assert_eq!(stashes(&dir), 0);

    // The list never points at the note that is gone.
    lib.delete(id, true, None).unwrap();
    assert_eq!(lib.current(), Some(first));
    assert!(lib.delete(first, true, None).is_err());
    assert!(lib.path(first).exists());
    assert_eq!(stashes(&dir), 1);
    lib.forget_deleted();
    assert_eq!(stashes(&dir), 0);
    assert!(lib.undelete().unwrap().is_none());
}

#[test]
fn deletions_are_undone_from_the_last_and_finished_after_a_crash() {
    let dir = tempdir().unwrap();
    let mut lib = open(&dir);
    lib.set_save_recording(true).unwrap();
    let wavs: Vec<_> = (0..2)
        .map(|_| lib.new_recording().unwrap().unwrap())
        .collect();
    for wav in &wavs {
        fs::write(wav, "sound").unwrap();
        lib.delete_recording(wav, "錄音".into()).unwrap();
        assert!(!wav.exists());
    }
    lib.undelete().unwrap();
    assert!(wavs[1].exists() && !wavs[0].exists());
    // As if Cue had ended without a chance to clean up.
    std::mem::forget(lib);
    assert_eq!(stashes(&dir), 1);
    open(&dir).sweep_deleted();
    assert_eq!(stashes(&dir), 0);
    assert!(wavs[1].exists());
}
