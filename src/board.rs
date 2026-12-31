mod gesture;
mod history;
mod sheet;

use super::{Desk, canvas_tools, note_text};
use cue_notes::{
    image_note::ImageNote,
    paper::{Block, Stroke, Tool, XY},
};
use gpui::{prelude::*, *};
use gpui_component::{
    WindowExt,
    input::{InputEvent, InputState},
};
pub(crate) use history::History;
use history::{Change, Edit};

/// Between notes added beside the transcript. A line of text is almost as high
/// as a row there, so more space would push notes away from their sentences.
const NOTE_GAP: f32 = 2.;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Item {
    Ink(usize),
    Block(usize),
    Image(usize),
}

pub(crate) enum Gesture {
    Draw(Stroke),
    Transform {
        start: XY,
        handle: Option<usize>,
        preview: Option<Object>,
    },
}

pub(crate) enum Object {
    Ink(Stroke),
    Text(Block),
    Image(ImageNote),
}

/// What the window keeps for each canvas of the open note.
#[derive(Default)]
pub(crate) struct Surface {
    pub bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    pub sizes: std::collections::HashMap<usize, XY>,
    pub history: History,
}

pub(crate) struct NoteEditor {
    field: Entity<InputState>,
    slot: usize,
    block: Block,
}

impl Desk {
    pub(super) fn end_editor(&mut self) {
        self.surfaces[self.canvas].history.end_typing();
        self.editor = None;
    }

    pub(super) fn choose_tool(&mut self, tool: Tool, w: &mut Window, cx: &mut Context<Self>) {
        self.end_editor();
        self.gesture = None;
        self.selection = None;
        self.tool = tool;
        self.follow = false;
        w.focus(&self.canvas_focus);
        cx.notify();
    }

    pub(super) fn canvas_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if key == "escape" {
            let tool = if self.editor.is_some() {
                Tool::Text
            } else {
                Tool::Select
            };
            self.choose_tool(tool, w, cx);
            cx.stop_propagation();
            return;
        }
        if self.editor.is_some() || !self.canvas_focus.is_focused(w) || self.gesture.is_some() {
            return;
        }
        if !self.canvas_open() {
            return;
        }
        let modifiers = e.keystroke.modifiers;
        if modifiers.alt {
            return;
        }
        if modifiers.platform || modifiers.control {
            match key {
                "z" if modifiers.shift => self.redo_paper(w, cx),
                "z" => self.undo_paper(w, cx),
                "v" => self.paste(w, cx),
                "d" => self.duplicate(cx),
                "c" | "x" => {
                    let data = match self.selection {
                        Some(Item::Block(i)) => {
                            ClipboardItem::new_string(self.paper().blocks[i].text.clone())
                        }
                        Some(Item::Image(i)) => ClipboardItem::from(Image::from_bytes(
                            ImageFormat::Png,
                            self.paper().images[i].bitmap.png().to_vec(),
                        )),
                        _ => return,
                    };
                    cx.write_to_clipboard(data);
                    if key == "x" {
                        self.delete_selected(cx);
                    }
                }
                _ => return,
            }
        } else if let Some(tool) = canvas_tools::tool_for_key(key) {
            self.choose_tool(tool, w, cx);
        } else {
            match key {
                "backspace" | "delete" => self.delete_selected(cx),
                "enter" => self.edit_selected(w, cx),
                "left" | "right" | "up" | "down" => {
                    let Some(item) = self.selection else { return };
                    let step = if modifiers.shift { 10. } else { 1. };
                    let delta = match key {
                        "left" => [-step / self.x_scale(), 0.],
                        "right" => [step / self.x_scale(), 0.],
                        "up" => [0., -step],
                        _ => [0., step],
                    };
                    self.replace_selected(self.transformed(item, delta, None), cx);
                }
                _ => return,
            }
        }
        cx.stop_propagation();
    }

    pub(super) fn paste(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let item = cx.read_from_clipboard();
        let text = item.as_ref().and_then(ClipboardItem::text);
        if let Some(image) = item.and_then(clipboard_image) {
            self.paste_image(image, w, cx);
            return;
        }
        let Some(text) = text.filter(|s| !s.trim().is_empty()) else {
            w.push_notification(
                t!(
                    "剪貼簿裡沒有可貼上的文字、網址或圖片。",
                    "The clipboard has no text, link or image to paste."
                ),
                cx,
            );
            return;
        };
        let x = 18.;
        let Some([_, height]) = self.measure(self.canvas, x, &text, w) else {
            w.push_notification(
                t!(
                    "無法排版剪貼簿中的文字。",
                    "Could not lay out the text from the clipboard."
                ),
                cx,
            );
            return;
        };
        self.choose_tool(Tool::Text, w, cx);
        let y = self.paste_y(height);
        let mut block = Block::new([x, y], text);
        block.color = self.color;
        let i = self.paper().blocks.len();
        self.commit(Edit::Text(Change::new(i, None, Some(block))), cx);
    }

    /// Paste an image if the clipboard has one. Fields handle text themselves.
    pub(super) fn paste_clipboard_image(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let image = cx.read_from_clipboard().and_then(clipboard_image);
        let found = image.is_some();
        if let Some(image) = image {
            self.paste_image(image, w, cx);
        }
        found
    }

    fn paste_image(&mut self, bytes: Vec<u8>, w: &mut Window, cx: &mut Context<Self>) {
        let target = self.library.active_path();
        let canvas = self.canvas;
        let scale = self.x_scale();
        let viewport = f32::from(self.scroll.bounds().size.height);
        let decode = cx
            .background_executor()
            .spawn(async move { ImageNote::from_clipboard(bytes, scale, viewport) });
        cx.spawn_in(w, async move |this, cx| {
            let decoded = decode.await;
            let _ = this.update_in(cx, |s, w, cx| {
                // Never attach a late clipboard result to a different notebook.
                if s.library.active_path() != target || s.unavailable {
                    return;
                }
                let mut image = match decoded {
                    Ok(img) => img,
                    Err(error) => {
                        w.push_notification(error, cx);
                        return;
                    }
                };
                if !s.book.layout.open_canvases().any(|c| c == canvas) {
                    w.push_notification(
                        t!(
                            "畫布已收合，圖片沒有貼上。",
                            "The canvas is folded, so the image was not pasted."
                        ),
                        cx,
                    );
                    return;
                }
                s.activate(canvas, cx);
                let i = s.paper().images.len();
                let height = image.height(s.x_scale());
                if s.settings.is_none() && s.manager.is_none() {
                    s.choose_tool(Tool::Select, w, cx);
                    s.selection = Some(Item::Image(i));
                }
                image.at[1] = s.paste_y(height);
                s.commit(Edit::Image(Change::new(i, None, Some(image))), cx);
            });
        })
        .detach();
    }

    /// The size on screen of a new text block, counting wrapped lines.
    fn measure(&self, canvas: usize, x: f32, text: &str, w: &Window) -> Option<XY> {
        let width = (500. - x) * self.scale_of(canvas) - 2. * note_text::PADDING_X;
        let style = w.text_style();
        let lines = w
            .text_system()
            .shape_text(
                text.to_owned().into(),
                style.font_size.to_pixels(w.rem_size()),
                &[style.to_run(text.len())],
                Some(px(width.max(1.))),
                None,
            )
            .ok()?;
        let mut size = [0f32, 0.];
        for line in &lines {
            let line = line.size(px(note_text::LINE_HEIGHT));
            size[0] = size[0].max(line.width.into());
            size[1] += f32::from(line.height);
        }
        Some([
            size[0] + 2. * note_text::PADDING_X,
            size[1] + 2. * note_text::PADDING_Y,
        ])
    }

    /// The first open space from `y` down, `gap` away from everything else, for
    /// something this high that spans the canvas from `left` to `right`. `skip`
    /// is a block that does not count.
    fn free_y(
        &self,
        canvas: usize,
        mut y: f32,
        height: f32,
        gap: f32,
        [left, right]: XY,
        skip: Option<usize>,
    ) -> f32 {
        let paper = self.book.canvas(canvas);
        let scale = self.scale_of(canvas);
        let sizes = &self.surfaces[canvas].sizes;
        let mut occupied = paper
            .blocks
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != skip)
            .map(|(i, b)| {
                let [width, height] = sizes.get(&i).copied().unwrap_or([80., 32.]);
                let width = b.width.unwrap_or(width / scale);
                (b.at, [b.at[0] + width, b.at[1] + height])
            })
            .chain(paper.ink.iter().map(Stroke::bounds))
            .chain(paper.images.iter().map(|img| {
                let corners = img.corners(scale);
                (corners[0], corners[2])
            }))
            .filter(|(min, max)| min[0] <= right && max[0] >= left)
            .map(|(min, max)| (min[1], max[1]))
            .collect::<Vec<_>>();
        occupied.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (start, end) in occupied {
            if start > y + height + gap {
                break;
            }
            y = y.max(end + gap);
        }
        y
    }

    /// Add a note level with `y`, or below what is there already. The
    /// transcript keeps following, as people go on listening.
    pub(super) fn add_note(
        &mut self,
        canvas: usize,
        y: Option<f32>,
        text: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> (usize, Block) {
        self.end_editor();
        let x = 18.;
        let [width, height] = self.measure(canvas, x, &text, w).unwrap_or([400., 32.]);
        let across = [x, x + width / self.scale_of(canvas)];
        let y = y.unwrap_or(18. - f32::from(self.scroll.offset().y));
        let mut block = Block::new(
            [x, self.free_y(canvas, y, height, NOTE_GAP, across, None)],
            text,
        );
        block.color = self.color;
        let i = self.book.canvas(canvas).blocks.len();
        self.surfaces[canvas].history.apply(
            self.book.canvas_mut(canvas),
            Edit::Text(Change::new(i, None, Some(block.clone()))),
        );
        self.save();
        cx.notify();
        (i, block)
    }

    /// Bring a note that was just added level with `y`, unless it was touched.
    pub(super) fn move_note(
        &mut self,
        canvas: usize,
        (i, block): (usize, Block),
        y: f32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.gesture.is_some() {
            return false;
        }
        let x = block.at[0];
        let [width, height] = (self.measure(canvas, x, &block.text, w)).unwrap_or([400., 32.]);
        let across = [x, x + width / self.scale_of(canvas)];
        let y = self.free_y(canvas, y, height, NOTE_GAP, across, Some(i));
        let moved =
            self.surfaces[canvas]
                .history
                .move_added(self.book.canvas_mut(canvas), i, &block, y);
        if moved {
            self.save();
            cx.notify();
        }
        moved
    }

    fn paste_y(&self, height: f32) -> f32 {
        // Open space below nearby objects, even when the timeline is scrolled.
        let top = f32::from(-self.scroll.offset().y);
        let y = self.free_y(self.canvas, top + 18., height, 10., [0., 500.], None);
        let viewport = f32::from(self.scroll.bounds().size.height);
        if y + height + 10. > top + viewport {
            let offset = (y + height + 10. - viewport).min(y - 18.);
            self.scroll.set_offset(point(px(0.), px(-offset.max(0.))));
        }
        y
    }

    pub(super) fn put(&mut self, p: XY, w: &mut Window, cx: &mut Context<Self>) {
        let at = [(p[0] - 8.).clamp(0., 405.), (p[1] - 15.).max(0.)];
        let mut block = Block::new(at, String::new());
        block.color = self.color;
        self.edit(block, self.paper().blocks.len(), w, cx);
    }

    pub(super) fn edit_selected(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(Item::Block(i)) = self.selection {
            self.edit(self.paper().blocks[i].clone(), i, w, cx);
        }
    }

    fn edit(&mut self, block: Block, slot: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.choose_tool(Tool::Text, w, cx);
        self.color = block.color;
        let field = cx.new(|cx| {
            InputState::new(w, cx)
                .auto_grow(1, 1000)
                .placeholder(t!("寫下筆記…", "Write a note…"))
                .default_value(block.text.clone())
        });
        cx.subscribe(&field, |s, field, event: &InputEvent, cx| {
            if !s.editor.as_ref().is_some_and(|e| e.field == field) {
                return;
            }
            match event {
                InputEvent::Change => {
                    let text = field.read(cx).value().to_string();
                    s.update_editor(|b| b.text = text);
                }
                InputEvent::Blur => s.end_editor(),
                InputEvent::Focus => s.follow = false,
                _ => return,
            }
            cx.notify();
        })
        .detach();
        self.editor = Some(NoteEditor {
            field: field.clone(),
            slot,
            block,
        });
        field.update(cx, |n, cx| n.focus(w, cx));
        cx.notify();
    }

    fn update_editor(&mut self, update: impl FnOnce(&mut Block)) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let present = |b: &Block| (!b.text.is_empty()).then(|| b.clone());
        let before = present(&editor.block);
        update(&mut editor.block);
        let after = present(&editor.block);
        if before == after {
            return;
        }
        if before.is_some() != after.is_some() {
            self.surfaces[self.canvas].sizes.clear();
        }
        self.surfaces[self.canvas].history.type_block(
            self.book.canvas_mut(self.canvas),
            Change::new(editor.slot, before, after),
        );
        self.follow = false;
        self.save();
    }

    fn commit(&mut self, edit: Edit, cx: &mut Context<Self>) {
        self.surfaces[self.canvas]
            .history
            .apply(self.book.canvas_mut(self.canvas), edit);
        self.follow = false;
        self.save();
        cx.notify();
    }

    pub(super) fn undo_paper(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.history().can_undo() {
            return;
        }
        self.choose_tool(self.tool, w, cx);
        self.surfaces[self.canvas]
            .history
            .undo(self.book.canvas_mut(self.canvas));
        self.surfaces[self.canvas].sizes.clear();
        self.save();
    }

    pub(super) fn redo_paper(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.history().can_redo() {
            return;
        }
        self.choose_tool(self.tool, w, cx);
        self.surfaces[self.canvas]
            .history
            .redo(self.book.canvas_mut(self.canvas));
        self.surfaces[self.canvas].sizes.clear();
        self.save();
    }

    pub(super) fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.selection.take() else {
            return;
        };
        let paper = self.book.canvas(self.canvas);
        let edit = match item {
            Item::Ink(i) => Edit::Ink(Change::new(i, Some(paper.ink[i].clone()), None)),
            Item::Image(i) => Edit::Image(Change::new(i, Some(paper.images[i].clone()), None)),
            Item::Block(i) => {
                self.surfaces[self.canvas].sizes.clear();
                Edit::Text(Change::new(i, Some(paper.blocks[i].clone()), None))
            }
        };
        self.commit(edit, cx);
    }

    pub(super) fn duplicate(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.selection else { return };
        let paper = self.paper();
        let copy = self.transformed(item, [18., 36.], None);
        let (new_item, edit) = match copy {
            Object::Ink(s) => {
                let i = paper.ink.len();
                (Item::Ink(i), Edit::Ink(Change::new(i, None, Some(s))))
            }
            Object::Image(image) => {
                let i = paper.images.len();
                (
                    Item::Image(i),
                    Edit::Image(Change::new(i, None, Some(image))),
                )
            }
            Object::Text(b) => {
                let i = paper.blocks.len();
                (Item::Block(i), Edit::Text(Change::new(i, None, Some(b))))
            }
        };
        self.selection = Some(new_item);
        self.commit(edit, cx);
    }

    fn replace_selected(&mut self, object: Object, cx: &mut Context<Self>) {
        let paper = self.paper();
        let edit = match (self.selection, object) {
            (Some(Item::Ink(i)), Object::Ink(s)) if paper.ink[i] != s => {
                Edit::Ink(Change::new(i, Some(paper.ink[i].clone()), Some(s)))
            }
            (Some(Item::Image(i)), Object::Image(img)) if paper.images[i] != img => {
                Edit::Image(Change::new(i, Some(paper.images[i].clone()), Some(img)))
            }
            (Some(Item::Block(i)), Object::Text(b)) if paper.blocks[i] != b => {
                Edit::Text(Change::new(i, Some(paper.blocks[i].clone()), Some(b)))
            }
            _ => return,
        };
        self.commit(edit, cx);
    }

    pub(super) fn set_color(&mut self, color: u32, cx: &mut Context<Self>) {
        match self.selection {
            Some(Item::Image(_)) => (),
            Some(Item::Ink(i)) => self.replace_selected(
                Object::Ink(Stroke {
                    color,
                    ..self.paper().ink[i].clone()
                }),
                cx,
            ),
            Some(Item::Block(i)) => self.replace_selected(
                Object::Text(Block {
                    color,
                    ..self.paper().blocks[i].clone()
                }),
                cx,
            ),
            None => {
                self.color = color;
                self.update_editor(|b| b.color = color);
                cx.notify();
            }
        }
    }

    pub(super) fn set_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if let Some(Item::Ink(i)) = self.selection {
            self.replace_selected(
                Object::Ink(Stroke {
                    width,
                    ..self.paper().ink[i].clone()
                }),
                cx,
            );
        } else {
            self.stroke_width = width;
            cx.notify();
        }
    }

    pub(super) fn toggle_fill(&mut self, cx: &mut Context<Self>) {
        if let Some(Item::Ink(i)) = self.selection {
            let mut s = self.paper().ink[i].clone();
            if s.can_fill() {
                s.filled = !s.filled;
                self.replace_selected(Object::Ink(s), cx);
            }
        } else {
            self.filled = !self.filled;
            cx.notify();
        }
    }
}

fn clipboard_image(item: ClipboardItem) -> Option<Vec<u8>> {
    item.into_entries().find_map(|entry| match entry {
        ClipboardEntry::Image(image) => Some(image.bytes),
        _ => None,
    })
}
