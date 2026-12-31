use super::{Event, FileImport, State};
use crate::desktop_tests::{click, open_example};
use cue_notes::Segment;
use gpui::TestAppContext;
use std::{fs, sync::mpsc};
use tokio::sync::oneshot;

fn mock() -> (FileImport, mpsc::Sender<Event>, oneshot::Receiver<()>) {
    let (tx, events) = mpsc::channel();
    let (cancel, stop) = oneshot::channel();
    (
        FileImport {
            path: Some("test-audio.flac".into()),
            state: State::Running {
                events,
                cancel: Some(cancel),
                language: "zh-TW".into(),
                progress: "準備上傳…".into(),
            },
            warning: None,
            language: None,
        },
        tx,
        stop,
    )
}

fn completed() -> Event {
    Event::Done {
        segments: vec![Segment {
            text: "範例逐字稿".into(),
            at: Some(1),
            marks: vec![],
        }],
        elapsed: 3,
    }
}

#[gpui::test]
fn import_during_live_session_saves_separate_note_without_switching(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("current.json"));
    let (job, tx, _stop) = mock();
    click(cx, "import");
    desk.update(cx, |s, cx| {
        s.file_import = job;
        s.busy = true;
        tx.send(Event::Progress("正在轉錄".into())).unwrap();
        tx.send(Event::Warning("清除雲端檔案失敗".into())).unwrap();
        tx.send(completed()).unwrap();
        s.poll(cx);
        assert!(matches!(s.file_import.state, State::Finished(_)));
        assert_eq!(s.file_import.warning.as_deref(), Some("清除雲端檔案失敗"));
        assert_eq!(s.library.notes().len(), 2);
        assert_eq!(s.book.segments.len(), 4);
        assert_eq!(s.library.name(), "我的筆記");
        assert!(s.busy);
        s.busy = false;
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "open-import");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.library.name(), "test-audio");
        let book = s.library.load().unwrap();
        assert_eq!(book.language, "zh-TW");
        assert_eq!(book.segments[0].text, "範例逐字稿");
        assert_eq!(book.segments[0].at, Some(1));
        assert_eq!(book.elapsed, 3);
        assert_eq!(s.book, book);
    });
}

#[gpui::test]
fn cancellation_signals_worker_and_failed_import_does_not_create_note(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("current.json"));
    click(cx, "import");
    let (job, tx, mut stop) = mock();
    desk.update(cx, |s, cx| {
        s.file_import = job;
        cx.notify()
    });
    cx.run_until_parked();
    click(cx, "cancel-import");
    assert_eq!(stop.try_recv(), Ok(()));
    desk.update(cx, |s, cx| {
        tx.send(Event::Cancelled).unwrap();
        s.poll(cx);
        assert!(matches!(s.file_import.state, State::Cancelled));
        s.file_import.pick(dir.path().join("current.json"));
        assert!(matches!(s.file_import.state, State::Error(_)));
        assert!(s.file_import.path.is_none());
        let (job, tx, _) = mock();
        s.file_import = job;
        tx.send(Event::Error("無效金鑰".into())).unwrap();
        s.poll(cx);
        assert!(matches!(s.file_import.state, State::Error(_)));
        assert_eq!(s.library.notes().len(), 1);
        assert_eq!(s.book.segments.len(), 4);
    });
}

#[gpui::test]
fn retry_after_disk_error_saves_existing_transcript_without_reupload(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("current.json"));
    click(cx, "import");
    let (job, tx, _) = mock();
    let blocker = dir.path().join("notes");
    fs::write(&blocker, "unavailable").unwrap();
    desk.update(cx, |s, cx| {
        s.file_import = job;
        tx.send(completed()).unwrap();
        s.poll(cx);
        assert!(matches!(s.file_import.state, State::Unsaved { .. }));
        assert_eq!(s.library.notes().len(), 1);
    });
    cx.run_until_parked();
    fs::rename(&blocker, dir.path().join("unblocked")).unwrap();
    click(cx, "retry-import");
    click(cx, "open-import");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.library.notes().len(), 2);
        assert_eq!(s.book.segments[0].text, "範例逐字稿");
    });
}
