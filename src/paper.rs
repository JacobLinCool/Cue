use serde::{Deserialize, Serialize};
use std::fmt::Write;
pub type XY = [f32; 2];
pub const FILL_OPACITY: f32 = 0.2;

fn text_color() -> u32 {
    0x233c38
}

fn stroke_width() -> f32 {
    2.3
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub at: XY,
    pub text: String,
    /// A fixed wrapping width in canvas coordinates, or automatic sizing.
    #[serde(default)]
    pub width: Option<f32>,
    #[serde(default = "text_color")]
    pub color: u32,
}
impl Block {
    pub fn new(at: XY, text: String) -> Self {
        Self {
            at,
            text,
            width: None,
            color: text_color(),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Tool {
    Select,
    #[default]
    Text,
    Pen,
    Line,
    Arrow,
    Box,
    Diamond,
    Oval,
    Rubber,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub tool: Tool,
    pub points: Vec<XY>,
    pub color: u32,
    #[serde(default = "stroke_width")]
    pub width: f32,
    #[serde(default)]
    pub filled: bool,
}
impl Stroke {
    pub fn new(tool: Tool, p: XY, color: u32) -> Self {
        Self {
            tool,
            points: vec![p],
            color,
            width: stroke_width(),
            filled: false,
        }
    }
    pub fn extend(&mut self, p: XY) {
        if self.tool != Tool::Pen {
            self.points.truncate(1)
        }
        if self.points.last() != Some(&p) {
            self.points.push(p)
        }
    }
    pub fn can_fill(&self) -> bool {
        matches!(self.tool, Tool::Box | Tool::Diamond | Tool::Oval)
    }
    /// Bounds of the editable points, excluding stroke thickness and arrowheads.
    pub fn bounds(&self) -> (XY, XY) {
        let Some((&first, rest)) = self.points.split_first() else {
            return ([0., 0.], [0., 0.]);
        };
        let (mut min, mut max) = (first, first);
        for p in rest {
            for i in 0..2 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        (min, max)
    }
    pub fn moved(&self, [dx, dy]: XY) -> Self {
        let ([left, top], [right, _]) = self.bounds();
        let dx = dx.max(-left).min(500. - right);
        let dy = dy.max(-top);
        let mut result = self.clone();
        for [x, y] in &mut result.points {
            *x = (*x + dx).clamp(0., 500.);
            *y += dy;
        }
        result
    }
    /// Drag a bounding corner (clockwise from top left) around its opposite corner.
    pub fn resized(&self, handle: usize, [x, y]: XY) -> Self {
        let ([left, top], [right, bottom]) = self.bounds();
        let corners = [[left, top], [right, top], [right, bottom], [left, bottom]];
        let Some(&corner) = corners.get(handle) else {
            return self.clone();
        };
        let anchor = corners[(handle + 2) % 4];
        let to = [x.clamp(0., 500.), y.max(0.)];
        if anchor == corner {
            return self.moved([to[0] - anchor[0], to[1] - anchor[1]]);
        }
        let mut result = self.clone();
        for p in &mut result.points {
            let original = *p;
            for i in 0..2 {
                // For a vertical or horizontal stroke, use distance along the
                // nonzero axis to keep the far endpoint fixed while tilting it.
                let axis = if corner[i] == anchor[i] { 1 - i } else { i };
                let t = (original[axis] - anchor[axis]) / (corner[axis] - anchor[axis]);
                p[i] = original[i] + t * (to[i] - corner[i]);
            }
        }
        result
    }
    pub fn path(&self) -> Vec<XY> {
        let Some(&a) = self.points.first() else {
            return vec![];
        };
        let b = *self.points.last().unwrap();
        let [x, y] = a;
        let [u, v] = b;
        if self.points.len() == 1 {
            return vec![a, [x + 1.5, y]];
        }
        match self.tool {
            Tool::Box => vec![a, [u, y], b, [x, v], a],
            Tool::Diamond => {
                let cx = x.midpoint(u);
                let cy = y.midpoint(v);
                vec![[cx, y], [u, cy], [cx, v], [x, cy], [cx, y]]
            }
            Tool::Oval => (0..=56)
                .map(|i| {
                    let t = (i % 56) as f32 * std::f32::consts::TAU / 56.;
                    [
                        (x + u + (u - x) * t.cos()) / 2.,
                        (y + v + (v - y) * t.sin()) / 2.,
                    ]
                })
                .collect(),
            Tool::Arrow => {
                let angle = (v - y).atan2(u - x);
                let len = 12f32.min((u - x).hypot(v - y) * 0.4);
                let wing = |delta: f32| {
                    [
                        u - len * (angle + delta).cos(),
                        v - len * (angle + delta).sin(),
                    ]
                };
                vec![a, b, wing(0.5), b, wing(-0.5)]
            }
            _ => self.points.clone(),
        }
    }
    pub fn hits(&self, p: XY) -> bool {
        self.hit_test(p, self.filled)
    }
    pub fn hit_test(&self, [x, y]: XY, include_interior: bool) -> bool {
        let check_fill = include_interior && self.can_fill();
        let mut inside = false;
        let radius = 7. + self.width / 2.;
        for p in self.path().windows(2) {
            let [a, b] = p[0];
            let dx = p[1][0] - a;
            let dy = p[1][1] - b;
            let t = (((x - a) * dx + (y - b) * dy) / (dx * dx + dy * dy).max(0.001)).clamp(0., 1.);
            if (x - a - t * dx).hypot(y - b - t * dy) <= radius {
                return true;
            }
            // Count crossings against the same polygon that is painted.
            if check_fill && (b > y) != (p[1][1] > y) && x < a + (y - b) * dx / dy {
                inside = !inside;
            }
        }
        inside
    }
    pub fn bottom(&self) -> f32 {
        self.points.iter().map(|p| p[1]).fold(0., f32::max)
    }
}
/// The height of a line of text on the canvas.
const LINE: f32 = 24.;
pub fn svg(ink: &[Stroke]) -> String {
    drawing(ink, &[])
}
/// The drawing with the text around it, so that a diagram can be understood on its own.
pub fn labelled_svg(paper: &crate::Paper) -> String {
    drawing(&paper.ink, &paper.blocks)
}
fn drawing(ink: &[Stroke], blocks: &[Block]) -> String {
    let bottoms = (ink.iter().map(Stroke::bottom))
        .chain((blocks.iter()).map(|b| b.at[1] + LINE * b.text.lines().count() as f32));
    let h = bottoms.fold(0., f32::max) + 16.;
    // Wide enough for the text too. Letters are at most as wide as they are high.
    let w = (blocks.iter())
        .flat_map(|b| {
            b.text
                .lines()
                .map(|l| b.at[0] + 15. * l.chars().count() as f32)
        })
        .fold(516., f32::max);
    let mut s = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-8 -8 {w} {h}" width="{w}" height="{h}" fill="none" stroke-linecap="round" stroke-linejoin="round">"#
    );
    for stroke in ink {
        write!(
            s,
            "<polyline stroke=\"#{:06x}\" stroke-width=\"{}\"",
            stroke.color, stroke.width
        )
        .unwrap();
        if stroke.filled && stroke.can_fill() {
            write!(
                s,
                " fill=\"#{:06x}\" fill-opacity=\"{FILL_OPACITY}\"",
                stroke.color
            )
            .unwrap();
        }
        s.push_str(" points=\"");
        for [x, y] in stroke.path() {
            write!(s, "{x:.2},{y:.2} ").unwrap()
        }
        s.push_str("\"/>");
    }
    for block in blocks {
        for (i, line) in block.text.lines().enumerate() {
            let [x, y] = [block.at[0], block.at[1] + LINE * i as f32 + 17.];
            let text = (line.replace('&', "&amp;").replace('<', "&lt;")).replace('>', "&gt;");
            write!(
                s,
                "<text x=\"{x:.2}\" y=\"{y:.2}\" fill=\"#{:06x}\" font-family=\"sans-serif\" font-size=\"15\">{text}</text>",
                block.color
            )
            .unwrap();
        }
    }
    s.push_str("</svg>");
    s
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shapes() {
        for t in [
            Tool::Line,
            Tool::Arrow,
            Tool::Box,
            Tool::Diamond,
            Tool::Oval,
        ] {
            let mut s = Stroke::new(t, [10., 10.], 0x123456);
            s.extend([60., 80.]);
            s.extend([110., 110.]);
            assert_eq!(s.points.len(), 2);
            assert_eq!(s.hits([60., 60.]), matches!(t, Tool::Line | Tool::Arrow));
            assert!(svg(&[s]).contains("#123456"));
        }
    }
    #[test]
    fn freehand() {
        let mut s = Stroke::new(Tool::Pen, [0., 0.], 1);
        s.extend([50., 80.]);
        s.extend([100., 0.]);
        assert!(s.hits([25., 40.]));
        assert!(!s.hits([50., 0.]));
        assert_eq!(s.bottom(), 80.);
    }

    #[test]
    fn fill_follows_the_painted_boundary() {
        for tool in [Tool::Box, Tool::Oval, Tool::Diamond] {
            let mut s = Stroke::new(tool, [110., 110.], 0x123456);
            s.extend([10., 10.]);
            let path = s.path();
            assert_eq!(path.first(), path.last());
            assert!(!s.hits([60., 60.]));
            assert!(s.hits([60., 10.]));
            s.filled = true;
            assert!(s.hits([60., 60.]));
            assert!(!s.hits([0., 60.]));
            assert_eq!(s.hits([10., 10.]), tool == Tool::Box);
            assert_eq!(s.hits([30., 25.]), tool != Tool::Diamond);
        }
    }

    #[test]
    fn styles_apply_to_hits_and_svg() {
        let mut s = Stroke::new(Tool::Diamond, [0., 0.], 0x123456);
        s.extend([100., 100.]);
        assert!(!s.hits([50., 110.]));
        s.width = 8.;
        s.filled = true;
        assert!(s.hits([50., 110.]));
        let mut line = s.clone();
        line.tool = Tool::Line;
        line.width = 1.;
        assert!(!line.can_fill());
        let output = svg(&[s, line]);
        assert!(output.contains("stroke-width=\"8\""));
        assert!(output.contains("stroke-width=\"1\""));
        assert!(output.contains("fill=\"#123456\" fill-opacity=\"0.2\""));
        assert_eq!(output.matches("fill-opacity").count(), 1);
        assert!(output.contains("50.00,0.00 100.00,50.00 50.00,100.00 0.00,50.00 50.00,0.00"));
    }

    #[test]
    fn moving_stops_the_entire_stroke_at_the_page_edge() {
        let mut s = Stroke::new(Tool::Pen, [100., 40.], 1);
        s.extend([160., 10.]);
        s.extend([20., 50.]);
        assert_eq!(s.bounds(), ([20., 10.], [160., 50.]));
        assert_eq!(
            s.moved([-100., -60.]).points,
            [[80., 30.], [140., 0.], [0., 40.]]
        );
        assert_eq!(
            s.moved([400., 3000.]).bounds(),
            ([360., 3010.], [500., 3050.])
        );
    }

    #[test]
    fn resize_anchors_the_opposite_corner_and_scales_all_points() {
        let mut s = Stroke::new(Tool::Pen, [10., 10.], 1);
        s.extend([30., 10.]);
        s.extend([20., 15.]);
        s.extend([30., 30.]);
        s.extend([10., 30.]);
        for (handle, to, mid, anchor) in [
            (0, [0., 0.], [15., 7.5], 3),
            (1, [40., 0.], [25., 7.5], 4),
            (2, [40., 40.], [25., 17.5], 0),
            (3, [0., 40.], [15., 17.5], 1),
        ] {
            let resized = s.resized(handle, to);
            assert_eq!(resized.points[anchor], s.points[anchor]);
            assert_eq!(resized.points[2], mid);
            assert!(resized.points.contains(&to));
        }
        assert_eq!(s.resized(2, [900., -5.]).points[3], [500., 0.]);
    }

    #[test]
    fn axis_aligned_arrows_keep_the_opposite_endpoint_and_direction() {
        for (start, end, head, tail) in [
            ([20., 30.], [20., 90.], 2, 0),
            ([20., 90.], [20., 30.], 1, 3),
            ([20., 30.], [90., 30.], 1, 3),
            ([90., 30.], [20., 30.], 0, 2),
            ([90., 30.], [20., 90.], 3, 1),
        ] {
            let mut s = Stroke::new(Tool::Arrow, start, 1);
            s.extend(end);
            let to = [50., 60.];
            assert_eq!(s.resized(head, to).points, [start, to]);
            assert_eq!(s.resized(tail, to).points, [to, end]);
        }
    }
}
