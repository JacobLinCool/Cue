use super::{Desk, click, open_example};
use cue_notes::paper::Tool;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, point, px, size};

fn select_box(desk: &Entity<Desk>, cx: &mut VisualTestContext) {
    click(cx, "select");
    let edge = desk.read_with(cx, |s, _| {
        let surface = s.surface().bounds.get();
        let ([x, top], [_, bottom]) = s.book.paper.ink[0].bounds();
        surface.origin + point(surface.size.width * (x / 500.), px((top + bottom) / 2.))
    });
    cx.simulate_click(edge, Modifiers::none());
    desk.read_with(cx, |s, _| assert!(s.selection.is_some()));
}

#[gpui::test]
fn toolbar_fits_different_window_sizes_without_moving_the_paper_on_selection(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("toolbar.cue.json"));
    for width in [1080., 1000., 800., 540., 480., 440.] {
        cx.simulate_resize(size(px(width), px(720.)));
        cx.run_until_parked();
        click(cx, "type");
        let top = desk.read_with(cx, |s, _| s.scroll.bounds().top());
        select_box(&desk, cx);
        desk.read_with(cx, |s, _| assert_eq!(s.scroll.bounds().top(), top));

        // A selected closed shape exposes every style and object action.
        let mut controls = Vec::new();
        for id in [
            "select",
            "type",
            "pen",
            "line",
            "arrow",
            "rect",
            "diamond",
            "oval",
            "rub",
            "paste",
            "undo",
            "redo",
            "graphite",
            "green",
            "blue",
            "violet",
            "red",
            "thin",
            "medium",
            "thick",
            "fill",
            "duplicate",
            "delete",
        ] {
            let bounds = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"));
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= px(width),
                "{id} clipped at {width}"
            );
            assert!(
                bounds.bottom() <= top && !bounds.is_empty(),
                "{id} outside toolbar"
            );
            for (other, rect) in &controls {
                assert!(!bounds.intersects(rect), "{id} overlaps {other} at {width}");
            }
            controls.push((id, bounds));
        }
    }
}

#[gpui::test]
fn toolbar_changes_selection_without_overwriting_new_shape_style(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("style.cue.json"));
    cx.simulate_resize(size(px(540.), px(720.)));
    cx.run_until_parked();
    for action in ["diamond", "thick", "fill", "blue"] {
        click(cx, action);
    }
    desk.read_with(cx, |s, _| {
        assert_eq!(s.tool, Tool::Diamond);
        assert_eq!((s.stroke_width, s.filled, s.color), (4.5, true, 0x305cbd));
    });
    select_box(&desk, cx);
    for action in ["thin", "fill", "violet", "duplicate"] {
        click(cx, action);
    }
    desk.read_with(cx, |s, _| {
        let strokes = &s.book.paper.ink;
        assert_eq!(strokes.len(), 5);
        for shape in [&strokes[0], &strokes[4]] {
            assert_eq!(
                (shape.width, shape.filled, shape.color),
                (1.5, true, 0x8040aa)
            );
        }
        assert_eq!((s.stroke_width, s.filled, s.color), (4.5, true, 0x305cbd));
    });
    for (action, count) in [("delete", 4), ("undo", 5), ("redo", 4)] {
        click(cx, action);
        desk.read_with(cx, |s, _| assert_eq!(s.book.paper.ink.len(), count));
    }
}
