use cue_notes::{
    Paper,
    image_note::ImageNote,
    paper::{Block, Stroke},
};
use std::collections::VecDeque;

// Store just the affected object. A long recording can have thousands of
// strokes, and new transcript rows must survive undoing a canvas edit.
const LIMIT: usize = 100;

#[derive(Debug)]
pub(super) struct Change<T> {
    index: usize,
    before: Option<T>,
    after: Option<T>,
}

impl<T: Clone> Change<T> {
    pub(super) fn new(index: usize, before: Option<T>, after: Option<T>) -> Self {
        Self {
            index,
            before,
            after,
        }
    }

    fn apply(&self, items: &mut Vec<T>, forward: bool) {
        let (from, to) = if forward {
            (&self.before, &self.after)
        } else {
            (&self.after, &self.before)
        };
        match (from, to) {
            (Some(_), Some(value)) => items[self.index] = value.clone(),
            (None, Some(value)) => items.insert(self.index, value.clone()),
            (Some(_), None) => {
                items.remove(self.index);
            }
            (None, None) => {}
        }
    }
}

#[derive(Debug)]
pub(super) enum Edit {
    Ink(Change<Stroke>),
    Text(Change<Block>),
    Image(Change<ImageNote>),
}

impl Edit {
    fn apply(&self, paper: &mut Paper, forward: bool) {
        match self {
            Self::Ink(ink) => ink.apply(&mut paper.ink, forward),
            Self::Image(image) => image.apply(&mut paper.images, forward),
            Self::Text(text) => text.apply(&mut paper.blocks, forward),
        }
    }
}

#[derive(Default)]
pub(crate) struct History {
    undo: VecDeque<Edit>,
    redo: Vec<Edit>,
    typing: Option<Change<Block>>,
}

impl History {
    pub(crate) fn can_undo(&self) -> bool {
        self.typing.is_some() || !self.undo.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty() && self.typing.is_none()
    }

    fn record(&mut self, edit: Edit) {
        if self.undo.len() == LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(edit);
        self.redo.clear();
    }

    // Autosave each keystroke, but commit one undo step per editing session.
    pub(super) fn type_block(&mut self, paper: &mut Paper, change: Change<Block>) {
        change.apply(&mut paper.blocks, true);
        let mut grouped = change;
        if let Some(previous) = self.typing.take() {
            debug_assert_eq!(previous.index, grouped.index);
            grouped.before = previous.before;
        }
        if grouped.before != grouped.after {
            self.typing = Some(grouped);
        }
    }

    pub(super) fn end_typing(&mut self) {
        if let Some(change) = self.typing.take() {
            self.record(Edit::Text(change));
        }
    }

    pub(super) fn apply(&mut self, paper: &mut Paper, edit: Edit) {
        self.end_typing();
        edit.apply(paper, true);
        self.record(edit);
    }

    /// Move a block that was added a moment ago, as part of the step that added
    /// it. Returns false if the block has changed or gone since.
    pub(crate) fn move_added(
        &mut self,
        paper: &mut Paper,
        index: usize,
        block: &Block,
        y: f32,
    ) -> bool {
        if self.typing.is_some() || paper.blocks.get(index) != Some(block) {
            return false;
        }
        for edit in self.undo.iter_mut().rev() {
            // Only a later text could have been given or taken this place.
            let Edit::Text(change) = edit else { continue };
            if change.index > index {
                continue;
            }
            if change.index < index
                || change.before.is_some()
                || change.after.as_ref() != Some(block)
            {
                return false;
            }
            paper.blocks[index].at[1] = y;
            change.after = Some(paper.blocks[index].clone());
            return true;
        }
        false
    }

    pub(super) fn undo(&mut self, paper: &mut Paper) {
        self.end_typing();
        if let Some(edit) = self.undo.pop_back() {
            edit.apply(paper, false);
            self.redo.push(edit);
        }
    }

    pub(super) fn redo(&mut self, paper: &mut Paper) {
        self.end_typing();
        if let Some(edit) = self.redo.pop() {
            edit.apply(paper, true);
            self.undo.push_back(edit);
        }
    }
}
