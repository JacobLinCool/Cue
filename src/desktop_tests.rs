// Tests use a separate library and credentials directory per test.
mod backups;
mod canvas;
mod columns;
mod composer;
mod deleting;
mod folders;
mod images;
mod journey;
mod language;
mod library;
mod links;
mod models;
mod playback;
mod toolbar;
use super::{Desk, credentials, init};
use cue_notes::{Book, Segment, audio::Source, live::Event, paper::Tool};
use gpui::{
    AppContext, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    point, px, size,
};
use gpui_component::Root;
use std::{fs, path::PathBuf, time::Duration};

pub(crate) fn open_example(
    cx: &mut TestAppContext,
    path: PathBuf,
) -> (Entity<Desk>, &mut VisualTestContext) {
    cx.update(init);
    let key_path = path.parent().unwrap().join("credentials/gemini.key");
    add_example(cx, path, key_path)
}

fn add_example(
    cx: &mut TestAppContext,
    path: PathBuf,
    key_path: PathBuf,
) -> (Entity<Desk>, &mut VisualTestContext) {
    add_window(cx, path, key_path, Desk::open)
}

/// Opens the example the way the app starts, which may land on the library first.
pub(crate) fn launch_example(
    cx: &mut TestAppContext,
    path: PathBuf,
) -> (Entity<Desk>, &mut VisualTestContext) {
    cx.update(init);
    let key_path = path.parent().unwrap().join("credentials/gemini.key");
    add_window(cx, path, key_path, Desk::launch)
}

fn add_window(
    cx: &mut TestAppContext,
    path: PathBuf,
    key_path: PathBuf,
    start: fn(super::Library, PathBuf, &mut gpui::Window, &mut gpui::Context<Desk>) -> Desk,
) -> (Entity<Desk>, &mut VisualTestContext) {
    fs::write(&path, include_bytes!("../example.cue.json")).unwrap();
    let mut desk = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let external = (path.file_name().unwrap() != "current.json").then(|| path.clone());
        let library = super::Library::open(path.parent().unwrap().into(), external).unwrap();
        let view = cx.new(|cx| start(library, key_path, window, cx));
        desk = Some(view.clone());
        Root::new(view, window, cx)
    });
    (desk.unwrap(), cx)
}

/// Autosave runs on a writer thread. Wait for it before reading the note file.
pub(crate) fn flush(desk: &Entity<Desk>, cx: &mut VisualTestContext) {
    desk.update(cx, |s, _| {
        s.flush_saves();
    });
}

pub(crate) fn click(cx: &mut VisualTestContext, id: &'static str) {
    let bounds = cx
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("missing {id}"));
    cx.simulate_click(bounds.center(), Modifiers::none());
}

#[gpui::test]
fn local_key_is_shared_across_notebooks_and_excluded_from_exports(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("first.cue.json");
    let key_path = dir.path().join("credentials/gemini.key");
    let (desk, first) = open_example(cx, path.clone());
    click(first, "settings");
    click(first, "key-input");
    first.simulate_keystrokes("f a k e k e y");
    click(first, "key-save");
    assert_eq!(
        credentials::load(&key_path).unwrap().as_deref(),
        Some("fakekey")
    );
    assert!(first.debug_bounds("key-replace").is_some());
    click(first, "settings-back");
    desk.read_with(first, |s, _| assert!(s.settings.is_none()));

    let export_dir = dir.path().join("exports");
    desk.update(first, |s, _| {
        s.save();
        s.export_to(&export_dir).unwrap();
    });
    let files: Vec<_> = fs::read_dir(export_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 3); // Markdown, editable JSON and the drawing.
    for file in files.into_iter().chain([path]) {
        assert!(!fs::read_to_string(file).unwrap().contains("fakekey"));
    }

    let other = tempfile::tempdir().unwrap();
    let (_other_desk, second) =
        add_example(cx, other.path().join("second.cue.json"), key_path.clone());
    click(second, "settings");
    second.simulate_resize(size(px(540.), px(480.)));
    second.run_until_parked();
    click(second, "settings-transcription");
    assert!(second.debug_bounds("language-input").is_some());
    assert!(second.debug_bounds("save-recording").is_some());
    click(second, "settings-gemini");
    click(second, "key-replace");
    click(second, "key-input");
    second.simulate_keystrokes("d r a f t");
    click(second, "key-cancel");
    assert_eq!(
        credentials::load(&key_path).unwrap().as_deref(),
        Some("fakekey")
    );
    click(second, "key-replace");
    click(second, "key-input");
    second.simulate_keystrokes("n e w k e y enter");
    assert_eq!(
        credentials::load(&key_path).unwrap().as_deref(),
        Some("newkey")
    );
    click(second, "key-remove");
    click(second, "key-cancel");
    click(second, "key-remove");
    assert!(key_path.exists());
    click(second, "key-confirm-remove");
    assert!(!key_path.exists());
    assert!(second.debug_bounds("key-input").is_some());
}

fn audio_label(desk: &Entity<Desk>, cx: &mut VisualTestContext) -> Point<Pixels> {
    cx.update(|_, cx| {
        let desk = desk.read(cx);
        let bounds = desk.surface().bounds.get();
        let block = &desk.book.paper.blocks[1];
        let [x, y] = block.at;
        bounds.origin + point(bounds.size.width * (x / 500.) + px(18.), px(y + 15.))
    })
}

#[gpui::test]
fn editing_a_label_twice_keeps_one_block(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("practice.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    let label = audio_label(&desk, cx);
    for key in ["x", "y"] {
        cx.simulate_click(label, Modifiers::none());
        cx.simulate_keystrokes(key);
    }
    cx.update(|window, _| window.blur());
    cx.run_until_parked();
    flush(&desk, cx);
    // Inspect the actual file before Book::load can discard any empty blocks.
    let saved: Book = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved.paper.blocks.len(), 4);
    let edited = &saved.paper.blocks[1];
    assert_eq!(edited.at, [50., 165.]);
    assert_eq!(edited.text.replace(['x', 'y'], ""), "Audio");
    assert!(edited.text.contains('x') && edited.text.contains('y'));
}

#[gpui::test]
fn blank_clicks_and_cleared_text_leave_no_saved_block(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("practice.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    let blank = audio_label(&desk, cx) + point(px(0.), px(120.));
    cx.simulate_click(blank, Modifiers::none());
    cx.simulate_click(blank + point(px(0.), px(55.)), Modifiers::none());
    cx.simulate_keystrokes("z");
    let read = |cx: &mut VisualTestContext| {
        flush(&desk, cx);
        serde_json::from_slice::<Book>(&fs::read(&path).unwrap()).unwrap()
    };
    let book = read(cx);
    assert_eq!(book.paper.blocks.len(), 5);
    assert_eq!(book.paper.blocks[4].text, "z");
    cx.simulate_keystrokes("backspace");
    assert_eq!(read(cx).paper.blocks.len(), 4);
    cx.simulate_keystrokes("k");
    let revised = read(cx);
    assert_eq!(revised.paper.blocks[4].at, book.paper.blocks[4].at);
    assert_eq!(revised.paper.blocks[4].text, "k");
}

#[gpui::test]
fn drawing_over_text_does_not_activate_the_editor(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    let start = audio_label(&desk, cx);
    let end = start + point(px(60.), px(40.));
    desk.update(cx, |s, cx| {
        s.tool = Tool::Line;
        cx.notify();
    });
    cx.run_until_parked();
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    cx.update(|_, cx| {
        let desk = desk.read(cx);
        assert!(desk.editor.is_none());
        assert_eq!(desk.book.paper.ink.len(), 5);
        assert_eq!(desk.book.paper.ink[4].points.len(), 2);
    });
}

pub(crate) fn begin_transcription(s: &mut Desk) -> tokio::sync::oneshot::Receiver<()> {
    let (stop, rx) = tokio::sync::oneshot::channel();
    s.busy = true;
    s.stop = Some(stop);
    s.tx.send(Event::Ready).unwrap();
    s.tx.send(Event::Active(s.source)).unwrap();
    rx
}

#[gpui::test]
fn settings_replace_the_workspace_without_interrupting_transcription(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("practice.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    let _stop = desk.update(cx, |s, cx| {
        let rx = begin_transcription(s);
        s.tx.send(Event::TurnStarted(0)).unwrap();
        s.tx.send(Event::Preview("draft".into())).unwrap();
        s.poll(cx);
        rx
    });
    cx.run_until_parked();
    click(cx, "settings");
    assert!(cx.debug_bounds("settings-stop").is_some());
    click(cx, "settings-transcription");
    click(cx, "language-input");
    cx.simulate_keystrokes("e n");
    desk.update(cx, |s, cx| {
        s.tx.send(Event::Final("confirmed".into())).unwrap();
        s.poll(cx);
        s.flush_saves();
    });
    let saved = Book::load(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved.language, "en");
    assert_eq!(saved.segments.last().unwrap().text, "confirmed");
    click(cx, "settings-gemini");
    click(cx, "key-input");
    cx.simulate_keystrokes("d r a f t escape");
    assert!(!dir.path().join("credentials/gemini.key").exists());
    assert!(cx.debug_bounds("segment-4").is_some());
    desk.read_with(cx, |s, _| {
        assert!(s.settings.is_none());
        assert!(s.busy && s.stop.is_some() && s.clock.is_some());
        assert_eq!(s.book, saved);
    });
}

#[gpui::test]
fn autosave_and_export_contain_only_final_speech(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("practice.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    desk.update(cx, |s, cx| {
        let original = s.book.segments.len();
        let _rx = begin_transcription(s);
        s.tx.send(Event::TurnStarted(0)).unwrap();
        s.tx.send(Event::Preview("draft".into())).unwrap();
        s.poll(cx);
        let first_at = s.pending.as_ref().unwrap().at;
        s.save();
        s.flush_saves();
        let export = s.export_to(dir.path()).unwrap();
        for file in [path.clone(), export.with_extension("cue.json")] {
            let saved: Book = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
            assert_eq!(saved.segments.len(), original);
        }
        assert!(!fs::read_to_string(export).unwrap().contains("draft"));
        s.book.elapsed += 3;
        s.tx.send(Event::Preview("draft revised".into())).unwrap();
        s.toggle(cx);
        s.tx.send(Event::Final("confirmed".into())).unwrap();
        s.tx.send(Event::End(Some("done".into()))).unwrap();
        s.poll(cx);
        s.flush_saves();
        let saved = Book::load(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.segments.len(), original + 1);
        assert_eq!(saved.segments[original].at, Some(first_at));
        assert_eq!(saved.segments[original].text, "confirmed");
        assert!(s.pending.is_none());
    });
}

#[gpui::test]
fn delayed_turns_keep_capture_times_across_clock_checkpoints(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("practice.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    desk.update(cx, |s, cx| {
        let base = s.book.elapsed;
        let original = s.book.segments.len();
        let _rx = begin_transcription(s);
        s.tx.send(Event::TurnStarted(2)).unwrap();
        s.tx.send(Event::Preview("draft".into())).unwrap();
        s.tx.send(Event::Reconnecting).unwrap();
        s.tx.send(Event::Preview(String::new())).unwrap();
        s.poll(cx);
        assert!(s.pending.as_ref().unwrap().preview.is_empty());

        *s.clock.as_mut().unwrap() -= Duration::from_secs(30);
        s.save();
        assert!(s.book.elapsed >= base + 30);
        s.tx.send(Event::Reconnected).unwrap();
        s.tx.send(Event::TurnStarted(7)).unwrap();
        s.tx.send(Event::Final("同一句".into())).unwrap();
        s.tx.send(Event::TurnStarted(18)).unwrap();
        s.tx.send(Event::Preview("同一".into())).unwrap();
        s.poll(cx);
        assert_eq!(s.pending.as_ref().unwrap().at, base + 18);
        s.toggle(cx);
        s.tx.send(Event::Final("同一句".into())).unwrap();
        s.tx.send(Event::End(Some("done".into()))).unwrap();
        s.poll(cx);
        s.flush_saves();

        let saved = Book::load(&fs::read(&path).unwrap()).unwrap();
        let added = &saved.segments[original..];
        assert_eq!(added.len(), 2);
        assert_eq!(added[0].at, Some(base + 7));
        assert_eq!(added[1].at, Some(base + 18));
        assert!(added.iter().all(|seg| seg.text == "同一句"));
    });
}

#[gpui::test]
fn reconnect_keeps_the_live_row_clock_and_note_editor(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("practice.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    let before = Book::load(&fs::read(&path).unwrap()).unwrap();
    let (_rx, first_at) = desk.update(cx, |s, cx| {
        let rx = begin_transcription(s);
        s.tx.send(Event::TurnStarted(0)).unwrap();
        s.tx.send(Event::Preview("前半".into())).unwrap();
        s.poll(cx);
        (rx, s.pending.as_ref().unwrap().at)
    });
    cx.run_until_parked();
    let label = audio_label(&desk, cx);
    cx.simulate_click(label, Modifiers::none());
    cx.simulate_keystrokes("x");
    desk.update(cx, |s, cx| {
        *s.clock.as_mut().unwrap() -= Duration::from_secs(5);
        let clock = s.clock;
        s.tx.send(Event::Reconnecting).unwrap();
        s.poll(cx);
        assert_eq!(s.status_text(), "重新連線中");
        assert_eq!(s.clock, clock);
        assert_eq!(s.pending.as_ref().unwrap().preview, "前半");
        assert!(s.busy && !s.follow);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("y");
    desk.update(cx, |s, cx| {
        let clock = s.clock;
        s.tx.send(Event::Reconnected).unwrap();
        s.poll(cx);
        assert_eq!(s.status_text(), "轉錄中");
        assert_eq!(s.clock, clock);
        assert_eq!(s.pending.as_ref().unwrap().preview, "前半");
        s.tx.send(Event::Preview("前半後半".into())).unwrap();
        s.tx.send(Event::Final("前半後半".into())).unwrap();
        s.poll(cx);
        assert!(s.editor.is_some() && !s.follow);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("z");
    flush(&desk, cx);
    let saved = Book::load(&fs::read(path).unwrap()).unwrap();
    let n = before.segments.len();
    assert_eq!(&saved.segments[..n], before.segments);
    assert_eq!(saved.segments.len(), n + 1);
    assert_eq!(saved.segments[n].text, "前半後半");
    assert_eq!(saved.segments[n].at, Some(first_at));
    assert!(saved.elapsed >= first_at + 5);
    assert_eq!(saved.paper.blocks.len(), before.paper.blocks.len());
    assert!(saved.paper.blocks[1].text.contains("xyz"));
}

#[gpui::test]
fn stop_during_reconnect_preserves_warnings_until_next_start(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    desk.update(cx, |s, cx| {
        let mut rx = begin_transcription(s);
        s.tx.send(Event::DeviceError(0, 0, "mic".into())).unwrap();
        s.tx.send(Event::Reconnecting).unwrap();
        s.poll(cx);
        assert_eq!(s.source, Source::Muted);
        assert_eq!(s.status_text(), "重新連線中");
        s.toggle(cx);
        rx.try_recv().unwrap();
        assert_eq!(s.status_text(), "等待定稿");
        s.tx.send(Event::Gap("gap".into())).unwrap();
        s.tx.send(Event::Reconnected).unwrap();
        s.poll(cx);
        assert_eq!(s.status_text(), "等待定稿");
        assert!(s.clock.is_none());
        s.tx.send(Event::End(None)).unwrap();
        s.poll(cx);
        assert_eq!(s.status_text(), "已停止");
        assert!(s.notice.is_none());
        assert_eq!(s.warnings[0].as_deref(), Some("mic"));
        assert_eq!(s.gap_warning.as_deref(), Some("gap"));
        let _rx = begin_transcription(s);
        s.poll(cx);
        assert!(s.gap_warning.is_none());
    });
}

#[gpui::test]
fn both_input_errors_remain_visible_and_stale_errors_are_ignored(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    desk.update(cx, |s, cx| {
        s.source = Source::Both;
        s.revisions = [2, 1];
        s.tx.send(Event::DeviceError(0, 1, "stale".into())).unwrap();
        s.poll(cx);
        assert_eq!(s.source, Source::Both);
        assert_eq!(s.warnings, [None, None]);
        s.tx.send(Event::DeviceError(0, 2, "mic".into())).unwrap();
        s.tx.send(Event::DeviceError(1, 1, "system".into()))
            .unwrap();
        s.poll(cx);
        assert_eq!(s.source, Source::Muted);
        assert_eq!(s.warnings, [Some("mic".into()), Some("system".into())]);
    });
}

#[gpui::test]
fn repeating_a_transcript_drag_removes_the_saved_highlight(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("practice.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    let row = cx.debug_bounds("segment-1").unwrap();
    let start = point(row.left() + px(17.), row.center().y);
    let end = point(row.right() - px(12.), row.center().y);
    for (from, to, highlighted) in [(start, end, true), (end, start, false)] {
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        flush(&desk, cx);
        let saved = Book::load(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(!saved.segments[1].marks.is_empty(), highlighted);
        assert_eq!(saved.segments[0].marks.len(), 1);
        desk.read_with(cx, |s, _| assert_eq!(saved, s.book));
    }
}

fn assert_follow_position(desk: &Entity<Desk>, cx: &mut VisualTestContext, row: &'static str) {
    let viewport = desk.read_with(cx, |s, _| s.scroll.bounds());
    let latest = cx.debug_bounds(row).unwrap();
    let target = viewport.top() + viewport.size.height * 0.45;
    assert!(
        (latest.bottom() - target).abs() < px(2.),
        "expected {row} bottom at {target:?}, measured {latest:?} inside {viewport:?}"
    );
}

#[gpui::test]
fn following_leaves_room_for_live_text_while_taking_notes(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("practice.cue.json"));
    assert_eq!(desk.read_with(cx, |s, _| s.scroll.offset().y), px(0.));
    desk.update(cx, |s, cx| {
        s.book.segments = (0..25)
            .map(|i| Segment {
                text: format!("Row {i}"),
                ..Default::default()
            })
            .collect();
        cx.notify();
    });
    cx.run_until_parked();
    assert_follow_position(&desk, cx, "segment-24");
    cx.simulate_resize(size(px(1080.), px(720.)));
    cx.run_until_parked();
    assert_follow_position(&desk, cx, "segment-24");

    desk.update(cx, |s, cx| {
        s.tx.send(Event::Ready).unwrap();
        s.tx.send(Event::TurnStarted(0)).unwrap();
        s.tx.send(Event::Preview("preview".into())).unwrap();
        s.poll(cx);
    });
    cx.run_until_parked();
    assert_follow_position(&desk, cx, "live-row");
    let (view, offset) = desk.read_with(cx, |s, _| (s.scroll.bounds(), s.scroll.offset()));
    let blank = point(view.right() - px(160.), view.center().y);
    cx.simulate_click(blank, Modifiers::none());
    cx.simulate_keystrokes("a");
    assert_eq!(desk.read_with(cx, |s, _| s.scroll.offset()), offset);
    desk.update(cx, |s, cx| {
        assert!(!s.follow && s.editor.is_some());
        for (text, next) in [("one", 1), ("two", 2), ("three", 3)] {
            s.tx.send(Event::Final(text.into())).unwrap();
            s.tx.send(Event::TurnStarted(next)).unwrap();
        }
        s.tx.send(Event::Preview("more".into())).unwrap();
        s.poll(cx);
    });
    cx.run_until_parked();
    assert_eq!(desk.read_with(cx, |s, _| s.scroll.offset()), offset);
    let live = cx.debug_bounds("live-row").unwrap();
    assert!(live.bottom() > view.center().y && live.bottom() < view.bottom());

    let resume = cx.debug_bounds("resume").unwrap().center();
    cx.simulate_click(resume, Modifiers::none());
    assert_follow_position(&desk, cx, "live-row");
}

#[gpui::test]
fn long_transcripts_render_only_nearby_rows_at_their_exact_positions(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    cx.simulate_resize(size(px(1080.), px(720.)));
    desk.update(cx, |s, cx| {
        s.book.segments = (0..150)
            .map(|i| Segment {
                at: Some(i * 5),
                text: format!("第 {i} 段 ")
                    + &"討論內容與 latent space ".repeat(i as usize % 7 + 1),
                ..Default::default()
            })
            .collect();
        cx.notify();
    });
    cx.run_until_parked();
    let content_top = |desk: &Entity<Desk>, cx: &mut VisualTestContext, id: &str| {
        let bounds = cx.debug_bounds(Box::leak(id.to_owned().into_boxed_str()))?;
        let (view, offset) = desk.read_with(cx, |s, _| (s.scroll.bounds(), s.scroll.offset()));
        Some(bounds.top() - view.top() - offset.y)
    };
    // In a window tall enough to show every row, nothing is skipped. Rows keep
    // their heights when only the window height changes.
    cx.simulate_resize(size(px(1080.), px(16000.)));
    cx.run_until_parked();
    let full: Vec<Pixels> = (0..150)
        .map(|i| content_top(&desk, cx, &format!("segment-{i}")).unwrap())
        .collect();
    assert!(full.windows(2).all(|w| w[1] > w[0]));
    cx.simulate_resize(size(px(1080.), px(720.)));
    cx.run_until_parked();

    for target in [0, 75, 149] {
        desk.update(cx, |s, cx| {
            s.follow = false;
            s.scroll.set_offset(point(px(0.), -full[target]));
            cx.notify();
        });
        cx.run_until_parked();
        let rendered = desk.read_with(cx, |s, _| s.rendered_rows.clone());
        assert!(rendered.contains(&target));
        assert!(
            rendered.len() < 60,
            "{} rows near row {target}",
            rendered.len()
        );
        for i in rendered {
            let top = content_top(&desk, cx, &format!("segment-{i}")).unwrap();
            assert!(
                (top - full[i]).abs() < px(0.5),
                "row {i}: {top:?} vs {:?}",
                full[i]
            );
        }
    }

    // Highlighting a row reached by scrolling marks that segment.
    let row = cx.debug_bounds("segment-149").unwrap();
    let from = point(row.left() + px(17.), row.top() + px(20.));
    let to = point(row.left() + px(120.), row.top() + px(20.));
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    desk.read_with(cx, |s, _| {
        assert!(!s.book.segments[149].marks.is_empty());
        assert!(
            s.book.segments[..149]
                .iter()
                .all(|seg| seg.marks.is_empty())
        );
    });

    click(cx, "resume");
    cx.run_until_parked();
    assert_follow_position(&desk, cx, "segment-149");
    desk.read_with(cx, |s, _| assert!(!s.rendered_rows.contains(&0)));
}

#[gpui::test]
fn closing_the_window_stops_the_session_and_saves_the_note(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("close.cue.json");
    let (desk, window) = open_example(cx, path.clone());
    let mut stop = desk.update(window, |s, cx| {
        let stop = begin_transcription(s);
        s.tx.send(Event::TurnStarted(0)).unwrap();
        s.tx.send(Event::Final("last words".into())).unwrap();
        s.poll(cx);
        stop
    });
    let weak = desk.downgrade();
    drop(desk);
    window.update(|w, _| w.remove_window());
    window.run_until_parked();
    // A Desk that outlived its window would keep recording out of sight, and
    // would compete with the next window for the same note.
    assert!(weak.upgrade().is_none());
    assert!(matches!(
        stop.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
    let saved = Book::load(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved.segments.last().unwrap().text, "last words");
}

#[gpui::test]
fn closing_during_transcription_asks_and_keeps_the_last_final(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ask.cue.json");
    let (desk, window) = open_example(cx, path.clone());
    let mut stop = desk.update(window, |s, cx| {
        let stop = begin_transcription(s);
        s.poll(cx);
        stop
    });
    assert!(!window.simulate_close());
    assert!(window.has_pending_prompt());
    // Asking again does not stack a second question.
    assert!(!window.simulate_close());
    window.simulate_prompt_answer("繼續轉錄");
    window.run_until_parked();
    assert!(!window.has_pending_prompt());
    desk.read_with(window, |s, _| assert!(s.busy && s.stop.is_some()));

    assert!(!window.simulate_close());
    window.simulate_prompt_answer("停止並關閉");
    window.run_until_parked();
    stop.try_recv().unwrap();
    assert_eq!(window.windows().len(), 1, "waits for the last final");
    desk.update(window, |s, cx| {
        s.tx.send(Event::TurnStarted(0)).unwrap();
        s.tx.send(Event::Final("last words".into())).unwrap();
        s.tx.send(Event::End(None)).unwrap();
        s.poll(cx);
    });
    window.run_until_parked();
    assert!(window.windows().is_empty());
    let saved = Book::load(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved.segments.last().unwrap().text, "last words");
}

#[gpui::test]
fn closing_asks_nothing_when_idle_and_a_second_close_skips_the_wait(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, window) = open_example(cx, dir.path().join("idle.cue.json"));
    assert!(window.simulate_close());
    let _stop = desk.update(window, |s, cx| {
        let stop = begin_transcription(s);
        s.poll(cx);
        s.toggle(cx);
        stop
    });
    assert!(!window.simulate_close());
    assert!(!window.has_pending_prompt());
    assert!(window.simulate_close());
}
