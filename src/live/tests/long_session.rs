use super::*;

#[tokio::test(start_paused = true)]
async fn twenty_one_minutes_rotate_twice_without_replaying_confirmed_turns() {
    const TURNS: u64 = 84;
    const TURNS_PER_CONNECTION: u64 = 36;
    const FRAMES_PER_TURN: u64 = 150;
    let (tx, mut servers) = mpsc::unbounded_channel();
    let (out, events) = std::sync::mpsc::channel();
    let (input, rx) = mpsc::channel(1);
    let task = tokio::spawn(async move {
        let langs = vec!["zh-TW".into()];
        let lines = backup::Lines::new(&langs, &out, Default::default(), false);
        stream::transcribe(Some(|| connect(tx.clone())), &lines, rx).await
    });

    let mut server = servers.recv().await.unwrap();
    server.ready().await;
    let start = Instant::now();
    for turn in 0..TURNS {
        for index in 0..FRAMES_PER_TURN {
            let seq = turn * FRAMES_PER_TURN + index;
            let sample = i16::try_from(1000 + seq).unwrap();
            // A distinct level identifies each full 100 ms frame.
            input.send(frame(seq / 10, sample)).await.unwrap();
            if index == 0 {
                if turn > 0 && turn.is_multiple_of(TURNS_PER_CONNECTION) {
                    // No GoAway. The 9-minute final should retire the old socket,
                    // and the first frame of this turn should open the next one.
                    let mut next = timeout(FRAME_TIME, servers.recv()).await.unwrap().unwrap();
                    assert_eq!(start.elapsed(), Duration::from_secs(turn * 15));
                    assert!(!matches!(
                        server.0.next().await,
                        Some(Ok(Message::Text(_) | Message::Binary(_)))
                    ));
                    next.ready().await;
                    server = next;
                }
                server.start().await;
            }
            assert!(server.audio().await == frame(0, sample).pcm, "frame {seq}");
            advance(FRAME_TIME).await;
        }
        server.end().await;
        assert_eq!(start.elapsed(), Duration::from_secs((turn + 1) * 15));
        server.finalize(&format!("句子 {turn}")).await;
    }
    drop(input);
    task.await.unwrap().unwrap();
    assert!(servers.try_recv().is_err());
    assert_eq!(start.elapsed(), Duration::from_secs(21 * 60));

    let mut events = events.into_iter();
    assert!(matches!(events.next(), Some(Event::Connecting)));
    assert!(matches!(events.next(), Some(Event::Using(Engine::Gemini))));
    for turn in 0..TURNS {
        assert!(matches!(events.next(), Some(Event::TurnStarted(at)) if at == turn * 15));
        if turn > 0 && turn.is_multiple_of(TURNS_PER_CONNECTION) {
            assert!(matches!(events.next(), Some(Event::Reconnecting)));
            assert!(matches!(events.next(), Some(Event::Reconnected)));
        }
        assert!(
            matches!(events.next(), Some(Event::Final(text)) if text == format!("句子 {turn}"))
        );
    }
    assert!(events.next().is_none());
}
