use super::{click, open_example};
use crate::board::Item;
use cue_notes::{Book, paper::Tool};
use gpui::{
    ClipboardItem, Image, ImageFormat, Modifiers, MouseButton, Pixels, Point, TestAppContext,
    VisualTestContext, point, px, size,
};
use gpui_component::WindowExt;
use std::{fs, io::Cursor, sync::Arc};

fn clipboard_picture(cx: &mut VisualTestContext, format: ImageFormat) {
    let mut buf = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(200, 100)
        .write_to(
            &mut buf,
            image::ImageFormat::from_mime_type(format.mime_type()).unwrap(),
        )
        .unwrap();
    let image = Image::from_bytes(format, buf.into_inner());
    cx.write_to_clipboard(ClipboardItem::new_image(&image));
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
}

#[gpui::test]
fn paste_move_proportional_resize_and_export(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("screenshots.cue.json");
    let (desk, cx) = open_example(cx, path.clone());
    cx.simulate_resize(size(px(1080.), px(720.)));
    cx.run_until_parked();
    clipboard_picture(cx, ImageFormat::Png);
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    desk.read_with(cx, |s, _| {
        assert_eq!(s.selection, Some(Item::Image(0)));
        assert_eq!(s.tool, Tool::Select);
        assert!(!s.follow);
    });
    let start = cx.debug_bounds("canvas-image-0").unwrap();
    assert_eq!(start.size, size(px(200.), px(100.)));
    let delta = point(px(50.), px(28.));
    drag(cx, start.center(), start.center() + delta);
    let moved = cx.debug_bounds("canvas-image-0").unwrap();
    assert!((moved.origin.x - start.origin.x - delta.x).abs() < px(1.));
    assert!((moved.origin.y - start.origin.y - delta.y).abs() < px(1.));
    let handle = point(moved.right(), moved.bottom());
    drag(cx, handle, handle + point(px(50.), px(10.)));
    let resized = cx.debug_bounds("canvas-image-0").unwrap();
    assert!(resized.size.width > moved.size.width);
    assert_eq!(resized.origin, moved.origin);
    assert!((resized.size.width - resized.size.height * 2.).abs() < px(1.));
    cx.simulate_resize(size(px(780.), px(720.)));
    cx.run_until_parked();
    let narrow = cx.debug_bounds("canvas-image-0").unwrap();
    assert!(narrow.size.width < resized.size.width);
    assert!((narrow.size.width - narrow.size.height * 2.).abs() < px(1.));
    super::flush(&desk, cx);
    let loaded = Book::load(&fs::read(&path).unwrap()).unwrap();
    desk.read_with(cx, |s, _| assert_eq!(loaded, s.book));
    let export = desk.update(cx, |s, _| s.export_to(dir.path()).unwrap());
    let name = format!(
        "{}-image-1.png",
        export.file_stem().unwrap().to_str().unwrap()
    );
    assert!(
        fs::read_to_string(&export)
            .unwrap()
            .contains(&format!("![圖片 1](<{name}>)"))
    );
    assert_eq!(
        fs::read(dir.path().join(name)).unwrap(),
        loaded.paper.images[0].bitmap.png()
    );
    assert_eq!(
        Book::load(&fs::read(export.with_extension("cue.json")).unwrap()).unwrap(),
        loaded
    );
    click(cx, "duplicate");
    desk.read_with(cx, |s, _| {
        let images = &s.book.paper.images;
        assert_eq!(images.len(), 2);
        assert!(Arc::ptr_eq(&images[0].bitmap, &images[1].bitmap));
    });
    click(cx, "delete");
    cx.simulate_keystrokes("cmd-z");
    desk.read_with(cx, |s, _| assert_eq!(s.book.paper.images.len(), 2));
    cx.simulate_keystrokes("cmd-shift-z");
    desk.read_with(cx, |s, _| assert_eq!(s.book.paper.images.len(), 1));
}

#[gpui::test]
fn tiff_paste_in_editor_and_toolbar_preserves_notes_and_managed_assets(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("current.json");
    let (desk, cx) = open_example(cx, path);
    let label = super::audio_label(&desk, cx);
    cx.simulate_click(label, Modifiers::none());
    cx.simulate_keystrokes("x cmd-a");
    clipboard_picture(cx, ImageFormat::Tiff);
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    super::flush(&desk, cx);
    desk.read_with(cx, |s, _| {
        assert!(s.editor.is_none());
        let book = s.library.load().unwrap();
        assert_eq!(book.paper.images.len(), 1);
        assert_eq!(book.paper.blocks.len(), 4);
        assert!(book.paper.blocks[1].text.contains('x'));
        assert_eq!(book.paper.images[0].bitmap.size(), [200, 100]);
    });
    cx.simulate_keystrokes("cmd-x");
    super::flush(&desk, cx);
    desk.read_with(cx, |s, _| {
        assert!(s.library.load().unwrap().paper.images.is_empty())
    });
    click(cx, "paste");
    cx.run_until_parked();
    super::flush(&desk, cx);
    desk.read_with(cx, |s, _| {
        assert_eq!(s.library.load().unwrap().paper.images.len(), 1)
    });
    cx.simulate_keystrokes("cmd-z cmd-shift-z");
    super::flush(&desk, cx);
    desk.read_with(cx, |s, _| {
        assert_eq!(s.library.load().unwrap().paper.images.len(), 1)
    });
}

#[gpui::test]
fn invalid_clipboard_picture_is_not_saved(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, cx) = open_example(cx, dir.path().join("bad.cue.json"));
    cx.write_to_clipboard(ClipboardItem::from(Image::from_bytes(
        ImageFormat::Png,
        vec![1, 2, 3],
    )));
    click(cx, "paste");
    cx.run_until_parked();
    cx.update(|w, cx| assert_eq!(w.notifications(cx).len(), 1));
    desk.read_with(cx, |s, _| {
        assert!(s.book.paper.images.is_empty() && !s.history().can_undo())
    });
}
