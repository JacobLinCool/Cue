use super::{Desk, click, open_example};
use crate::board::Item;
use cue_notes::{
    Book, Segment,
    paper::{Tool, XY},
};
use gpui::{
    Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point, px,
    size,
};
use std::fs;

fn at(desk: &Entity<Desk>, cx: &mut VisualTestContext, [x, y]: XY) -> Point<Pixels> {
    desk.read_with(cx, |s, _| {
        let bounds = s.surface().bounds.get();
        let pos = bounds.origin + point(bounds.size.width * (x / 500.), px(y));
        assert!(s.scroll.bounds().contains(&pos));
        pos
    })
}

fn drag(cx: &mut VisualTestContext, a: Point<Pixels>, b: Point<Pixels>) {
    cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
}

fn near(actual: XY, expected: XY) {
    assert!(
        (actual[0] - expected[0]).abs() < 0.1 && (actual[1] - expected[1]).abs() < 0.1,
        "{actual:?} vs {expected:?}"
    );
}

#[gpui::test]
fn drawing_resizing_and_moving_commit_only_at_mouse_up(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drawing.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    cx.simulate_resize(size(px(1080.), px(720.)));
    cx.run_until_parked();
    cx.simulate_keystrokes("d");
    for control in ["blue", "thick", "fill"] {
        click(cx, control);
    }
    let a = at(&desk, cx, [40., 280.]);
    let b = at(&desk, cx, [160., 360.]);
    let c = at(&desk, cx, [240., 400.]);
    drag(cx, a, b);
    desk.read_with(cx, |s, _| {
        assert_eq!(s.selection, Some(Item::Ink(4)));
        let ink = &s.book.paper.ink[4];
        assert_eq!(
            (ink.tool, ink.color, ink.width, ink.filled),
            (Tool::Diamond, 0x305cbd, 4.5, true)
        );
        near(ink.bounds().1, [160., 360.]);
    });
    drag(cx, b, c);
    let center = at(&desk, cx, [140., 340.]);
    let target = at(&desk, cx, [200., 370.]);
    let saved = |cx: &mut VisualTestContext| {
        super::flush(&desk, cx);
        Book::load(&fs::read(&path).unwrap()).unwrap()
    };
    near(saved(cx).paper.ink[4].bounds().1, [240., 400.]);
    cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(target, MouseButton::Left, Modifiers::none());
    desk.update(cx, |s, _| {
        s.book.segments.push(Segment {
            text: "new transcript".into(),
            ..Default::default()
        });
        s.save();
    });
    near(saved(cx).paper.ink[4].bounds().0, [40., 280.]);
    cx.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
    near(saved(cx).paper.ink[4].bounds().0, [100., 310.]);
    cx.simulate_keystrokes("cmd-z");
    near(saved(cx).paper.ink[4].bounds().0, [40., 280.]);
    cx.simulate_keystrokes("cmd-shift-z");
    near(saved(cx).paper.ink[4].bounds().0, [100., 310.]);
    assert_eq!(saved(cx).segments.last().unwrap().text, "new transcript");
    let export = desk.update(cx, |s, _| s.export_to(dir.path()).unwrap());
    let svg = fs::read_to_string(export.with_file_name(format!(
        "{}-canvas.svg",
        export.file_stem().unwrap().to_str().unwrap()
    )))
    .unwrap();
    assert!(svg.contains("fill=\"#305cbd\" fill-opacity=\"0.2\""));
    assert!(svg.contains("stroke-width=\"4.5\""));
    cx.simulate_mouse_down(target, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(center, MouseButton::Left, Modifiers::none());
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_up(center, MouseButton::Left, Modifiers::none());
    near(saved(cx).paper.ink[4].bounds().0, [100., 310.]);
}

#[gpui::test]
fn text_block_can_move_wrap_and_recover_after_clear_and_retyping(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    cx.simulate_keystrokes("v");
    let label = super::audio_label(&desk, cx);
    let end = label + point(px(0.), px(110.));
    drag(cx, label, end);
    let handle = desk.read_with(cx, |s, _| {
        assert_eq!(s.selection, Some(Item::Block(1)));
        near(s.book.paper.blocks[1].at, [50., 275.]);
        let [w, h] = s.surface().sizes[&1];
        let r = s.surface().bounds.get();
        r.origin + point(r.size.width * 0.1 + px(w), px(275. + h / 2.))
    });
    let right = at(&desk, cx, [200., 290.]);
    drag(cx, handle, right);
    click(cx, "violet");
    let saved = |cx: &mut VisualTestContext| {
        super::flush(&desk, cx);
        Book::load(&fs::read(&path).unwrap()).unwrap()
    };
    let styled = saved(cx).paper.blocks[1].clone();
    assert!((styled.width.unwrap() - 150.).abs() < 0.1);
    assert_eq!(styled.color, 0x8040aa);
    cx.simulate_keystrokes("enter cmd-a backspace");
    assert_eq!(saved(cx).paper.blocks.len(), 3);
    cx.simulate_keystrokes("d a t a escape");
    let mut retyped = styled.clone();
    retyped.text = "data".into();
    assert_eq!(saved(cx).paper.blocks[1], retyped);
    cx.simulate_keystrokes("cmd-z");
    assert_eq!(saved(cx).paper.blocks[1], styled);
    cx.simulate_keystrokes("cmd-shift-z");
    assert_eq!(saved(cx).paper.blocks[1], retyped);
    cx.simulate_keystrokes("v");
    cx.simulate_click(end, Modifiers::none());
    cx.simulate_keystrokes("cmd-d");
    assert_eq!(saved(cx).paper.blocks[4].text, "data");
    cx.simulate_keystrokes("backspace cmd-z");
    assert_eq!(saved(cx).paper.blocks.len(), 5);
    cx.simulate_keystrokes("cmd-z t");
    cx.simulate_click(end, Modifiers::none());
    cx.simulate_keystrokes("a escape");
    desk.read_with(cx, |s, _| assert!(!s.history().can_redo()));
    assert_eq!(saved(cx).paper.blocks.len(), 4);
}

#[gpui::test]
fn drawing_tools_ignore_accidental_clicks_and_eraser_is_reversible(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("tools.cue.json"));
    let a = at(&desk, cx, [58., 271.]);
    let b = at(&desk, cx, [111., 300.]);
    cx.simulate_keystrokes("r");
    cx.simulate_click(a, Modifiers::none());
    desk.read_with(cx, |s, _| assert_eq!(s.book.paper.ink.len(), 4));
    cx.simulate_keystrokes("p");
    drag(cx, a, b);
    desk.read_with(cx, |s, _| assert_eq!(s.tool, Tool::Pen));
    cx.simulate_keystrokes("e");
    cx.simulate_click(a, Modifiers::none());
    desk.read_with(cx, |s, _| assert_eq!(s.book.paper.ink.len(), 4));
    cx.simulate_keystrokes("cmd-z");
    desk.read_with(cx, |s, _| assert_eq!(s.book.paper.ink[4].tool, Tool::Pen));
}

#[gpui::test]
fn shift_draws_circles_and_straight_arrows_in_screen_coordinates(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("circle.cue.json"));
    cx.simulate_resize(size(px(1320.), px(720.)));
    cx.run_until_parked();
    let a = at(&desk, cx, [50., 290.]);
    let b = a + point(px(130.), px(34.));
    for key in ["o", "a"] {
        cx.simulate_keystrokes(key);
        cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::shift());
        cx.simulate_mouse_move(b, MouseButton::Left, Modifiers::shift());
        cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::shift());
    }
    let circle = desk.read_with(cx, |s, _| s.book.paper.ink[4].bounds().1);
    let arrow = desk.read_with(cx, |s, _| s.book.paper.ink[5].bounds().1);
    let bottom_right = at(&desk, cx, circle) - a;
    let arrow_tip = at(&desk, cx, arrow) - a;
    assert!((bottom_right.x - bottom_right.y).abs() < px(0.1));
    assert!(arrow_tip.y.abs() < px(0.1));
    let inside = a + point(px(65.), px(65.));
    cx.simulate_click(inside, Modifiers::none());
    cx.simulate_keystrokes("shift-down left");
    let moved = desk.read_with(cx, |s, _| s.book.paper.ink[4].bounds().0);
    let delta = at(&desk, cx, moved) - a;
    near([delta.x.into(), delta.y.into()], [-1., 10.]);
}
