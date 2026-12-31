use super::{Change, Desk, Edit, Gesture, Item, Object};
use cue_notes::{
    image_note::ImageNote,
    paper::{Block, Stroke, Tool, XY},
};
use gpui::{Context, MouseDownEvent, Window, px};

pub(super) struct Frame {
    pub min: XY,
    pub max: XY,
    pub handles: Vec<(usize, XY)>,
}

impl Desk {
    pub(super) fn visible_stroke(&self, canvas: usize, i: usize) -> &Stroke {
        if canvas == self.canvas
            && self.selection == Some(Item::Ink(i))
            && let Some(Gesture::Transform {
                preview: Some(Object::Ink(s)),
                ..
            }) = &self.gesture
        {
            s
        } else {
            &self.book.canvas(canvas).ink[i]
        }
    }

    pub(super) fn visible_block(&self, canvas: usize, i: usize) -> &Block {
        if canvas == self.canvas
            && self.selection == Some(Item::Block(i))
            && let Some(Gesture::Transform {
                preview: Some(Object::Text(b)),
                ..
            }) = &self.gesture
        {
            b
        } else {
            &self.book.canvas(canvas).blocks[i]
        }
    }

    pub(super) fn visible_image(&self, canvas: usize, i: usize) -> &ImageNote {
        if canvas == self.canvas
            && self.selection == Some(Item::Image(i))
            && let Some(Gesture::Transform {
                preview: Some(Object::Image(image)),
                ..
            }) = &self.gesture
        {
            image
        } else {
            &self.book.canvas(canvas).images[i]
        }
    }

    pub(super) fn x_scale(&self) -> f32 {
        self.scale_of(self.canvas)
    }

    pub(super) fn scale_of(&self, canvas: usize) -> f32 {
        let width = self.surfaces[canvas].bounds.get().size.width;
        f32::from(width.max(px(1.))) / 500.
    }

    pub(super) fn block_size(&self, i: usize, block: &Block) -> XY {
        let [w, h] = self.surface().sizes.get(&i).copied().unwrap_or([80., 32.]);
        [
            block
                .width
                .unwrap_or(w / self.x_scale())
                .min(500. - block.at[0]),
            h,
        ]
    }

    pub(super) fn selection_frame(&self) -> Option<Frame> {
        match self.selection? {
            Item::Image(i) => {
                let corners = self.visible_image(self.canvas, i).corners(self.x_scale());
                Some(Frame {
                    min: corners[0],
                    max: corners[2],
                    handles: corners.into_iter().enumerate().collect(),
                })
            }
            Item::Block(i) => {
                let block = self.visible_block(self.canvas, i);
                let min = block.at;
                let [width, height] = self.block_size(i, block);
                let max = [min[0] + width, min[1] + height];
                Some(Frame {
                    min,
                    max,
                    handles: vec![(1, [max[0], min[1] + height / 2.])],
                })
            }
            Item::Ink(i) => {
                let stroke = self.visible_stroke(self.canvas, i);
                let (min, max) = stroke.bounds();
                let corners = [min, [max[0], min[1]], max, [min[0], max[1]]];
                let handles = corners
                    .into_iter()
                    .enumerate()
                    .filter(|(i, p)| {
                        // Anchor the two real endpoints of a line, including when it
                        // was drawn right-to-left or lies along one axis.
                        if min[0] == max[0] || min[1] == max[1] {
                            matches!(i, 0 | 2)
                        } else {
                            !matches!(stroke.tool, Tool::Line | Tool::Arrow)
                                || stroke.points.contains(p)
                        }
                    })
                    .collect();
                Some(Frame { min, max, handles })
            }
        }
    }

    fn hit(&self, p: XY) -> Option<Item> {
        let paper = self.paper();
        paper
            .blocks
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, block)| {
                let [w, h] = self.block_size(i, block);
                let [x, y] = block.at;
                ((x..=x + w).contains(&p[0]) && (y..=y + h).contains(&p[1]))
                    .then_some(Item::Block(i))
            })
            .or_else(|| paper.ink.iter().rposition(|s| s.hits(p)).map(Item::Ink))
            .or_else(|| {
                paper
                    .images
                    .iter()
                    .rposition(|img| img.contains(p, self.x_scale()))
                    .map(Item::Image)
            })
            // Empty interiors are draggable without hiding objects drawn underneath.
            .or_else(|| {
                paper
                    .ink
                    .iter()
                    .rposition(|s| s.can_fill() && s.hit_test(p, true))
                    .map(Item::Ink)
            })
    }

    pub(super) fn press(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let p = crate::local(self.surface().bounds.get(), e.position);
        // The root focus handle would otherwise steal focus from the new editor.
        w.prevent_default();
        if self.tool == Tool::Text {
            self.put(p, w, cx);
            return;
        }
        self.follow = false;
        w.focus(&self.canvas_focus);
        match self.tool {
            Tool::Select => {
                let handle = self.selection_frame().and_then(|frame| {
                    frame.handles.into_iter().find_map(|(i, [x, y])| {
                        (((p[0] - x) * self.x_scale()).abs() <= 8. && (p[1] - y).abs() <= 8.)
                            .then_some(i)
                    })
                });
                if handle.is_none() {
                    self.selection = self.hit(p);
                }
                if let Some(item) = self.selection {
                    if let Item::Block(i) = item
                        && e.click_count >= 2
                        && handle.is_none()
                    {
                        self.edit(self.paper().blocks[i].clone(), i, w, cx);
                        return;
                    }
                    self.gesture = Some(Gesture::Transform {
                        start: p,
                        handle,
                        preview: None,
                    });
                }
            }
            Tool::Rubber => {
                self.selection = self
                    .paper()
                    .ink
                    .iter()
                    .rposition(|s| s.hits(p))
                    .map(Item::Ink);
                self.delete_selected(cx);
            }
            tool => {
                let mut stroke = Stroke::new(tool, p, self.color);
                stroke.width = self.stroke_width;
                stroke.filled = self.filled && stroke.can_fill();
                self.gesture = Some(Gesture::Draw(stroke));
            }
        }
        cx.notify();
    }

    // Always derive the current preview from the last committed geometry. This
    // avoids cumulative rounding and leaves autosave untouched until mouse-up.
    pub(super) fn transformed(&self, item: Item, delta: XY, resize: Option<(usize, XY)>) -> Object {
        match item {
            Item::Image(i) => {
                let image = &self.paper().images[i];
                Object::Image(match resize {
                    Some((handle, to)) => image.resized(handle, to, self.x_scale()),
                    None => image.moved(delta),
                })
            }
            Item::Ink(i) => {
                let s = &self.paper().ink[i];
                Object::Ink(match resize {
                    Some((handle, to)) => s.resized(handle, to),
                    None => s.moved(delta),
                })
            }
            Item::Block(i) => {
                let mut b = self.paper().blocks[i].clone();
                if let Some((_, to)) = resize {
                    b.width = Some((to[0] - b.at[0]).max(48.).min(500. - b.at[0]));
                } else {
                    let [width, _] = self.block_size(i, &b);
                    b.at[0] = (b.at[0] + delta[0]).clamp(0., (500. - width).max(0.));
                    b.at[1] = (b.at[1] + delta[1]).max(0.);
                }
                Object::Text(b)
            }
        }
    }

    pub(crate) fn drag_paper(&mut self, p: XY, shift: bool, cx: &mut Context<Self>) {
        let scale = self.x_scale();
        match &mut self.gesture {
            Some(Gesture::Draw(stroke)) => {
                let end = if shift && stroke.tool != Tool::Pen {
                    constrained(stroke.points[0], p, scale, stroke.can_fill())
                } else {
                    p
                };
                stroke.extend(end);
            }
            Some(Gesture::Transform { start, handle, .. }) => {
                let delta = [p[0] - start[0], p[1] - start[1]];
                let resize = handle.map(|i| (i, p));
                let Some(item) = self.selection else { return };
                let next = ((delta[0] * scale).hypot(delta[1]) >= 2.)
                    .then(|| self.transformed(item, delta, resize));
                if let Some(Gesture::Transform { preview, .. }) = &mut self.gesture {
                    *preview = next;
                }
            }
            None => return,
        }
        cx.notify();
    }

    pub(crate) fn finish_gesture(&mut self, cx: &mut Context<Self>) {
        match self.gesture.take() {
            Some(Gesture::Draw(stroke)) => {
                if stroke.points.len() == 1 && stroke.tool != Tool::Pen {
                    cx.notify();
                    return;
                }
                let i = self.paper().ink.len();
                self.commit(Edit::Ink(Change::new(i, None, Some(stroke))), cx);
                if self.tool != Tool::Pen {
                    self.tool = Tool::Select;
                    self.selection = Some(Item::Ink(i));
                }
            }
            Some(Gesture::Transform {
                preview: Some(next),
                ..
            }) => self.replace_selected(next, cx),
            _ => {}
        }
    }
}

// Work in screen pixels so circles remain circular at the current window width.
fn constrained([x, y]: XY, [u, v]: XY, scale: f32, square: bool) -> XY {
    let dx = (u - x) * scale;
    let dy = v - y;
    if !square {
        // A line snaps to the nearest multiple of 45 degrees.
        let threshold = std::f32::consts::SQRT_2 + 1.;
        if dx.abs() > dy.abs() * threshold {
            return [u, y];
        }
        if dy.abs() > dx.abs() * threshold {
            return [x, v];
        }
    }
    let available_x = if dx < 0. { x } else { 500. - x };
    let mut side = dx.abs().max(dy.abs()).min(available_x * scale);
    if dy < 0. {
        side = side.min(y);
    }
    [x + side.copysign(dx) / scale, y + side.copysign(dy)]
}
