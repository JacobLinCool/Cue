use super::{Desk, begin_transcription, click, credentials, flush, open_example};
use crate::composer::{PAUSE, Place};
use cue_notes::{
    Book,
    assist::{Assistant, Job, Tool},
    live::Event,
};
use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use std::{fs, path::Path, time::Duration};
use tokio::sync::{mpsc::UnboundedReceiver, oneshot};

/// The example during a recording, with a key and the test in place of Gemini.
fn listen<'a>(
    cx: &'a mut TestAppContext,
    path: &Path,
) -> (
    Entity<Desk>,
    UnboundedReceiver<Job>,
    oneshot::Receiver<()>,
    &'a mut VisualTestContext,
) {
    let (desk, cx) = open_example(cx, path.into());
    cx.simulate_resize(size(px(1080.), px(720.)));
    let (jobs, stop) = desk.update(cx, |s, cx| {
        credentials::save(&s.key_path, "testkey").unwrap();
        let (assistant, jobs) = Assistant::channel();
        s.assistant = assistant;
        s.book.paper = Default::default();
        let stop = begin_transcription(s);
        s.poll(cx);
        (jobs, stop)
    });
    cx.run_until_parked();
    (desk, jobs, stop, cx)
}

fn say(desk: &Entity<Desk>, cx: &mut VisualTestContext, at: u64, text: &str) {
    desk.update(cx, |s, cx| {
        s.tx.send(Event::TurnStarted(at)).unwrap();
        s.tx.send(Event::Final(text.into())).unwrap();
        s.poll(cx);
    });
    cx.run_until_parked();
}

fn pause(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(PAUSE);
    cx.run_until_parked();
}

fn beside(desk: &Entity<Desk>, cx: &mut VisualTestContext, row: &'static str, note: usize) {
    let row = cx.debug_bounds(row).unwrap();
    desk.read_with(cx, |s, _| {
        let y = s.surface().bounds.get().top() + px(s.book.paper.blocks[note].at[1]);
        assert!(
            y >= row.top() && y < row.top() + px(8.),
            "{y:?} is not beside {row:?}"
        );
    });
}

fn place(s: &Desk) -> Place {
    (s.library.active_path(), 0)
}

#[gpui::test]
fn a_hasty_draft_becomes_a_readable_note_beside_its_sentence(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("talk.cue.json");
    let (desk, mut jobs, _stop, cx) = listen(cx, &path);
    click(cx, "composer-input-0");
    cx.simulate_keystrokes("w h y");
    assert!(jobs.try_recv().is_err());
    pause(cx);
    let Ok(Job::Suggest {
        tools,
        finder,
        draft,
        lines,
        row,
        reply,
    }) = jobs.try_recv()
    else {
        panic!("no suggestions asked for")
    };
    let gemini = [Tool::Gemini("testkey".into())];
    assert_eq!((&tools[..], draft.as_str()), (&gemini[..], "why"));
    assert_eq!((finder, row), (None, Some(3)));
    assert_eq!(lines.last().unwrap().text, "接下來介紹 EMA 的作用。");
    let options = ["Why EMA?", "Why JEPA?", "Why collapse?"];
    reply.send(Ok(options.map(String::from).into())).unwrap();
    cx.run_until_parked();
    // The most likely one is nearest to the field.
    let first = cx.debug_bounds("suggestion-0-0").unwrap();
    let second = cx.debug_bounds("suggestion-0-1").unwrap();
    assert!(second.bottom() <= first.top());
    assert!(first.bottom() <= cx.debug_bounds("composer-input-0").unwrap().top());

    // The talk goes on while the note is being chosen.
    say(&desk, cx, 2, "一句新的話");
    cx.simulate_keystrokes("up up enter");
    let follow = desk.read_with(cx, |s, _| {
        assert_eq!(s.book.paper.blocks[0].text, "Why JEPA?");
        assert!(s.composers[&place(s)].is_empty());
        s.follow
    });
    assert!(follow);
    beside(&desk, cx, "segment-3", 0);

    let Ok(Job::Place {
        note,
        lines,
        written,
        reply,
        ..
    }) = jobs.try_recv()
    else {
        panic!("no sentence asked for")
    };
    assert!(note.contains("Why JEPA?") && note.contains("why"));
    assert_eq!(lines.len(), 5);
    assert!(written.is_some());
    // A note taken meanwhile must not be moved instead.
    cx.simulate_keystrokes("o k enter");
    reply.send(Some(0)).unwrap();
    cx.run_until_parked();
    beside(&desk, cx, "segment-0", 0);
    flush(&desk, cx);
    let saved = Book::load(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved.paper.blocks.len(), 2);
    assert_eq!(saved.paper.blocks[1].text, "ok");

    // When the model fails, the time decides.
    let Ok(Job::Place { reply, .. }) = jobs.try_recv() else {
        panic!("no sentence asked for")
    };
    let by_time = desk.read_with(cx, |s, _| s.book.paper.blocks[1].at);
    reply.send(None).unwrap();
    cx.run_until_parked();
    desk.read_with(cx, |s, _| {
        assert_eq!(s.book.paper.blocks[1].at, by_time);
        // It was begun during sentence 3, where the first note was then.
        let row = f32::from(s.row_top(3).unwrap());
        assert!(by_time[1] > row && by_time[1] < row + 40.);
    });

    // Being moved is not a step of its own.
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes("cmd-z cmd-z");
    desk.read_with(cx, |s, _| {
        assert!(s.book.paper.blocks.is_empty() && !s.history().can_undo())
    });
}

#[gpui::test]
fn a_note_written_slowly_belongs_to_the_present(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, _jobs, _stop, cx) = listen(cx, &dir.path().join("talk.cue.json"));
    click(cx, "composer-input-0");
    cx.simulate_keystrokes("a");
    desk.update(cx, |s, _| {
        let place = place(s);
        s.composers
            .get_mut(&place)
            .unwrap()
            .backdate(Duration::from_secs(31));
        *s.clock.as_mut().unwrap() -= Duration::from_secs(31);
    });
    say(&desk, cx, 20, "後來說的話");
    cx.simulate_keystrokes("enter");
    beside(&desk, cx, "segment-4", 0);
    // Two notes about one sentence do not cover each other.
    cx.simulate_keystrokes("b enter");
    desk.read_with(cx, |s, _| {
        let blocks = &s.book.paper.blocks;
        assert!(blocks[1].at[1] >= blocks[0].at[1] + 32.);
    });
}

#[gpui::test]
fn the_field_grows_to_a_limit_and_keeps_line_breaks(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, _jobs, _stop, cx) = listen(cx, &dir.path().join("talk.cue.json"));
    click(cx, "composer-input-0");
    let height = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.debug_bounds("composer-input-0").unwrap().size.height
    };
    let one = height(cx);
    cx.simulate_keystrokes("a shift-enter b");
    let two = height(cx);
    assert!(two > one);
    for _ in 0..4 {
        cx.simulate_keystrokes("shift-enter b");
    }
    let six = height(cx);
    for _ in 0..6 {
        cx.simulate_keystrokes("shift-enter b");
    }
    assert!(six > two);
    assert_eq!(height(cx), six);
    cx.simulate_keystrokes("enter");
    desk.read_with(cx, |s, _| {
        assert_eq!(
            s.book.paper.blocks[0].text,
            format!("a{}", "\nb".repeat(11))
        );
    });
    assert_eq!(height(cx), one);
    // Nothing to send, and the letters are not shortcuts for the canvas.
    cx.simulate_keystrokes("enter space enter");
    desk.read_with(cx, |s, _| assert_eq!(s.book.paper.blocks.len(), 1));
}

#[gpui::test]
fn typing_on_drops_an_answer_and_escape_hides_the_options(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, mut jobs, _stop, cx) = listen(cx, &dir.path().join("talk.cue.json"));
    click(cx, "composer-input-0");
    cx.simulate_keystrokes("a");
    pause(cx);
    let Ok(Job::Suggest { reply, .. }) = jobs.try_recv() else {
        panic!()
    };
    cx.simulate_keystrokes("b");
    assert!(reply.is_closed());
    pause(cx);
    let Ok(Job::Suggest { reply, draft, .. }) = jobs.try_recv() else {
        panic!()
    };
    assert_eq!(draft, "ab");
    reply.send(Ok(vec!["Option".into()])).unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("suggestion-0-0").is_some());
    // Options for an earlier draft cannot be taken by accident.
    cx.simulate_keystrokes("c up enter");
    desk.read_with(cx, |s, _| assert_eq!(s.book.paper.blocks[0].text, "abc"));

    cx.simulate_keystrokes("d");
    pause(cx);
    let job = std::iter::from_fn(|| jobs.try_recv().ok()).last();
    let Some(Job::Suggest { reply, .. }) = job else {
        panic!()
    };
    reply.send(Ok(vec!["Option".into()])).unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes("up escape escape enter");
    desk.read_with(cx, |s, _| assert_eq!(s.book.paper.blocks[1].text, "d"));
}

#[gpui::test]
fn without_a_key_notes_are_still_placed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (desk, mut jobs, _stop, cx) = listen(cx, &dir.path().join("talk.cue.json"));
    if std::env::var_os("GEMINI_API_KEY").is_some() {
        return;
    }
    desk.update(cx, |s, _| fs::remove_file(&s.key_path).unwrap());
    click(cx, "composer-input-0");
    cx.simulate_keystrokes("a");
    pause(cx);
    cx.simulate_keystrokes("enter");
    assert!(jobs.try_recv().is_err());
    beside(&desk, cx, "segment-3", 0);
    // With the transcript folded there is no sentence to stand beside.
    click(cx, "fold-0");
    click(cx, "composer-input-0");
    cx.simulate_keystrokes("b enter");
    desk.read_with(cx, |s, _| assert_eq!(s.book.paper.blocks.len(), 2));
}
