use super::{Desk, click, open_example};
use cue_notes::{Book, paper::Tool};
use gpui::{
    ClipboardItem, Entity, Modifiers, Pixels, Point, TestAppContext, VisualTestContext, point, px,
};
use std::fs;

fn first_character(desk: &Entity<Desk>, cx: &mut VisualTestContext) -> Point<Pixels> {
    desk.read_with(cx, |s, _| {
        let bounds = s.surface().bounds.get();
        let [x, y] = s.book.paper.blocks.last().unwrap().at;
        let pos = bounds.origin + point(bounds.size.width * (x / 500.) + px(13.), px(y + 16.));
        assert!(
            s.scroll.bounds().contains(&pos),
            "pasted note must be visible"
        );
        pos
    })
}

#[gpui::test]
fn toolbar_paste_keeps_plain_text_and_links_open_only_in_text_mode(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    let count = desk.read_with(cx, |s, _| s.book.paper.blocks.len());
    let url = "https://example.org/a_(b)?x=1&y=2";
    let text = format!("資料來源\n{url}。");
    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
    click(cx, "paste");

    desk.read_with(cx, |s, _| {
        assert_eq!(s.tool, Tool::Text);
        assert!(s.editor.is_none());
        assert!(s.selection.is_none());
        assert_eq!(s.book.paper.blocks.len(), count + 1);
        assert_eq!(s.book.paper.blocks[count].text, text);
    });
    super::flush(&desk, cx);
    let export = desk.update(cx, |s, _| s.export_to(dir.path()).unwrap());
    for file in [path, export.with_extension("cue.json")] {
        let book = Book::load(&fs::read(file).unwrap()).unwrap();
        assert_eq!(book.paper.blocks[count].text, text);
    }
    let markdown = fs::read_to_string(export).unwrap();
    assert!(markdown.contains(&format!("資料來源\n<{url}>。")));

    let second_line = point(px(0.), px(24.));
    click(cx, "select");
    let link = first_character(&desk, cx) + second_line;
    cx.simulate_click(link, Modifiers::none());
    assert_eq!(cx.opened_url(), None);
    desk.read_with(cx, |s, _| assert!(s.editor.is_none()));

    click(cx, "type");
    let label = first_character(&desk, cx);
    cx.simulate_click(label + second_line, Modifiers::none());
    assert_eq!(cx.opened_url().as_deref(), Some(url));
    desk.read_with(cx, |s, _| assert!(s.editor.is_none()));

    cx.simulate_click(label, Modifiers::none());
    cx.simulate_keystrokes("z");
    desk.read_with(cx, |s, _| {
        assert!(s.editor.is_some());
        assert_eq!(s.book.paper.blocks.len(), count + 1);
        let edited = &s.book.paper.blocks[count].text;
        assert!(edited.contains('z'));
        assert_eq!(edited.replacen('z', "", 1), text);
    });
}

#[gpui::test]
fn keyboard_paste_respects_canvas_and_editor_focus_and_ignores_non_web_links(
    cx: &mut TestAppContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    click(cx, "select");
    let (count, view) = desk.read_with(cx, |s, _| (s.book.paper.blocks.len(), s.scroll.bounds()));
    let blank = point(view.right() - px(100.), view.bottom() - px(100.));
    cx.simulate_click(blank, Modifiers::none());
    let text = "file:///tmp/note.txt\nhttps://example.org";
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
    cx.simulate_keystrokes("cmd-v");
    desk.read_with(cx, |s, _| {
        assert_eq!(s.tool, Tool::Text);
        assert!(s.editor.is_none());
        assert!(s.selection.is_none());
        assert_eq!(s.book.paper.blocks.len(), count + 1);
        assert_eq!(s.book.paper.blocks[count].text, text);
    });
    let file_link = first_character(&desk, cx);
    cx.simulate_click(file_link, Modifiers::none());
    assert_eq!(cx.opened_url(), None);
    desk.read_with(cx, |s, _| assert!(s.editor.is_some()));

    let replacement = "參考 http://example.org";
    cx.write_to_clipboard(ClipboardItem::new_string(replacement.into()));
    cx.simulate_keystrokes("cmd-a cmd-v");
    super::flush(&desk, cx);
    let saved = Book::load(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved.paper.blocks.len(), count + 1);
    assert_eq!(saved.paper.blocks[count].text, replacement);
    assert_eq!(cx.opened_url(), None);
}

#[gpui::test]
fn a_long_web_link_wraps_and_is_still_editable_on_a_narrow_canvas(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("long.cue.json"));
    cx.simulate_resize(gpui::size(px(540.), px(720.)));
    cx.run_until_parked();
    let url = format!("https://example.org/{}", "abcdef".repeat(22));
    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
    cx.simulate_keystrokes("cmd-v");
    let first = first_character(&desk, cx);
    desk.read_with(cx, |s, _| {
        let [w, h] = s.surface().sizes[&4];
        assert!(
            w <= f32::from(s.surface().bounds.get().size.width) && h > 50.,
            "{w} x {h}"
        );
    });
    cx.simulate_click(first + point(px(10.), px(24.)), Modifiers::none());
    assert_eq!(cx.opened_url().as_deref(), Some(url.as_str()));
    cx.simulate_keystrokes("v");
    cx.simulate_click(first, Modifiers::none());
    click(cx, "edit-block");
    cx.simulate_keystrokes("cmd-a o k escape");
    desk.read_with(cx, |s, _| assert_eq!(s.book.paper.blocks[4].text, "ok"));
}

#[gpui::test]
fn empty_clipboard_keeps_the_selection_and_notifies_the_user(cx: &mut TestAppContext) {
    use gpui_component::WindowExt;
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("empty.cue.json"));
    click(cx, "select");
    let label = super::audio_label(&desk, cx);
    cx.simulate_click(label, Modifiers::none());
    cx.write_to_clipboard(ClipboardItem::new_string("   ".into()));
    click(cx, "paste");
    cx.update(|w, cx| assert_eq!(w.notifications(cx).len(), 1));
    desk.read_with(cx, |s, _| {
        assert_eq!(s.book.paper.blocks.len(), 4);
        assert!(s.selection.is_some() && !s.history().can_undo());
    });
}
