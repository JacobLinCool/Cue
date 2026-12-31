// Which transcriber takes a turn, when it hands back to Gemini, and that no
// failure of any of them ends the capture.
use super::*;
use backup::{Backup, Trouble};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

type Answer = std::result::Result<&'static str, Trouble>;

/// A backup that always answers the same, and counts how often it is asked.
fn fake(name: &str, answer: Answer) -> (Backup, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let engine = match name {
        "local" => Engine::Local,
        name => Engine::Service(name.into()),
    };
    let backup = Backup::new(engine, false, move |_| {
        count.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move { answer.map(str::to_owned) })
    });
    (backup, calls)
}

/// Sentences of one frame each. Digital silence of half a second ends each.
fn sentences(count: usize) -> Vec<i16> {
    let mut samples = Vec::new();
    for _ in 0..count {
        samples.extend([1200; FRAME]);
        samples.extend([0; FRAME * 5]);
    }
    samples
}

fn finals(events: &[Event]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Final(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn engines(events: &[Event]) -> Vec<Engine> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Using(engine) => Some(engine.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn without_a_gemini_key_the_backups_do_all_the_work() {
    let (local, _) = fake("local", Ok("本機"));
    let s = Session::with_backups(sentences(2), None, None, false, vec![local]);
    sleep(Duration::from_secs(4)).await;
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert_eq!(finals(&events), ["本機", "本機"]);
    assert_eq!(engines(&events), [Engine::Local]);
    assert!(!events.iter().any(|e| matches!(e, Event::Gap(_))));
}

#[tokio::test(start_paused = true)]
async fn backups_are_tried_in_order_and_a_failed_one_rests() {
    let (down, asked) = fake("first", Err(Trouble::Temporary));
    let (local, _) = fake("local", Ok("本機"));
    let s = Session::with_backups(sentences(5), None, None, false, vec![down, local]);
    sleep(Duration::from_secs(8)).await;
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert_eq!(finals(&events), ["本機"; 5]);
    assert_eq!(asked.load(Ordering::Relaxed), 1);
}

#[tokio::test(start_paused = true)]
async fn an_unreachable_gemini_hands_over_within_seconds_and_takes_back() {
    let (local, _) = fake("local", Ok("本機"));
    let mut s = Session::with_backups(sentences(1), None, None, true, vec![local]);
    // Connections open but nothing answers them.
    let mut silent = vec![s.servers.recv().await.unwrap()];
    let start = Instant::now();
    let first = loop {
        sleep(Duration::from_millis(100)).await;
        silent.extend(s.servers.try_recv());
        if let Some(text) = s.events.try_iter().find_map(|e| match e {
            Event::Final(text) => Some(text),
            _ => None,
        }) {
            break text;
        }
    };
    assert_eq!(first, "本機");
    assert!(
        start.elapsed() <= stream::SWITCH_AFTER + Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    // The next probe is answered, and Gemini is in charge again.
    let mut server = s.servers.recv().await.unwrap();
    server.ready().await;
    sleep(Duration::from_millis(200)).await;
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert_eq!(engines(&events), [Engine::Gemini]);
    assert!(events.iter().any(|e| matches!(e, Event::Reconnected)));
}

#[tokio::test(start_paused = true)]
async fn a_turn_cut_off_in_gemini_is_finished_by_the_backup_once() {
    let (local, asked) = fake("local", Ok("完整的一句"));
    let mut s = Session::with_backups(sentences(1), None, None, true, vec![local]);
    let mut server = s.blocked_upload().await;
    server.send(json!({"error":{"code":403}})).await;
    sleep(Duration::from_secs(3)).await;
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert_eq!(finals(&events), ["完整的一句"]);
    assert_eq!(asked.load(Ordering::Relaxed), 1);
    assert_eq!(engines(&events), [Engine::Gemini, Engine::Local]);
    let starts = events.iter().filter(|e| matches!(e, Event::TurnStarted(_)));
    assert_eq!(starts.count(), 1);
}

#[tokio::test(start_paused = true)]
async fn when_everything_fails_the_recording_goes_on_with_one_warning() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("all-down.wav");
    let (down, _) = fake("first", Err(Trouble::Refused));
    let s = Session::with_backups(sentences(4), None, Some(path.clone()), false, vec![down]);
    sleep(Duration::from_millis(10_050)).await;
    assert!(!s.task.is_finished());
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    let gaps: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Gap(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0].contains("錄音仍在繼續"));
    assert!(finals(&events).is_empty());
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::RecordingSaved(p) if *p == path))
    );
    assert!(std::fs::metadata(&path).unwrap().len() as usize >= FRAME * 2 * 95);
}

#[tokio::test(start_paused = true)]
async fn a_model_before_gemini_does_the_work_without_a_connection() {
    let (local, _) = fake("local", Ok("本機"));
    let order = [vec![local], vec![]];
    let mut s = Session::with_order(sentences(2), None, None, true, order);
    sleep(Duration::from_secs(4)).await;
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert_eq!(finals(&events), ["本機", "本機"]);
    assert_eq!(engines(&events), [Engine::Local]);
    assert!(!events.iter().any(|e| matches!(e, Event::Connecting)));
    assert!(s.servers.try_recv().is_err(), "Gemini was not needed");
}

#[tokio::test(start_paused = true)]
async fn gemini_takes_the_turn_that_the_preferred_one_failed_and_hands_back() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    // Fails once, then works.
    let service = Backup::new(Engine::Service("first".into()), false, move |_| {
        let failed = count.fetch_add(1, Ordering::Relaxed) == 0;
        Box::pin(async move {
            if failed {
                Err(Trouble::Temporary)
            } else {
                Ok("服務".to_owned())
            }
        })
    });
    let mut audio = sentences(1);
    // Longer than a failed one rests.
    audio.extend(vec![0; FRAME * 350]);
    audio.extend(sentences(1));
    let (out, events) = std::sync::mpsc::channel();
    let (tx, mut servers) = mpsc::unbounded_channel();
    let (input, rx) = mpsc::channel(10);
    let task = tokio::spawn(async move {
        let langs = vec!["zh-TW".into()];
        let before = [service];
        let order = backup::Order {
            before: &before,
            after: &[],
        };
        let lines = backup::Lines::new(&langs, &out, order, false);
        stream::transcribe(Some(|| connect(tx.clone())), &lines, rx).await
    });
    let feed = tokio::spawn(async move {
        for (i, pcm) in audio.chunks(FRAME).enumerate() {
            let pcm = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
            let at = i as u64 / 10;
            input.send(Frame { at, pcm }).await.unwrap();
            sleep(Duration::from_millis(100)).await;
        }
    });
    let mut server = servers.recv().await.unwrap();
    server.ready().await;
    server.start().await;
    // From its first sample, although the other one had all of it already.
    assert_eq!(server.audio().await, frame(0, 1200).pcm);
    for _ in 0..4 {
        server.audio().await;
    }
    server.end().await;
    server.finalize("雲端").await;
    feed.await.unwrap();
    task.await.unwrap().unwrap();
    let events: Vec<_> = events.try_iter().collect();
    assert_eq!(finals(&events), ["雲端", "服務"]);
    assert_eq!(
        engines(&events),
        [Engine::Gemini, Engine::Service("first".into())]
    );
    assert!(!events.iter().any(|e| matches!(e, Event::Gap(_))));
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}
