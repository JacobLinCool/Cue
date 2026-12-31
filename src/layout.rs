//! The columns of a note. The transcript is always the leftmost one. Any
//! number of panes follow it, and each pane shows one view.
use crate::{Book, Paper};
use serde::{Deserialize, Serialize};

/// What a pane shows. A new kind of pane is a new variant here.
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub enum View {
    /// A canvas of the note, counted from zero.
    Canvas(usize),
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Pane {
    pub view: View,
    #[serde(default)]
    pub folded: bool,
}

/// Column 0 is the transcript, and column `i + 1` is `panes[i]`.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Layout {
    #[serde(default)]
    pub transcript_folded: bool,
    pub panes: Vec<Pane>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            transcript_folded: false,
            panes: vec![Pane {
                view: View::Canvas(0),
                folded: false,
            }],
        }
    }
}

impl Layout {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn columns(&self) -> usize {
        self.panes.len() + 1
    }

    pub fn folded(&self, column: usize) -> bool {
        match column.checked_sub(1) {
            None => self.transcript_folded,
            Some(i) => self.panes[i].folded,
        }
    }

    pub fn open_columns(&self) -> usize {
        (0..self.columns()).filter(|&c| !self.folded(c)).count()
    }

    /// Fold or unfold a column. The last open column stays open.
    pub fn toggle_fold(&mut self, column: usize) -> bool {
        let folded = !self.folded(column);
        if folded && self.open_columns() == 1 {
            return false;
        }
        match column.checked_sub(1) {
            None => self.transcript_folded = folded,
            Some(i) => self.panes[i].folded = folded,
        }
        true
    }

    /// The canvases people can see and edit now, from left to right.
    pub fn open_canvases(&self) -> impl Iterator<Item = usize> {
        self.panes.iter().filter(|p| !p.folded).map(|p| {
            let View::Canvas(c) = p.view;
            c
        })
    }

    fn position(&self, view: View) -> Option<usize> {
        self.panes.iter().position(|p| p.view == view)
    }

    /// Change what a pane shows. A view has one place at a time, so choosing
    /// one that another pane shows swaps the two panes.
    pub fn show(&mut self, pane: usize, view: View) {
        if let Some(other) = self.position(view) {
            self.panes[other].view = self.panes[pane].view;
        }
        self.panes[pane].view = view;
    }

    pub fn add(&mut self, view: View) {
        if self.position(view).is_none() {
            self.panes.push(Pane {
                view,
                folded: false,
            });
        }
    }

    /// Close a pane. Its canvas stays in the note and can be shown again.
    pub fn close(&mut self, pane: usize) {
        self.panes.remove(pane);
        if self.open_columns() == 0 {
            self.transcript_folded = false;
        }
    }

    /// Repair a layout read from a file, so a bad one never hides the note.
    pub(crate) fn repair(&mut self, canvases: usize) {
        let mut seen = Vec::new();
        self.panes.retain(|p| {
            let View::Canvas(c) = p.view;
            let keep = c < canvases && !seen.contains(&c);
            seen.push(c);
            keep
        });
        if self.open_columns() == 0 {
            self.transcript_folded = false;
        }
    }
}

impl Book {
    pub fn canvases(&self) -> impl Iterator<Item = &Paper> {
        std::iter::once(&self.paper).chain(&self.more_papers)
    }

    pub(crate) fn canvases_mut(&mut self) -> impl Iterator<Item = &mut Paper> {
        std::iter::once(&mut self.paper).chain(&mut self.more_papers)
    }

    pub fn canvas(&self, i: usize) -> &Paper {
        match i.checked_sub(1) {
            None => &self.paper,
            Some(i) => &self.more_papers[i],
        }
    }

    pub fn canvas_mut(&mut self, i: usize) -> &mut Paper {
        match i.checked_sub(1) {
            None => &mut self.paper,
            Some(i) => &mut self.more_papers[i],
        }
    }

    /// Canvases with content that no pane shows.
    pub fn closed_canvases(&self) -> Vec<usize> {
        self.canvases()
            .enumerate()
            .filter(|(i, p)| !p.is_empty() && self.layout.position(View::Canvas(*i)).is_none())
            .map(|(i, _)| i)
            .collect()
    }

    /// An empty canvas that no pane shows, reused when there is one.
    pub fn blank_canvas(&mut self) -> usize {
        let unused = self
            .canvases()
            .enumerate()
            .position(|(i, p)| p.is_empty() && self.layout.position(View::Canvas(i)).is_none());
        unused.unwrap_or_else(|| {
            self.more_papers.push(Paper::default());
            self.more_papers.len()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paper::Block;

    fn views(book: &Book) -> Vec<usize> {
        book.layout
            .panes
            .iter()
            .map(|p| {
                let View::Canvas(c) = p.view;
                c
            })
            .collect()
    }

    fn write(book: &mut Book, canvas: usize, text: &str) {
        let block = Block::new([10., 10.], text.into());
        book.canvas_mut(canvas).blocks.push(block);
    }

    #[test]
    fn two_column_notes_keep_their_file_format() {
        let mut book = Book::default();
        write(&mut book, 0, "note");
        let json = serde_json::to_value(&book).unwrap();
        assert!(json.get("layout").is_none() && json.get("more_papers").is_none());
        assert_eq!(Book::load(json.to_string().as_bytes()).unwrap(), book);
    }

    #[test]
    fn columns_and_their_canvases_round_trip() {
        let mut book = Book::default();
        write(&mut book, 0, "one");
        let c = book.blank_canvas();
        assert_eq!(c, 1);
        book.layout.add(View::Canvas(c));
        write(&mut book, c, "two");
        assert!(book.layout.toggle_fold(0) && book.layout.toggle_fold(1));
        assert!(!book.layout.toggle_fold(2), "one column must stay open");
        let json = serde_json::to_vec(&book).unwrap();
        assert_eq!(Book::load(&json).unwrap(), book);
        let text = book.markdown_with_prefix("n");
        assert!(text.contains("## 筆記\n\none") && text.contains("## 筆記 2\n\ntwo"));
    }

    #[test]
    fn closing_keeps_content_and_choosing_a_shown_canvas_swaps() {
        let mut book = Book::default();
        write(&mut book, 0, "one");
        let c = book.blank_canvas();
        book.layout.add(View::Canvas(c));
        book.layout.show(0, View::Canvas(1));
        assert_eq!(views(&book), [1, 0]);
        book.layout.close(1);
        assert_eq!(book.closed_canvases(), [0]);
        assert_eq!(book.canvas(0).blocks[0].text, "one");
        book.layout.toggle_fold(0);
        book.layout.close(0);
        assert!(!book.layout.folded(0));
        // The empty canvas is reused instead of leaving blanks behind.
        assert_eq!(book.blank_canvas(), 1);
    }

    #[test]
    fn a_damaged_layout_still_opens_the_note() {
        let json = r#"{"segments":[],"elapsed":0,"language":"","paper":{"blocks":[]},
            "layout":{"transcript_folded":true,"panes":[
                {"view":{"Canvas":7}},
                {"view":{"Canvas":0},"folded":true},
                {"view":{"Canvas":0}}]}}"#;
        let book = Book::load(json.as_bytes()).unwrap();
        assert_eq!(views(&book), [0]);
        assert!(!book.layout.folded(0));
    }
}
