// Where turns start and end, and how long a sent turn waits for its final.
// The cases follow replies observed from Gemini Transcribe Live 1.
use super::*;

struct Direct {
    servers: mpsc::UnboundedReceiver<Server>,
    events: std::sync::mpsc::Receiver<Event>,
    task: tokio::task::JoinHandle<Result<()>>,
}

/// Frames go straight to the transport, as many at once as the test sends.
fn direct(capacity: usize) -> (mpsc::Sender<Frame>, Direct) {
    let (tx, servers) = mpsc::unbounded_channel();
    let (out, events) = std::sync::mpsc::channel();
    let (input, rx) = mpsc::channel(capacity);
    let task = tokio::spawn(async move {
        let langs = vec!["zh-TW".into()];
        let lines = backup::Lines::new(&langs, &out, Default::default(), false);
        stream::transcribe(Some(|| connect(tx.clone())), &lines, rx).await
    });
    (
        input,
        Direct {
            servers,
            events,
            task,
        },
    )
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

fn starts(events: &[Event]) -> Vec<u64> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::TurnStarted(at) => Some(*at),
            _ => None,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_turn_gemini_finishes_without_a_final_keeps_its_preview_and_is_not_replayed() {
    let mut speech = vec![1200; FRAME];
    speech.extend(vec![0; FRAME * 4]);
    speech.extend(vec![1500; FRAME]);
    let mut s = Session::with_input(speech, None, None);
    let mut server = s.servers.recv().await.unwrap();
    server.ready().await;
    server.start().await;
    assert_eq!(server.audio().await, frame(0, 1200).pcm);
    for _ in 0..4 {
        assert_eq!(server.audio().await, frame(0, 0).pcm);
    }
    server.end().await;
    // Gemini previews a word, reports the end of the activity, and never finalizes.
    server
        .send(json!({"serverContent":{"interimInputTranscription":{"text":"嗯"}}}))
        .await;
    server.activity_end().await;
    let finished = Instant::now();
    let mut next = s.servers.recv().await.unwrap();
    assert!(
        finished.elapsed() <= Duration::from_secs(2) + FRAME_TIME,
        "{:?}",
        finished.elapsed()
    );
    next.ready().await;
    next.start().await;
    assert_eq!(
        next.audio().await,
        frame(0, 1500).pcm,
        "the next turn, not a replay"
    );
    for _ in 0..4 {
        assert_eq!(next.audio().await, frame(0, 0).pcm);
    }
    next.end().await;
    next.finalize("下一句").await;
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert_eq!(finals(&events), ["嗯", "下一句"]);
    assert!(!events.iter().any(|e| matches!(e, Event::Gap(_))));
}

#[tokio::test(start_paused = true)]
async fn a_turn_gemini_finishes_without_any_text_writes_nothing() {
    let (input, mut d) = direct(100);
    let mut server = d.servers.recv().await.unwrap();
    server.ready().await;
    for sample in [1000, 0, 0, 0, 0, 2000, 0, 0, 0, 0] {
        input
            .send(frame(sample as u64 / 1000, sample))
            .await
            .unwrap();
    }
    drop(input);
    server.start().await;
    for sample in [1000, 0, 0, 0, 0] {
        assert_eq!(server.audio().await, frame(0, sample).pcm);
    }
    server.end().await;
    server.activity_end().await;
    let mut next = d.servers.recv().await.unwrap();
    next.ready().await;
    next.start().await;
    assert_eq!(next.audio().await, frame(0, 2000).pcm);
    for _ in 0..4 {
        assert_eq!(next.audio().await, frame(0, 0).pcm);
    }
    next.end().await;
    next.finalize("第二段").await;
    d.task.await.unwrap().unwrap();
    let events: Vec<_> = d.events.try_iter().collect();
    assert_eq!(finals(&events), ["第二段"]);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Preview(t) if t.is_empty()))
    );
}

/// Gemini closes a connection without audio for 60 s like this.
async fn abort(server: &mut Server) {
    use tokio_tungstenite::tungstenite::protocol::{CloseFrame, frame::coding::CloseCode};
    server
        .0
        .close(Some(CloseFrame {
            code: CloseCode::Policy,
            reason: "The operation was aborted.".into(),
        }))
        .await
        .unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_policy_close_after_setup_reconnects_instead_of_ending_the_session() {
    let (input, mut d) = direct(100);
    let mut first = d.servers.recv().await.unwrap();
    first.ready().await;
    abort(&mut first).await;
    sleep(Duration::from_secs(1)).await;
    for sample in [1200, 0, 0, 0, 0] {
        input.send(frame(1, sample)).await.unwrap();
    }
    drop(input);
    let mut second = d.servers.recv().await.unwrap();
    second.ready().await;
    second.start().await;
    for sample in [1200, 0, 0, 0, 0] {
        assert_eq!(second.audio().await, frame(0, sample).pcm);
    }
    second.end().await;
    second.finalize("還在").await;
    d.task.await.unwrap().unwrap();
    let events: Vec<_> = d.events.try_iter().collect();
    assert_eq!(finals(&events), ["還在"]);
}

#[tokio::test(start_paused = true)]
async fn a_policy_close_during_setup_is_still_a_rejection() {
    let mut s = Session::new();
    let mut server = s.servers.recv().await.unwrap();
    server.read().await;
    abort(&mut server).await;
    let error = s.task.await.unwrap().unwrap_err().to_string();
    assert!(error.contains("拒絕"), "{error}");
    assert!(s.servers.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn an_activity_report_owed_by_the_last_turn_does_not_end_the_next() {
    let (input, mut d) = direct(100);
    let mut server = d.servers.recv().await.unwrap();
    server.ready().await;
    for sample in [1000, 0, 0, 0, 0, 2000, 0, 0, 0, 0] {
        input
            .send(frame(sample as u64 / 1000, sample))
            .await
            .unwrap();
    }
    drop(input);
    server.start().await;
    for sample in [1000, 0, 0, 0, 0] {
        assert_eq!(server.audio().await, frame(0, sample).pcm);
    }
    server.end().await;
    server.finalize("一").await;
    // The next turn is queued, so it is sent before the report for the first arrives.
    server.start().await;
    for sample in [2000, 0, 0, 0, 0] {
        assert_eq!(server.audio().await, frame(0, sample).pcm);
    }
    server.end().await;
    server.activity_end().await;
    sleep(Duration::from_secs(3)).await;
    server.finalize("二").await;
    d.task.await.unwrap().unwrap();
    let events: Vec<_> = d.events.try_iter().collect();
    assert_eq!(finals(&events), ["一", "二"]);
    assert!(d.servers.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn a_turn_sent_faster_than_real_time_gets_longer_to_finalize() {
    let (input, mut d) = direct(200);
    let mut server = d.servers.recv().await.unwrap();
    server.ready().await;
    for i in 0..150 {
        input.send(frame(i / 10, 1200)).await.unwrap();
    }
    drop(input);
    server.start().await;
    for _ in 0..150 {
        assert_eq!(server.audio().await, frame(0, 1200).pcm);
    }
    server.end().await;
    // Gemini needed about 4 s for a 15 s burst. Allow well past the 5 s
    // that a turn sent in real time gets.
    sleep(Duration::from_secs(9)).await;
    server.finalize("十五秒").await;
    d.task.await.unwrap().unwrap();
    let events: Vec<_> = d.events.try_iter().collect();
    assert_eq!(finals(&events), ["十五秒"]);
    assert!(d.servers.try_recv().is_err(), "no replay");
}

#[tokio::test(start_paused = true)]
async fn a_word_between_short_pauses_stays_with_the_speech_after_it() {
    let (input, mut d) = direct(100);
    let mut server = d.servers.recv().await.unwrap();
    server.ready().await;
    // A word, a pause that stays above digital silence, then the next sentence.
    let mut levels = vec![1000];
    levels.extend([300; 4]);
    levels.extend([2000; 30]);
    levels.extend([300; 4]);
    for (i, level) in levels.iter().enumerate() {
        input.send(frame(i as u64 / 10, *level)).await.unwrap();
    }
    drop(input);
    server.start().await;
    for level in &levels {
        assert_eq!(server.audio().await, frame(0, *level).pcm);
    }
    server.end().await;
    server.finalize("一整句").await;
    d.task.await.unwrap().unwrap();
    let events: Vec<_> = d.events.try_iter().collect();
    assert_eq!(starts(&events), [0]);
    assert_eq!(finals(&events), ["一整句"]);
}

#[tokio::test(start_paused = true)]
async fn room_noise_alone_starts_no_turn_and_a_soft_onset_is_kept() {
    let (input, mut d) = direct(100);
    let mut server = d.servers.recv().await.unwrap();
    server.ready().await;
    for i in 0..20 {
        input.send(frame(i / 10, 300)).await.unwrap();
    }
    input.send(frame(2, 1200)).await.unwrap();
    for _ in 0..4 {
        input.send(frame(2, 0)).await.unwrap();
    }
    drop(input);
    server.start().await;
    for level in [300, 300, 300, 1200, 0, 0, 0, 0] {
        assert_eq!(server.audio().await, frame(0, level).pcm);
    }
    server.end().await;
    server.finalize("輕聲").await;
    d.task.await.unwrap().unwrap();
    let events: Vec<_> = d.events.try_iter().collect();
    // The turn starts with the first kept frame, 1.7 s in.
    assert_eq!(starts(&events), [1]);
    assert_eq!(finals(&events), ["輕聲"]);
}

#[tokio::test(start_paused = true)]
async fn a_quiet_room_releases_the_connection_and_speech_opens_a_new_one() {
    let (input, mut d) = direct(10);
    let mut first = d.servers.recv().await.unwrap();
    first.ready().await;
    let start = Instant::now();
    // Gemini closes a connection without audio after 60 s. Cue lets go first.
    let released = tokio::spawn(async move {
        while let Some(Ok(_)) = first.0.next().await {}
        start.elapsed()
    });
    let feeder = tokio::spawn(async move {
        for i in 0..1000 {
            input.send(frame(i / 10, 300)).await.unwrap();
            sleep(FRAME_TIME).await;
        }
        input.send(frame(100, 1200)).await.unwrap();
        for _ in 0..4 {
            input.send(frame(100, 0)).await.unwrap();
        }
    });
    let mut second = d.servers.recv().await.unwrap();
    assert!(
        start.elapsed() >= Duration::from_secs(100),
        "{:?}",
        start.elapsed()
    );
    second.ready().await;
    second.start().await;
    for level in [300, 300, 300, 1200, 0, 0, 0, 0] {
        assert_eq!(second.audio().await, frame(0, level).pcm);
    }
    second.end().await;
    second.finalize("終於").await;
    feeder.await.unwrap();
    d.task.await.unwrap().unwrap();
    let released = released.await.unwrap();
    assert!(released < Duration::from_secs(60), "{released:?}");
    let events: Vec<_> = d.events.try_iter().collect();
    assert_eq!(starts(&events), [99]);
    assert_eq!(finals(&events), ["終於"]);
}
