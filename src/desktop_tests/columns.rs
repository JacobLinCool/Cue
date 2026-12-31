use super::{Desk, begin_transcription, click, flush, open_example};
use cue_notes::{Book, layout::View, live::Event, paper::Tool};
use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px,
    size,
};
use std::fs;

fn on_canvas(
    desk: &Entity<Desk>,
    cx: &mut VisualTestContext,
    canvas: usize,
    [x, y]: [f32; 2],
) -> Point<Pixels> {
    desk.read_with(cx, |s, _| {
        let b = s.surfaces[canvas].bounds.get();
        b.origin + point(b.size.width * (x / 500.), px(y))
    })
}

fn views(desk: &Entity<Desk>, cx: &mut VisualTestContext) -> Vec<View> {
    desk.read_with(cx, |s, _| {
        s.book.layout.panes.iter().map(|p| p.view).collect()
    })
}

#[gpui::test]
fn a_new_column_is_a_separate_canvas_with_its_own_undo(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("columns.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    cx.simulate_resize(size(px(1200.), px(720.)));
    cx.run_until_parked();
    click(cx, "column-add-0");
    cx.run_until_parked();
    desk.read_with(cx, |s, _| {
        assert_eq!(s.canvas, 1);
        assert_eq!(s.surfaces[1].bounds.get().size.width, px(400.) - px(1.));
    });
    cx.simulate_keystrokes("r");
    let a = on_canvas(&desk, cx, 1, [60., 60.]);
    let b = on_canvas(&desk, cx, 1, [200., 160.]);
    cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
    let counts = |cx: &mut VisualTestContext| {
        flush(&desk, cx);
        let book = Book::load(&fs::read(&path).unwrap()).unwrap();
        [book.canvas(0).ink.len(), book.canvas(1).ink.len()]
    };
    assert_eq!(counts(cx), [4, 1]);

    // Working on the first canvas points undo at that canvas.
    cx.simulate_keystrokes("t");
    let blank = on_canvas(&desk, cx, 0, [60., 300.]);
    cx.simulate_click(blank, Modifiers::none());
    cx.simulate_keystrokes("h i escape");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.canvas, 0);
        assert_eq!(s.book.canvas(0).blocks.last().unwrap().text, "hi");
        assert!(s.book.canvas(1).blocks.is_empty());
    });
    cx.simulate_keystrokes("cmd-z cmd-z");
    assert_eq!(counts(cx), [4, 1]);
    let other = on_canvas(&desk, cx, 1, [300., 300.]);
    cx.simulate_keystrokes("v");
    cx.simulate_click(other, Modifiers::none());
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(counts(cx), [4, 0]);
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(counts(cx), [4, 1]);
    let export = desk.update(cx, |s, _| s.export_to(&dir.path().join("out")).unwrap());
    let names: Vec<_> = fs::read_dir(export.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(names.contains(&"columns-canvas.svg".into()));
    assert!(names.contains(&"columns-canvas-2.svg".into()));
}

#[gpui::test]
fn folding_keeps_transcription_and_the_last_column(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fold.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    cx.simulate_resize(size(px(1080.), px(720.)));
    let _stop = desk.update(cx, |s, _| begin_transcription(s));
    click(cx, "fold-0");
    cx.run_until_parked();
    desk.update(cx, |s, cx| {
        assert_eq!(s.surface().bounds.get().size.width, px(1043.));
        s.tx.send(Event::TurnStarted(0)).unwrap();
        s.tx.send(Event::Final("while folded".into())).unwrap();
        s.poll(cx);
        assert_eq!(s.book.segments.last().unwrap().text, "while folded");
    });
    // The canvas is the only open column, so it cannot fold.
    desk.update_in(cx, |s, w, cx| {
        s.toggle_fold(1, w, cx);
        assert!(!s.book.layout.folded(1));
    });
    flush(&desk, cx);
    let saved = Book::load(&fs::read(&path).unwrap()).unwrap();
    assert!(saved.layout.transcript_folded);
    click(cx, "strip-0");
    cx.run_until_parked();
    assert!(cx.debug_bounds("segment-4").is_some());

    // Without an open canvas, canvas shortcuts do nothing.
    click(cx, "fold-1");
    cx.run_until_parked();
    cx.simulate_keystrokes("v backspace cmd-z");
    desk.read_with(cx, |s, _| {
        assert!(!s.canvas_open());
        assert_eq!(s.tool, Tool::Text);
        assert_eq!(s.book.paper, saved.paper);
    });
    click(cx, "unfold-1");
    cx.simulate_keystrokes("v");
    desk.read_with(cx, |s, _| assert_eq!(s.tool, Tool::Select));
}

#[gpui::test]
fn the_pane_menu_swaps_closes_and_brings_back_a_canvas(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("menu.cue.json"));
    cx.simulate_resize(size(px(1200.), px(720.)));
    cx.run_until_parked();
    click(cx, "column-add-0");
    cx.run_until_parked();
    // Items: canvas 1, canvas 2, a blank canvas, close.
    click(cx, "pane-menu-0");
    cx.run_until_parked();
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    assert_eq!(views(&desk, cx), [View::Canvas(1), View::Canvas(0)]);

    // Shortcuts work again right after the menu closes.
    cx.simulate_keystrokes("v");
    desk.read_with(cx, |s, _| assert_eq!(s.tool, Tool::Select));

    desk.update_in(cx, |s, w, cx| s.close_pane(1, w, cx));
    cx.run_until_parked();
    assert_eq!(views(&desk, cx), [View::Canvas(1)]);
    click(cx, "column-add-0");
    cx.run_until_parked();
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    assert_eq!(views(&desk, cx), [View::Canvas(1), View::Canvas(0)]);
    desk.read_with(cx, |s, _| assert_eq!(s.book.canvas(0).blocks.len(), 4));
}

#[gpui::test]
fn columns_that_do_not_fit_scroll_sideways(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("many.cue.json"));
    cx.simulate_resize(size(px(700.), px(600.)));
    cx.run_until_parked();
    for _ in 0..3 {
        desk.update_in(cx, |s, w, cx| s.add_pane(None, w, cx));
        cx.run_until_parked();
    }
    // Five columns of 220 pixels, scrolled to show the newest one.
    desk.read_with(cx, |s, _| {
        assert_eq!(s.canvas, 3);
        assert_eq!(s.across.offset().x, px(700. - 1100.));
        assert_eq!(s.surface().bounds.get().right(), px(700.));
    });
    // Their headers are out of view now, so fold them directly.
    desk.update_in(cx, |s, w, cx| {
        s.toggle_fold(0, w, cx);
        s.toggle_fold(1, w, cx);
    });
    cx.run_until_parked();
    desk.read_with(cx, |s, _| {
        assert_eq!(s.across.offset().x, px(700. - 732.));
    });
}
