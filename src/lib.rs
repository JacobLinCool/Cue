#[macro_use]
pub mod language;
pub mod apple;
pub mod assist;
pub mod audio;
pub mod image_note;
pub mod import;
pub mod layout;
pub mod links;
pub mod live;
pub mod local;
pub mod paper;
pub mod recordings;
mod routing;
mod server;
use paper::{Block, Stroke};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;
pub type Pos = (usize, usize);
#[derive(Clone, Serialize, Deserialize, Default, Debug, PartialEq)]
pub struct Segment {
    pub at: Option<u64>,
    pub text: String,
    pub marks: Vec<Range<usize>>,
}
#[derive(Default, Deserialize)]
struct PreviousRow {
    #[serde(default)]
    note: String,
    #[serde(default)]
    blocks: Vec<Block>,
    #[serde(default)]
    ink: Vec<Stroke>,
}
#[derive(Clone, Serialize, Deserialize, Default, Debug, PartialEq)]
pub struct Paper {
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub ink: Vec<Stroke>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<image_note::ImageNote>,
}
#[derive(Clone, Serialize, Deserialize, Default, Debug, PartialEq)]
pub struct Book {
    #[serde(default)]
    pub paper: Paper,
    pub segments: Vec<Segment>,
    pub elapsed: u64,
    pub language: String,
    /// Canvases after the first, which stays in `paper` as in earlier files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more_papers: Vec<Paper>,
    #[serde(default, skip_serializing_if = "layout::Layout::is_default")]
    pub layout: layout::Layout,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recordings: Vec<recordings::Recording>,
}
#[derive(Deserialize)]
struct Old {
    lines: Vec<(String, bool)>,
    notes: String,
    language: String,
}
/// A Markdown link destination. File names with spaces or parentheses need angle brackets.
fn destination(file: &str) -> String {
    if file.contains([' ', '(', ')']) {
        format!("<{file}>")
    } else {
        file.into()
    }
}
/// The exported drawing of a canvas, counted from zero.
pub fn canvas_filename(prefix: &str, i: usize) -> String {
    match i {
        0 => format!("{prefix}-canvas.svg"),
        _ => format!("{prefix}-canvas-{}.svg", i + 1),
    }
}
pub fn stamp(sec: u64) -> String {
    format!("{:02}:{:02}", sec / 60, sec % 60)
}
pub fn snap(text: &str, offset: usize) -> usize {
    if offset >= text.len() {
        return text.len();
    }
    text.grapheme_indices(true)
        .take_while(|(i, _)| *i <= offset)
        .last()
        .map_or(0, |(i, _)| i)
}
impl Segment {
    pub fn valid(&self) -> bool {
        let mut last = 0;
        self.marks.iter().all(|r| {
            let ok = r.start >= last && !r.is_empty() && self.text.get(r.clone()).is_some();
            last = r.end;
            ok
        })
    }
    pub fn selection(&self, i: usize, (a, b): (Pos, Pos)) -> Range<usize> {
        let (lo, hi) = (a.min(b), a.max(b));
        if i < lo.0 || i > hi.0 {
            return 0..0;
        }
        let start = if i == lo.0 { snap(&self.text, lo.1) } else { 0 };
        let end = if i == hi.0 {
            snap(&self.text, hi.1)
        } else {
            self.text.len()
        };
        start..end
    }
    /// The text with its highlights in `<mark>` tags.
    fn marked(&self, escape: impl Fn(&str) -> String) -> String {
        let (mut out, mut last) = (String::new(), 0);
        for r in &self.marks {
            out += &escape(&self.text[last..r.start]);
            out += "<mark>";
            out += &escape(&self.text[r.clone()]);
            out += "</mark>";
            last = r.end
        }
        out + &escape(&self.text[last..])
    }
    /// Toggle the highlighted graphemes in the byte range returned by `selection`.
    pub fn toggled(&self, sel: Range<usize>) -> Vec<Range<usize>> {
        if sel.is_empty() {
            return self.marks.clone();
        }
        let mut result = Vec::<Range<usize>>::with_capacity(self.marks.len() + 1);
        let mut append = |span: Range<usize>| {
            if span.is_empty() {
                return;
            }
            if let Some(last) = result.last_mut()
                && last.end == span.start
            {
                last.end = span.end;
            } else {
                result.push(span);
            }
        };

        // Keep marked text outside the selection and fill only the gaps inside it.
        let mut cursor = sel.start;
        for mark in &self.marks {
            append(mark.start..mark.end.min(sel.start));
            append(cursor..mark.start.min(sel.end));
            append(mark.start.max(sel.end)..mark.end);
            cursor = cursor.max(mark.end);
        }
        append(cursor..sel.end);
        result
    }
}
impl Book {
    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        Self::from_value(raw)
    }
    fn from_value(raw: serde_json::Value) -> Result<Self, String> {
        if raw.get("segments").is_some() {
            let rows = if raw.get("paper").is_none() {
                Some(
                    serde_json::from_value::<Vec<PreviousRow>>(raw["segments"].clone())
                        .map_err(|e| e.to_string())?,
                )
            } else {
                None
            };
            let mut b: Self = serde_json::from_value(raw).map_err(|e| e.to_string())?;
            if !b
                .canvases()
                .flat_map(|p| &p.images)
                .all(image_note::ImageNote::valid)
            {
                return Err(t!(
                    "圖片位置或大小無效",
                    "An image has an invalid position or size"
                )
                .into());
            }
            if let Some(rows) = rows {
                // Older files did not store rendered row heights. Estimate once at the original window width.
                let mut y = 0.;
                for (row, seg) in rows.into_iter().zip(&b.segments) {
                    let mut height = 32.
                        + 25.
                            * seg
                                .text
                                .lines()
                                .map(|l| {
                                    l.chars()
                                        .map(|c| if c.is_ascii() { 8 } else { 16 })
                                        .sum::<usize>()
                                        .div_ceil(430)
                                        .max(1)
                                })
                                .sum::<usize>()
                                .max(1) as f32;
                    if !row.note.is_empty() {
                        b.paper.blocks.push(Block::new([12., y + 10.], row.note));
                    }
                    for mut block in row.blocks {
                        height = height
                            .max(block.at[1] + 34. * block.text.lines().count().max(1) as f32 + 6.);
                        block.at[1] += y;
                        b.paper.blocks.push(block);
                    }
                    for mut stroke in row.ink {
                        height = height.max(stroke.bottom() + 14.);
                        for p in &mut stroke.points {
                            p[1] += y
                        }
                        b.paper.ink.push(stroke)
                    }
                    y += height + 1.;
                }
            }
            if !b.segments.iter().all(Segment::valid) {
                return Err(t!("無效的標記範圍", "Invalid highlight").into());
            }
            // Earlier saves made during transcription could contain a listening row.
            b.segments.retain(|s| !s.text.is_empty());
            for paper in b.canvases_mut() {
                paper.blocks.retain(|block| !block.text.is_empty());
            }
            let canvases = b.canvases().count();
            b.layout.repair(canvases);
            return Ok(b);
        }
        let old: Old = serde_json::from_value(raw).map_err(|e| e.to_string())?;
        let mut b = Self {
            language: old.language,
            ..Default::default()
        };
        for (text, marked) in old.lines.into_iter().filter(|(text, _)| !text.is_empty()) {
            let mut s = Segment {
                text,
                ..Default::default()
            };
            if marked {
                s.marks.push(0..s.text.len())
            }
            b.segments.push(s)
        }
        if !old.notes.is_empty() {
            b.paper.blocks.push(Block::new([12., 10.], old.notes));
        }
        Ok(b)
    }
    pub fn toggle_marks(&mut self, drag: (Pos, Pos), filtered: bool) {
        for (i, s) in self.segments.iter_mut().enumerate() {
            if filtered && s.marks.is_empty() {
                continue;
            }
            let r = s.selection(i, drag);
            if !r.is_empty() {
                s.marks = s.toggled(r);
            }
        }
    }
    pub fn markdown(&self) -> String {
        self.markdown_with_prefix("cue-drawing")
    }
    pub fn markdown_with_prefix(&self, prefix: &str) -> String {
        self.markdown_titled("Cue", prefix)
    }
    /// Markdown headed by the note's name. `prefix` names the sibling image and drawing files.
    pub fn markdown_titled(&self, title: &str, prefix: &str) -> String {
        let mut out = format!("# {}\n\n", title.trim());
        for s in &self.segments {
            if s.text.is_empty() {
                continue;
            }
            out += &format!(
                "## {}\n\n",
                s.at.map(stamp)
                    .unwrap_or_else(|| t!("無時間記錄", "No time").into())
            );
            out += &s.marked(|t| {
                t.replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
            });
            out += "\n\n";
        }
        out + &self.notes_markdown(prefix)
    }
    /// The transcript as plain text, one sentence with its time on each line,
    /// so that a search finds both and the end can be read alone.
    pub fn transcript_lines(&self) -> String {
        let mut out = String::new();
        for s in self.segments.iter().filter(|s| !s.text.is_empty()) {
            let at = s.at.map_or_else(|| "--:--".into(), stamp);
            let text = s.marked(|t| t.replace(['\r', '\n'], " "));
            out += &format!("[{at}] {text}\n");
        }
        out
    }
    /// The canvases in Markdown, without the transcript.
    pub fn notes_markdown(&self, prefix: &str) -> String {
        let mut out = String::new();
        // Images are numbered across the whole note, as their files are.
        let mut first_image = 0;
        for (canvas, paper) in self.canvases().enumerate() {
            if paper.is_empty() {
                continue;
            }
            out += &match canvas {
                0 => t!("## 筆記\n\n", "## Notes\n\n").to_owned(),
                _ => tf!("## 筆記 {}\n\n", "## Notes {}\n\n", canvas + 1),
            };
            let mut notes: Vec<_> = paper
                .blocks
                .iter()
                .filter(|b| !b.text.is_empty())
                .map(|b| (b.at, links::markdown(&b.text)))
                .chain(paper.images.iter().enumerate().map(|(i, img)| {
                    let i = first_image + i;
                    (
                        img.at,
                        tf!(
                            "![圖片 {}]({})",
                            "![Image {}]({})",
                            i + 1,
                            destination(&image_note::filename(prefix, i))
                        ),
                    )
                }))
                .collect();
            first_image += paper.images.len();
            notes.sort_by(|(a, _), (b, _)| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0])));
            for (_, content) in notes {
                out += &content;
                out += "\n\n";
            }
            if !paper.ink.is_empty() {
                out += &tf!(
                    "![畫布]({})\n\n",
                    "![Canvas]({})\n\n",
                    destination(&canvas_filename(prefix, canvas))
                );
            }
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Book {
        Book {
            segments: ["甲乙丙", "abc", "世界"]
                .map(|t| Segment {
                    text: t.into(),
                    ..Default::default()
                })
                .into(),
            ..Default::default()
        }
    }
    fn assert_only_mark(segment: &Segment, expected: Range<usize>) {
        assert_eq!(segment.marks.len(), 1);
        assert_eq!(segment.marks[0], expected);
    }

    #[test]
    fn transcript_lines_keep_a_sentence_its_time_and_its_highlights_together() {
        let mut b = sample();
        b.segments[0].at = Some(3725);
        b.segments[1].text = "a <b>\nc & d".into();
        b.segments[1].marks.push(2..7);
        b.segments[2].text.clear();
        assert_eq!(
            b.transcript_lines(),
            "[62:05] 甲乙丙\n[--:--] a <mark><b> c</mark> & d\n"
        );
    }
    #[test]
    fn reverse_drag_across_segments_splits_and_rejoins_marks() {
        let mut b = sample();
        b.toggle_marks(((2, 3), (0, 3)), false);
        assert_only_mark(&b.segments[0], 3..9);
        assert_only_mark(&b.segments[1], 0..3);
        assert_only_mark(&b.segments[2], 0..3);
        b.toggle_marks(((1, 1), (1, 2)), false);
        assert_eq!(b.segments[1].marks, [0..1, 2..3]);
        b.toggle_marks(((1, 2), (1, 1)), false);
        assert_only_mark(&b.segments[1], 0..3);
        b.toggle_marks(((0, 3), (2, 3)), false);
        assert_eq!(b, sample());
    }
    #[test]
    fn mixed_selection_inverts_marks_and_gaps_without_mutating_the_preview_source() {
        let mut segment = Segment {
            text: "abcdefghij".into(),
            marks: vec![0..3, 4..6, 8..10],
            ..Default::default()
        };
        let preview = segment.toggled(2..9);
        assert_eq!(preview, [0..2, 3..4, 6..8, 9..10]);
        assert_eq!(segment.marks, [0..3, 4..6, 8..10]);
        segment.marks = preview;
        assert_eq!(segment.toggled(2..9), [0..3, 4..6, 8..10]);
    }
    #[test]
    fn every_eight_character_highlight_pattern_matches_bitwise_xor() {
        fn spans(bits: u16) -> Vec<Range<usize>> {
            let mut ranges = Vec::new();
            let mut start = None;
            for i in 0..=8 {
                if bits & (1 << i) != 0 {
                    start.get_or_insert(i);
                } else if let Some(from) = start.take() {
                    ranges.push(from..i);
                }
            }
            ranges
        }
        for bits in 0..=255 {
            let segment = Segment {
                text: "abcdefgh".into(),
                marks: spans(bits),
                ..Default::default()
            };
            for start in 0..=8 {
                for end in start..=8 {
                    let selected = (1_u16 << end) - (1_u16 << start);
                    assert_eq!(
                        segment.toggled(start..end),
                        spans(bits ^ selected),
                        "marks {bits:08b}, selection {start}..{end}"
                    );
                }
            }
        }
    }
    #[test]
    fn toggling_snaps_both_endpoints_to_grapheme_boundaries() {
        let mut b = sample();
        let family = "👨‍👩‍👧";
        b.segments[0].text = format!("a{family}e\u{301}b");
        let after_family = 1 + family.len();
        let drag = ((0, 8), (0, after_family + 1));
        b.toggle_marks(drag, false);
        assert_only_mark(&b.segments[0], 1..after_family);
        assert!(
            b.markdown()
                .contains(&format!("a<mark>{family}</mark>e\u{301}b"))
        );
        b.toggle_marks(drag, false);
        assert!(b.segments[0].marks.is_empty());
    }
    #[test]
    fn legacy() {
        let b = Book::load(r#"{"lines":[["中文",true]],"notes":"why","language":""}"#.as_bytes())
            .unwrap();
        assert_only_mark(&b.segments[0], 0..6);
        assert_eq!(b.paper.blocks[0].text, "why");
        assert_eq!(b.segments.len(), 1);
    }
    #[test]
    fn reopening_an_autosave_discards_empty_rows_and_preserves_the_canvas() {
        let expected = Book::load(include_bytes!("../example.cue.json")).unwrap();
        let mut saved = serde_json::to_value(&expected).unwrap();
        saved["segments"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "at": 106, "text": "", "marks": []
            }));
        saved["paper"]["blocks"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "at": [40, 15], "text": ""
            }));
        assert_eq!(
            Book::load(&serde_json::to_vec(&saved).unwrap()).unwrap(),
            expected
        );
    }
    #[test]
    fn filtered_toggle_skips_hidden_rows_and_inverts_visible_rows() {
        let mut b = sample();
        b.segments[0].marks.push(0..3);
        b.segments[2].marks.push(0..3);
        b.toggle_marks(((0, 0), (2, 6)), true);
        assert_only_mark(&b.segments[0], 3..9);
        assert!(b.segments[1].marks.is_empty());
        assert_only_mark(&b.segments[2], 3..6);
    }
    #[test]
    fn retained() {
        let mut b = sample();
        b.segments[0].at = Some(62);
        b.paper.blocks.push(Block::new([20., 30.], "為什麼".into()));
        b.toggle_marks(((0, 3), (0, 6)), false);
        assert_eq!(Book::load(&serde_json::to_vec(&b).unwrap()).unwrap(), b);
        let m = b.markdown();
        assert!(m.contains("01:02\n\n甲<mark>乙</mark>丙"));

        assert!(m.ends_with("## 筆記\n\n為什麼\n\n"));
    }
}
#[cfg(test)]
mod page_tests {
    use super::*;
    use paper::Tool;
    #[test]
    fn untimed_notes_and_drawings_survive() {
        let mut page = Book::default();
        let segment = &mut page.paper;
        segment.blocks.push(Block::new([30., 88.], "較下方".into()));
        segment.blocks.push(Block::new([155., 5.], "較上方".into()));
        segment
            .ink
            .push(Stroke::new(Tool::Pen, [40., 55.], 0x101010));

        let restored = Book::load(&serde_json::to_vec(&page).unwrap()).unwrap();
        assert_eq!(page, restored);
        let m = restored.markdown_with_prefix("demo");
        assert_eq!(
            m,
            "# Cue\n\n## 筆記\n\n較上方\n\n較下方\n\n![畫布](demo-canvas.svg)\n\n"
        );
    }
    #[test]
    fn styles_default_for_existing_notes_and_round_trip_after_edits() {
        let mut page = Book::load(include_bytes!("../example.cue.json")).unwrap();
        let block = &mut page.paper.blocks[0];
        assert_eq!(block.width, None);
        assert_eq!(block.color, 0x233c38);
        block.width = Some(125.);
        block.color = 0x557788;
        let ink = &mut page.paper.ink[0];
        assert_eq!(ink.width, 2.3);
        assert!(!ink.filled);
        ink.tool = Tool::Diamond;
        ink.width = 5.;
        ink.filled = true;
        assert_eq!(
            Book::load(&serde_json::to_vec(&page).unwrap()).unwrap(),
            page
        );
    }
    #[test]
    fn upgrade_once() {
        let mut b=Book::load(br#"{"segments":[{"at":42,"text":"talk","marks":[],"note":"why","written":59}],"elapsed":61,"language":""}"#).unwrap();
        b = Book::load(&serde_json::to_vec(&b).unwrap()).unwrap();
        assert_eq!(b.paper.blocks.len(), 1);
        assert_eq!(b.paper.blocks[0].text, "why");
        assert_eq!(b.segments[0].at, Some(42));
    }
}

#[test]
fn editable_example() {
    let b = Book::load(include_bytes!("../example.cue.json")).unwrap();
    assert_eq!(b.paper.ink.len(), 4);
    assert!(b.markdown().contains("<mark>latent space</mark>"));
}
#[cfg(test)]
mod continuous_tests {
    use super::*;
    #[test]
    fn cross_segment_ink_survives_reflow() {
        let mut book = Book::load(include_bytes!("../example.cue.json")).unwrap();
        let ink = &book.paper.ink[3];
        assert!(ink.points[0][1] - ink.points[1][1] > 150.);
        let before = serde_json::to_value(&book.paper).unwrap();
        book.segments[0]
            .text
            .push_str(&"another sentence ".repeat(100));
        book.segments.reverse();
        book.toggle_marks(((0, 0), (3, 3)), false);
        book.segments.clear();
        let loaded = Book::load(&serde_json::to_vec(&book).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(&loaded.paper).unwrap(), before);
        assert_eq!(loaded.markdown().matches(".svg)").count(), 1);
        assert_eq!(
            paper::svg(&loaded.paper.ink).matches("<polyline").count(),
            4
        );
    }
    #[test]
    fn migrate_v03_once() {
        let old=br#"{"segments":[{"at":1,"text":"Hello","marks":[],"blocks":[],"ink":[{"tool":"Line","color":1,"points":[[1,10],[90,130]]}]},{"at":3,"text":"there","marks":[],"blocks":[{"at":[4,5],"text":"second"}],"ink":[{"tool":"Box","color":2,"points":[[6,5],[23,40]]}]}],"elapsed":4,"language":""}"#;
        let b = Book::load(old).unwrap();
        assert_eq!(b.paper.ink.len(), 2);
        assert!(b.paper.blocks[0].at[1] > 130.);
        assert_eq!(b.paper.blocks[0].at[1], b.paper.ink[1].points[0][1]);
        assert_eq!(b, Book::load(&serde_json::to_vec(&b).unwrap()).unwrap());
    }
}
