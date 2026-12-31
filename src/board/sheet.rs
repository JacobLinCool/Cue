use super::{Desk, Gesture, Item, gesture::Frame};
use crate::note_text;
use cue_notes::image_note::ImageNote;
use cue_notes::paper::{FILL_OPACITY, Stroke, Tool, XY};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, Paste};
use std::sync::Arc;

// Tie decoded textures to visible bitmaps. Switching notebooks or scrolling a
// large screenshot out of view releases the pixel buffer and metal atlas tile.
struct Texture {
    source: Arc<Image>,
    rendered: Option<Arc<RenderImage>>,
}

fn paint_image(image: &ImageNote, bounds: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
    let id = format!("note-image-{}", image.bitmap.digest());
    let texture = w.use_keyed_state(
        SharedString::from(id),
        cx,
        |w, cx: &mut Context<Texture>| {
            cx.on_release_in(w, |this, w, cx| {
                this.source.clone().remove_asset(cx);
                if let Some(data) = this.rendered.take() {
                    cx.drop_image(data, Some(w));
                }
            })
            .detach();
            Texture {
                source: Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    image.bitmap.png().to_vec(),
                )),
                rendered: None,
            }
        },
    );
    let cached = texture.read(cx);
    let data = if let Some(data) = cached.rendered.as_ref() {
        Arc::clone(data)
    } else {
        let Some(data) = cached.source.clone().use_render_image(w, cx) else {
            w.paint_quad(fill(bounds, rgb(0xe6eeeb)));
            return;
        };
        texture.update(cx, |cache, _| cache.rendered = Some(data.clone()));
        data
    };
    let _ = w.paint_image(bounds, Default::default(), data, 0, false);
}

fn paint_sheet(
    bounds: Bounds<Pixels>,
    images: &[ImageNote],
    desk: &WeakEntity<Desk>,
    canvas: usize,
    w: &mut Window,
    cx: &mut App,
) {
    let clip = w.content_mask().bounds.intersect(&bounds);
    let top = f32::from(clip.top() - bounds.top());
    let bottom = f32::from(clip.bottom() - bounds.top());
    // Anchor the grid to the document, but only draw the visible rows.
    let mut y = (top / 24.).floor() * 24. + 12.;
    while y < bottom {
        let mut x = 12.;
        while x < f32::from(bounds.size.width) {
            let pos = bounds.origin + point(px(x), px(y));
            w.paint_quad(fill(
                Bounds::new(pos, size(px(1.5), px(1.5))),
                rgb(0xd7e3df),
            ));
            x += 24.;
        }
        y += 24.;
    }
    let scale = f32::from(bounds.size.width) / 500.;
    for image in images {
        let [x, y] = image.at;
        let rect = Bounds::new(
            bounds.origin + point(px(x * scale), px(y)),
            size(px(image.width * scale), px(image.height(scale))),
        );
        if rect.intersects(&clip) {
            paint_image(image, rect, w, cx);
        }
    }
    let Some(desk) = desk.upgrade() else {
        return;
    };
    let desk = desk.read(cx);
    let mut paint = |s: &Stroke| {
        let (lo, hi) = s.bounds();
        if hi[1] < top - 18. || lo[1] > bottom + 18. {
            return;
        }
        let path = s.path();
        let build = |mut builder: PathBuilder| {
            for (i, [x, y]) in path.iter().copied().enumerate() {
                let p = bounds.origin + point(bounds.size.width * (x / 500.), px(y));
                if i == 0 {
                    builder.move_to(p)
                } else {
                    builder.line_to(p)
                }
            }
            if s.can_fill() {
                builder.close();
            }
            builder.build()
        };
        if s.filled
            && s.can_fill()
            && let Ok(fill) = build(PathBuilder::fill())
        {
            w.paint_path(fill, Hsla::from(rgb(s.color)).opacity(FILL_OPACITY));
        }
        if let Ok(line) = build(PathBuilder::stroke(px(s.width))) {
            w.paint_path(line, rgb(s.color));
        }
    };
    for i in 0..desk.book.canvas(canvas).ink.len() {
        paint(desk.visible_stroke(canvas, i));
    }
    if canvas == desk.canvas
        && let Some(Gesture::Draw(stroke)) = &desk.gesture
    {
        paint(stroke);
    }
}

fn outline(frame: Frame, text: bool) -> Div {
    let [x, y] = frame.min;
    let [right, bottom] = frame.max;
    let color = rgb(0x2774cd);
    let mut overlay = div().absolute().inset_0().child(
        div()
            .absolute()
            .top(px(y))
            .left(relative(x / 500.))
            .w(relative((right - x) / 500.))
            .h(px(bottom - y))
            .border_1()
            .border_color(Hsla::from(color).opacity(0.65)),
    );
    for (i, [hx, hy]) in frame.handles {
        let cursor = if text {
            CursorStyle::ResizeLeftRight
        } else if i == 0 || i == 2 {
            CursorStyle::ResizeUpLeftDownRight
        } else {
            CursorStyle::ResizeUpRightDownLeft
        };
        overlay = overlay.child(
            div()
                .absolute()
                .left(relative(hx / 500.))
                .top(px(hy))
                .ml(px(-4.5))
                .mt(px(-4.5))
                .size(px(9.))
                .rounded(px(2.))
                .border_1()
                .border_color(color)
                .bg(rgb(0xffffff))
                .cursor(cursor),
        );
    }
    overlay
}

impl Desk {
    pub(crate) fn sheet(
        &self,
        index: usize,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Only the canvas in use has a selection, a gesture or an open editor.
        let active = index == self.canvas;
        let paper = self.book.canvas(index);
        let selection = self.selection.filter(|_| active);
        let gesture = self.gesture.as_ref().filter(|_| active);
        let surface_bounds = self.surfaces[index].bounds.clone();
        let desk = cx.weak_entity();
        let mut h = 100f32;
        for i in 0..paper.ink.len() {
            h = h.max(self.visible_stroke(index, i).bottom() + 150.);
        }
        if let Some(Gesture::Draw(stroke)) = gesture {
            h = h.max(stroke.bottom() + 150.);
        }
        let scale = self.scale_of(index);
        let images = (0..paper.images.len())
            .map(|i| self.visible_image(index, i).clone())
            .collect::<Vec<_>>();
        for image in &images {
            h = h.max(image.at[1] + image.height(scale) + 150.);
        }
        let watch_width = !images.is_empty();
        let invalidate = desk.clone();
        let text_mode = self.tool == Tool::Text;
        let surface = div()
            .absolute()
            .inset_0()
            .cursor(match self.tool {
                Tool::Text => CursorStyle::IBeam,
                Tool::Select if gesture.is_some() => CursorStyle::ClosedHand,
                Tool::Select => CursorStyle::Arrow,
                _ => CursorStyle::Crosshair,
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    s.activate(index, cx);
                    s.press(e, w, cx);
                }),
            );
        let mut right = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .min_w_0()
            .border_l_1()
            .border_color(rgb(0xdfe7e4))
            .bg(rgb(0xfbfcfb))
            .child(
                canvas(
                    move |b, w, cx| {
                        let old = surface_bounds.replace(b);
                        if watch_width && old.size.width != b.size.width {
                            let invalidate = invalidate.clone();
                            w.defer(cx, move |_, cx| {
                                let _ = invalidate.update(cx, |_, cx| cx.notify());
                            });
                        }
                    },
                    move |b, _, w, cx| paint_sheet(b, &images, &desk, index, w, cx),
                )
                .absolute()
                .inset_0(),
            )
            .child(surface);
        if self.tool == Tool::Select {
            for i in 0..paper.images.len() {
                let image = self.visible_image(index, i);
                right = right.child(
                    div()
                        .absolute()
                        .debug_selector(move || format!("canvas-image-{i}"))
                        .top(px(image.at[1]))
                        .left(relative(image.at[0] / 500.))
                        .w(relative(image.width / 500.))
                        .h(px(image.height(scale)))
                        .cursor(if gesture.is_some() {
                            CursorStyle::ClosedHand
                        } else {
                            CursorStyle::OpenHand
                        }),
                );
            }
        }
        if text_mode && !(active && self.editor.is_some()) && paper.is_empty() {
            let hint = if cfg!(target_os = "macos") {
                t!(
                    "點一下寫筆記，或按 ⌘V 貼上圖片、文字與連結。",
                    "Click to write, or press ⌘V to paste images, text and links."
                )
            } else {
                t!(
                    "點一下寫筆記，或按 Ctrl+V 貼上圖片、文字與連結。",
                    "Click to write, or press Ctrl+V to paste images, text and links."
                )
            };
            right = right.child(
                div()
                    .absolute()
                    .top_5()
                    .left_5()
                    .right_5()
                    .text_color(rgb(0x657a73))
                    .child(hint),
            );
        }
        // Text blocks far from the viewport are skipped once measured, like
        // transcript rows. Their sizes stay known for hit tests and paste spacing.
        let top = f32::from(-self.scroll.offset().y);
        let viewport = f32::from(self.scroll.bounds().size.height);
        let margin = viewport.max(400.);
        let count = paper.blocks.len();
        let editor = self.editor.as_ref().filter(|_| active);
        let empty = editor.filter(|e| e.block.text.is_empty());
        let blocks = (0..count)
            .map(|i| self.visible_block(index, i))
            .chain(empty.map(|e| &e.block));
        for (key, block) in blocks.enumerate() {
            let editing = editor.filter(|e| {
                if e.block.text.is_empty() {
                    key == count
                } else {
                    key == e.slot
                }
            });
            let [x, y] = block.at;
            let measured = self.surfaces[index]
                .sizes
                .get(&key)
                .copied()
                .unwrap_or([0., 32.]);
            h = h.max(y + measured[1] + 150.);
            let far = y + measured[1] < top - margin || y > top + viewport + margin;
            if far
                && editing.is_none()
                && selection != Some(Item::Block(key))
                && self.surfaces[index].sizes.contains_key(&key)
            {
                continue;
            }
            let weak = cx.weak_entity();
            let mut cell = div()
                .absolute()
                .top(px(y))
                .left(relative(x / 500.))
                .text_color(rgb(block.color))
                .max_w(relative(1. - x / 500.))
                .when_some(block.width, |d, width| d.w(relative(width / 500.)))
                .when(editing.is_some() && block.width.is_none(), |d| {
                    d.right(px(3.))
                })
                .when(text_mode, |d| d.block_mouse_except_scroll())
                .on_children_prepainted(move |bounds, w, cx| {
                    if let Some(child) = bounds.first() {
                        let actual: XY = [child.size.width.into(), child.size.height.into()];
                        if actual[1] > 0.
                            && ((actual[0] - measured[0]).abs() > 0.5
                                || (actual[1] - measured[1]).abs() > 0.5)
                        {
                            let weak = weak.clone();
                            w.defer(cx, move |_, cx| {
                                let _ = weak.update(cx, |s, cx| {
                                    if let Some(surface) = s.surfaces.get_mut(index) {
                                        surface.sizes.insert(key, actual);
                                        cx.notify();
                                    }
                                });
                            });
                        }
                    }
                });
            if let Some(editor) = editing {
                // Intercept image paste before the plain-text input replaces
                // a selection with an empty string. Other pastes stay native.
                cell = cell
                    .capture_action(cx.listener(|s, _: &Paste, w, cx| {
                        if s.paste_clipboard_image(w, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .child(Input::new(&editor.field).appearance(false));
            } else {
                let content = note_text::render(block.text.clone(), text_mode);
                cell = cell.child(
                    div()
                        .px(px(note_text::PADDING_X))
                        .py(px(note_text::PADDING_Y))
                        .line_height(px(note_text::LINE_HEIGHT))
                        .child(content)
                        .id(("block", key))
                        .when(self.tool == Tool::Select, |d| {
                            d.cursor(CursorStyle::OpenHand)
                        })
                        .when(text_mode, |d| {
                            d.cursor_text().on_click(cx.listener(move |s, _, w, cx| {
                                s.activate(index, cx);
                                s.edit(s.paper().blocks[key].clone(), key, w, cx)
                            }))
                        }),
                );
            }
            right = right.child(cell);
        }
        if active && let Some(frame) = self.selection_frame() {
            right = right.child(outline(frame, matches!(selection, Some(Item::Block(_)))));
        }
        div()
            .id(("paper", index))
            .w(width)
            .flex_shrink_0()
            .flex()
            .min_h(px(h))
            .child(right)
    }
}
