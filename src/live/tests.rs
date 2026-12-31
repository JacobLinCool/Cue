use super::*;
mod fallback;
mod long_session;
mod recordings;
mod soak;
mod turns;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader, DuplexStream, duplex},
    time::{advance, sleep},
};
use tokio_tungstenite::tungstenite::{Message, protocol::Role};

type Client = WebSocketStream<DuplexStream>;
struct Server(WebSocketStream<BufReader<DuplexStream>>);

async fn connect(tx: mpsc::UnboundedSender<Server>) -> stream::Result<Client> {
    // Setup fits in one write but a full 100 ms packet cannot.
    let (a, b) = duplex(512);
    let server = WebSocketStream::from_raw_socket(BufReader::new(b), Role::Server, None).await;
    tx.send(Server(server)).unwrap();
    Ok(WebSocketStream::from_raw_socket(a, Role::Client, None).await)
}

impl Server {
    async fn read(&mut self) -> Value {
        let msg = self.0.next().await.unwrap().unwrap();
        serde_json::from_slice(&msg.into_data()).unwrap()
    }

    async fn send(&mut self, v: Value) {
        self.0.send(Message::text(v.to_string())).await.unwrap();
    }

    async fn ready(&mut self) {
        let request = self.read().await;
        assert_eq!(request["setup"]["model"], "models/gemini-transcribe-live-1");
        assert_eq!(
            request["setup"]["realtimeInputConfig"]["automaticActivityDetection"]["disabled"],
            true
        );
        assert_eq!(
            request["setup"]["inputAudioTranscription"],
            json!({"languageCodes":["zh-TW"], "mode":"VERBATIM"})
        );
        assert!(request["setup"].get("sessionResumption").is_none());
        self.send(json!({"setupComplete":{}})).await;
    }

    async fn start(&mut self) {
        assert_eq!(
            self.read().await,
            json!({"realtimeInput":{"activityStart":{}}})
        );
    }

    async fn audio(&mut self) -> Vec<u8> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let packet = self.read().await;
        let audio = &packet["realtimeInput"]["audio"];
        assert_eq!(audio["mimeType"], "audio/pcm;rate=16000");
        STANDARD.decode(audio["data"].as_str().unwrap()).unwrap()
    }

    async fn end(&mut self) {
        assert_eq!(
            self.read().await,
            json!({"realtimeInput":{"activityEnd":{}}})
        );
    }

    async fn finalize(&mut self, text: &str) {
        self.send(json!({"serverContent":{"inputTranscription":{"text":text}}}))
            .await;
    }

    /// Gemini reports this for every activity, with or without a final.
    async fn activity_end(&mut self) {
        self.send(json!({"voiceActivity":{"audioOffset":"1s","type":"ACTIVITY_END"}}))
            .await;
    }
}

struct Session {
    servers: mpsc::UnboundedReceiver<Server>,
    stop: oneshot::Sender<()>,
    events: std::sync::mpsc::Receiver<Event>,
    task: tokio::task::JoinHandle<Result<()>>,
}

impl Session {
    fn new() -> Self {
        Self::with_frames(1)
    }

    fn with_frames(count: usize) -> Self {
        Self::with_input(vec![1200; FRAME * count], None, None)
    }

    fn with_input(
        mic_samples: Vec<i16>,
        system_samples: Option<Vec<i16>>,
        recording: Option<PathBuf>,
    ) -> Self {
        Self::with_backups(mic_samples, system_samples, recording, true, vec![])
    }

    fn with_backups(
        mic_samples: Vec<i16>,
        system_samples: Option<Vec<i16>>,
        recording: Option<PathBuf>,
        gemini: bool,
        backups: Vec<backup::Backup>,
    ) -> Self {
        Self::with_order(
            mic_samples,
            system_samples,
            recording,
            gemini,
            [vec![], backups],
        )
    }

    /// The backups before and after Gemini.
    fn with_order(
        mic_samples: Vec<i16>,
        system_samples: Option<Vec<i16>>,
        recording: Option<PathBuf>,
        gemini: bool,
        [before, after]: [Vec<backup::Backup>; 2],
    ) -> Self {
        let (out, events) = std::sync::mpsc::channel();
        let (stop, rx) = oneshot::channel();
        let (tx, servers) = mpsc::unbounded_channel();
        let task = tokio::spawn(async move {
            let (_control, changes) = mpsc::unbounded_channel();
            let mode = if system_samples.is_some() {
                Source::Both
            } else {
                Source::Mic
            };
            let mut capture = Capture::new(mode, changes);
            let mic = capture.routes.attach(0);
            assert!(mic.push(mic_samples));
            let _system = system_samples.map(|samples| {
                let system = capture.routes.attach(1);
                assert!(system.push(samples));
                system
            });
            session(
                &out,
                &["zh-TW".into()],
                rx,
                gemini.then_some(|| connect(tx.clone())),
                backup::Order {
                    before: &before,
                    after: &after,
                },
                capture,
                recording,
            )
            .await
        });
        Self {
            servers,
            stop,
            events,
            task,
        }
    }

    async fn blocked_upload(&mut self) -> Server {
        let mut server = self.servers.recv().await.unwrap();
        server.ready().await;
        server.start().await;
        assert!(!server.0.get_mut().fill_buf().await.unwrap().is_empty());
        server
    }
}

#[tokio::test(start_paused = true)]
async fn stop_cancels_setup_immediately_when_nobody_has_spoken() {
    let mut s = Session::with_frames(0);
    let mut server = s.servers.recv().await.unwrap();
    server.read().await;
    let start = Instant::now();
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    assert_eq!(start.elapsed(), Duration::ZERO);
    assert!(!s.events.try_iter().any(|e| matches!(e, Event::Gap(_))));
}

#[tokio::test(start_paused = true)]
async fn stop_reports_unflushed_audio_at_the_deadline() {
    let mut s = Session::new();
    let _server = s.blocked_upload().await;
    let start = Instant::now();
    s.stop.send(()).unwrap();
    let error = s.task.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("逾時"));
    assert!(
        s.events
            .try_iter()
            .any(|e| matches!(e, Event::Gap(msg) if msg.contains("末段音訊可能遺失")))
    );
    assert_eq!(start.elapsed(), STOP_GRACE);
}

#[tokio::test(start_paused = true)]
async fn slow_upload_and_final_transcript_share_one_stop_deadline() {
    let mut s = Session::new();
    let mut server = s.blocked_upload().await;
    let start = Instant::now();
    s.stop.send(()).unwrap();
    sleep(Duration::from_secs(2)).await;
    assert_eq!(server.audio().await, frame(0, 1200).pcm);
    server.end().await;
    sleep(Duration::from_millis(1900)).await;
    server.finalize("定稿").await;
    s.task.await.unwrap().unwrap();
    assert!(
        s.events
            .try_iter()
            .any(|e| matches!(e, Event::Final(text) if text == "定稿"))
    );
    assert!(start.elapsed() <= STOP_GRACE);
}

#[tokio::test(start_paused = true)]
async fn stop_during_reconnect_bounds_wait_for_unsent_audio() {
    let mut s = Session::new();
    drop(s.blocked_upload().await);
    let mut server = s.servers.recv().await.unwrap();
    server.read().await;
    let start = Instant::now();
    s.stop.send(()).unwrap();
    assert!(s.task.await.unwrap().is_err());
    assert_eq!(start.elapsed(), STOP_GRACE);
}

#[tokio::test(start_paused = true)]
async fn capture_keeps_running_while_a_new_handshake_is_pending() {
    let mut s = Session::with_frames(11);
    let mut server = s.blocked_upload().await;
    server.send(json!({"goAway":{"timeLeft":"2s"}})).await;
    let mut next = s.servers.recv().await.unwrap();
    sleep(Duration::from_millis(1050)).await;
    s.stop.send(()).unwrap();
    next.ready().await;
    next.start().await;
    for _ in 0..11 {
        assert_eq!(next.audio().await, frame(0, 1200).pcm);
    }
    next.end().await;
    next.finalize("最後一句").await;
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Levels(_)))
            .count(),
        11
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::TurnStarted(0)))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Final(_)))
            .count(),
        1
    );
}

#[tokio::test(start_paused = true)]
async fn a_long_outage_warns_once_and_the_session_carries_on() {
    let mut s = Session::new();
    drop(s.blocked_upload().await);
    let mut server = s.servers.recv().await.unwrap();
    sleep(Duration::from_secs(150)).await;
    assert!(!s.task.is_finished(), "an outage must not end the session");
    server = loop {
        // Older attempts have timed out. Answer the one still waiting.
        match s.servers.try_recv() {
            Ok(next) => server = next,
            Err(_) => break server,
        }
    };
    drop(server);
    let mut server = s.servers.recv().await.unwrap();
    server.ready().await;
    server.start().await;
    assert_eq!(server.audio().await, frame(0, 1200).pcm);
    for _ in 0..4 {
        assert_eq!(server.audio().await, frame(0, 0).pcm);
    }
    server.end().await;
    server.finalize("回來了").await;
    sleep(Duration::from_secs(1)).await;
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    let gaps = events.iter().filter(|e| matches!(e, Event::Gap(_)));
    assert_eq!(gaps.count(), 1);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Final(t) if t == "回來了"))
    );
}

#[tokio::test(start_paused = true)]
async fn rejected_setup_does_not_loop_or_echo_private_messages() {
    let mut s = Session::new();
    let mut server = s.servers.recv().await.unwrap();
    server.read().await;
    server
        .send(json!({"error":{"code":403, "message":"secret"}}))
        .await;
    let error = s.task.await.unwrap().unwrap_err().to_string();
    assert!(error.contains("拒絕"));
    assert!(!error.contains("secret"));
    assert!(
        !s.events
            .try_iter()
            .any(|e| format!("{e:?}").contains("secret"))
    );
    assert!(s.servers.try_recv().is_err());
}

fn frame(at: u64, sample: i16) -> Frame {
    Frame {
        at,
        pcm: sample.to_le_bytes().repeat(FRAME),
    }
}

#[tokio::test(start_paused = true)]
async fn replay_only_the_uncommitted_turn_even_when_speech_repeats() {
    let (tx, mut servers) = mpsc::unbounded_channel();
    let (out, events) = std::sync::mpsc::channel();
    let (input, rx) = mpsc::channel(100);
    let task = tokio::spawn(async move {
        let langs = vec!["zh-TW".into()];
        let lines = backup::Lines::new(&langs, &out, Default::default(), false);
        stream::transcribe(Some(|| connect(tx.clone())), &lines, rx).await
    });
    let mut first = servers.recv().await.unwrap();
    first.ready().await;
    // Digital silence ends a turn of any length, so these turns stay short.
    for sample in [1000, 0, 0, 0, 0, 2000, 2100, 0, 0, 0, 0, 3000] {
        input
            .send(frame(sample as u64 / 1000, sample))
            .await
            .unwrap();
    }
    drop(input);
    first.start().await;
    for sample in [1000, 0, 0, 0, 0] {
        assert_eq!(first.audio().await, frame(0, sample).pcm);
    }
    first.end().await;
    first.finalize("再說一次").await;
    first.start().await;
    assert_eq!(first.audio().await, frame(0, 2000).pcm);
    first
        .send(json!({"serverContent":{"interimInputTranscription":{"text":"再說"}}}))
        .await;
    first.send(json!({"goAway":{"timeLeft":"1s"}})).await;
    let mut second = servers.recv().await.unwrap();
    second.ready().await;
    second.start().await;
    for sample in [2000, 2100, 0, 0, 0, 0] {
        assert_eq!(second.audio().await, frame(0, sample).pcm);
    }
    second.end().await;
    // Server has all the audio but the reply is lost. Re-run this turn only.
    drop(second);
    let mut third = servers.recv().await.unwrap();
    third.ready().await;
    third.start().await;
    for sample in [2000, 2100, 0, 0, 0, 0] {
        assert_eq!(third.audio().await, frame(0, sample).pcm);
    }
    third.end().await;
    third
        .send(json!({"serverContent":{"turnComplete":true}}))
        .await;
    third.finalize("再說一次").await;
    // A stale copy already waiting on the socket must not finalize the next turn.
    third.finalize("再說一次").await;
    third.start().await;
    assert_eq!(third.audio().await, frame(0, 3000).pcm);
    third.end().await;
    third.finalize("下一句").await;
    task.await.unwrap().unwrap();
    let events: Vec<_> = events.try_iter().collect();
    assert_eq!(
        events
            .iter()
            .filter_map(|e| match e {
                Event::TurnStarted(t) => Some(*t),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(
        events
            .iter()
            .filter_map(|e| match e {
                Event::Final(s) => Some(s.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        ["再說一次", "再說一次", "下一句"]
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Preview(s) if s == "再說"))
    );
    assert!(!events.iter().any(|e| matches!(e, Event::Gap(_))));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Reconnected))
            .count(),
        2
    );
}

#[tokio::test(start_paused = true)]
async fn scheduled_renewal_needs_no_server_notice() {
    let (tx, mut servers) = mpsc::unbounded_channel();
    let (out, _events) = std::sync::mpsc::channel();
    let (input, rx) = mpsc::channel(10);
    let task = tokio::spawn(async move {
        let langs = vec!["zh-TW".into()];
        let lines = backup::Lines::new(&langs, &out, Default::default(), false);
        stream::transcribe(Some(|| connect(tx.clone())), &lines, rx).await
    });
    let mut first = servers.recv().await.unwrap();
    first.ready().await;
    input.send(frame(0, 1234)).await.unwrap();
    first.start().await;
    first.audio().await;
    advance(Duration::from_secs(9 * 60 + 30)).await;
    let mut second = servers.recv().await.unwrap();
    second.ready().await;
    drop(input);
    second.start().await;
    assert_eq!(second.audio().await, frame(0, 1234).pcm);
    second.end().await;
    second.finalize("完成").await;
    task.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn stopping_a_muted_session_never_needs_a_final() {
    let mut s = Session::with_frames(0);
    let mut server = s.servers.recv().await.unwrap();
    server.ready().await;
    sleep(Duration::from_secs(130)).await;
    let stop = Instant::now();
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    assert_eq!(stop.elapsed(), Duration::ZERO);
    assert!(!s.events.try_iter().any(|e| matches!(
        e,
        Event::TurnStarted(_) | Event::Reconnecting | Event::Gap(_)
    )));
    assert!(s.servers.try_recv().is_err());
}

#[tokio::test(start_paused = true)]
async fn an_empty_final_after_a_preview_keeps_the_preview_without_a_replay() {
    let mut s = Session::new();
    let mut server = s.servers.recv().await.unwrap();
    server.ready().await;
    server.start().await;
    assert_eq!(server.audio().await, frame(0, 1200).pcm);
    server
        .send(json!({"serverContent":{"interimInputTranscription":{"text":"還沒好"}}}))
        .await;
    for _ in 0..4 {
        assert_eq!(server.audio().await, frame(0, 0).pcm);
    }
    server.end().await;
    server.finalize("").await;
    sleep(Duration::from_secs(10)).await;
    assert!(
        s.servers.try_recv().is_err(),
        "the same audio gets the same answer"
    );
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Final(t) if t == "還沒好"))
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Reconnecting | Event::Gap(_)))
    );
}

#[tokio::test(start_paused = true)]
async fn a_lost_reply_replays_the_turn_until_a_final_arrives() {
    let mut s = Session::new();
    // A socket that never answers, not even with the end of the activity,
    // must not implicitly acknowledge audio.
    for attempt in 0..3 {
        let mut server = s.servers.recv().await.unwrap();
        server.ready().await;
        server.start().await;
        assert_eq!(server.audio().await, frame(0, 1200).pcm);
        for _ in 0..4 {
            assert_eq!(server.audio().await, frame(0, 0).pcm);
        }
        server.end().await;
        if attempt < 2 {
            sleep(Duration::from_secs(6)).await;
        } else {
            server.finalize("好了").await;
            s.stop.send(()).unwrap();
            s.task.await.unwrap().unwrap();
            break;
        }
    }
    let events: Vec<_> = s.events.try_iter().collect();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::TurnStarted(_)))
            .count(),
        1
    );
    let finals: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Final(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(finals, ["好了"]);
    assert!(!events.iter().any(|e| matches!(e, Event::Gap(_))));
}

// A turn whose reply never comes is skipped with a warning rather than
// replayed until the queue overflows and ends the whole session.
#[tokio::test(start_paused = true)]
async fn a_turn_that_never_gets_a_reply_is_skipped_and_later_turns_continue() {
    let mut speech = vec![1200; FRAME];
    speech.extend(vec![0; FRAME * 4]);
    speech.extend(vec![1500; FRAME]);
    let mut s = Session::with_input(speech, None, None);
    for _ in 0..stream::MAX_ATTEMPTS {
        let mut server = s.servers.recv().await.unwrap();
        server.ready().await;
        server.start().await;
        assert_eq!(server.audio().await, frame(0, 1200).pcm);
        for _ in 0..4 {
            assert_eq!(server.audio().await, frame(0, 0).pcm);
        }
        server.end().await;
        sleep(Duration::from_secs(6)).await;
    }
    let mut server = s.servers.recv().await.unwrap();
    server.ready().await;
    server.start().await;
    assert_eq!(server.audio().await, frame(0, 1500).pcm);
    for _ in 0..4 {
        assert_eq!(server.audio().await, frame(0, 0).pcm);
    }
    server.end().await;
    server.finalize("下一句").await;
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    let gaps: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Gap(msg) => Some(msg.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!(gaps[0].starts_with("00:00 起") && gaps[0].contains("已略過"));
    let finals: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Final(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(finals, ["下一句"]);
}

#[tokio::test(start_paused = true)]
async fn blocked_write_and_retryable_handshake_replay_the_same_pcm() {
    let mut s = Session::new();
    let _stalled = s.blocked_upload().await;
    let start = Instant::now();
    let mut retry = s.servers.recv().await.unwrap();
    assert_eq!(start.elapsed(), Duration::from_millis(3250));
    retry.read().await;
    retry.send(json!({"error":{"code":503}})).await;
    let mut next = s.servers.recv().await.unwrap();
    assert_eq!(start.elapsed(), Duration::from_millis(3750));
    next.ready().await;
    next.start().await;
    assert_eq!(next.audio().await, frame(0, 1200).pcm);
    for _ in 0..4 {
        assert_eq!(next.audio().await, frame(0, 0).pcm);
    }
    next.end().await;
    next.finalize("一次").await;
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Final(_)))
            .count(),
        1
    );
    assert_eq!(
        events.iter().filter(|e| matches!(e, Event::Ready)).count(),
        1
    );
}
