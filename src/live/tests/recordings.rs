use super::*;
use std::{fs, path::Path};

fn read_wav(path: &Path) -> Vec<u8> {
    let bytes = fs::read(path).unwrap();
    let uint = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let short = |at| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(uint(4) as usize, bytes.len() - 8);
    assert_eq!(&bytes[8..16], b"WAVEfmt ");
    assert_eq!((uint(16), short(20), short(22)), (16, 1, 1));
    assert_eq!((uint(24), uint(28)), (16_000, 32_000));
    assert_eq!((short(32), short(34)), (2, 16));
    assert_eq!(&bytes[36..40], b"data");
    assert_eq!(uint(40) as usize, bytes.len() - 44);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    bytes[44..].to_vec()
}

#[tokio::test(start_paused = true)]
async fn replay_does_not_duplicate_the_mix_and_stop_includes_the_partial_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mix.wav");
    let mut mic = vec![1200; FRAME];
    let mut system = vec![3200; FRAME];
    mic.extend([100; 83]);
    system.extend([300; 83]);
    let mut s = Session::with_input(mic, Some(system), Some(path.clone()));
    let mut first = s.servers.recv().await.unwrap();
    first.ready().await;
    first.start().await;
    let mix = first.audio().await;
    assert_eq!(mix, frame(0, 2200).pcm);
    first.send(json!({"goAway":{"timeLeft":"1s"}})).await;
    let mut second = s.servers.recv().await.unwrap();
    s.stop.send(()).unwrap();
    second.ready().await;
    second.start().await;
    assert_eq!(second.audio().await, mix);
    let tail = second.audio().await;
    assert_eq!(tail, 200i16.to_le_bytes().repeat(83));
    second.end().await;
    second.finalize("完成").await;
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert!(matches!(events.last(), Some(Event::RecordingSaved(p)) if *p == path));
    assert!(!events.iter().any(|e| matches!(e, Event::RecordingError(_))));
    assert_eq!(read_wav(&path), [mix, tail].concat());
}

#[tokio::test(start_paused = true)]
async fn recording_continues_after_gemini_refuses_until_stop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("interrupted.wav");
    let mut s = Session::with_input(vec![-1900; FRAME * 2 + 7], None, Some(path.clone()));
    let mut server = s.blocked_upload().await;
    server
        .send(json!({"error":{"code":403, "message":"secret"}}))
        .await;
    sleep(Duration::from_millis(30_050)).await;
    assert!(
        !s.task.is_finished(),
        "a refusal must not end the recording"
    );
    s.stop.send(()).unwrap();
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Refused(m) if m.contains("拒絕") && !m.contains("secret")))
    );
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::RecordingSaved(p) if *p == path))
    );
    let wav = read_wav(&path);
    let spoken = (-1900i16).to_le_bytes().repeat(FRAME * 2 + 7);
    assert_eq!(&wav[..spoken.len()], spoken);
    assert!(wav.len() >= FRAME * 2 * 300, "{} bytes", wav.len());
}

#[tokio::test(start_paused = true)]
async fn an_existing_recording_cannot_be_overwritten_and_transcription_continues() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing.wav");
    fs::write(&path, b"original").unwrap();
    let mut s = Session::with_input(vec![1200; FRAME], None, Some(path.clone()));
    let mut server = s.blocked_upload().await;
    s.stop.send(()).unwrap();
    assert_eq!(server.audio().await, frame(0, 1200).pcm);
    server.end().await;
    server.finalize("收音正常").await;
    s.task.await.unwrap().unwrap();
    let events: Vec<_> = s.events.try_iter().collect();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Final(t) if t == "收音正常"))
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::RecordingError(_)))
            .count(),
        1
    );
    assert!(!events.iter().any(|e| matches!(e, Event::RecordingSaved(_))));
    assert_eq!(fs::read(&path).unwrap(), b"original");
}

#[tokio::test(start_paused = true)]
async fn disabled_recording_does_not_emit_recording_events() {
    let mut s = Session::new();
    let mut server = s.blocked_upload().await;
    s.stop.send(()).unwrap();
    server.audio().await;
    server.end().await;
    server.finalize("完成").await;
    s.task.await.unwrap().unwrap();
    assert!(
        !s.events
            .try_iter()
            .any(|e| matches!(e, Event::RecordingSaved(_) | Event::RecordingError(_)))
    );
}

#[tokio::test(start_paused = true)]
async fn recording_does_not_wait_for_a_connection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("setup-failure.wav");
    let mut s = Session::with_input(vec![1200; FRAME], None, Some(path.clone()));
    // The server accepts the connection and never answers the setup.
    let _server = s.servers.recv().await.unwrap();
    sleep(Duration::from_millis(3_050)).await;
    s.stop.send(()).unwrap();
    assert!(s.task.await.unwrap().is_err());
    let events: Vec<_> = s.events.try_iter().collect();
    assert!(matches!(events[0], Event::Ready));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::RecordingSaved(p) if *p == path))
    );
    assert!(read_wav(&path).len() >= FRAME * 2 * 28);
}

#[tokio::test(start_paused = true)]
async fn local_wav_keeps_silence_that_the_transcriber_skips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("silence.wav");
    let mut samples = vec![0; FRAME];
    samples.extend([1500; FRAME]);
    let mut s = Session::with_input(samples, None, Some(path.clone()));
    let mut server = s.blocked_upload().await;
    s.stop.send(()).unwrap();
    let speech = server.audio().await;
    assert_eq!(speech, frame(0, 1500).pcm);
    server.end().await;
    server.finalize("收到").await;
    s.task.await.unwrap().unwrap();
    assert_eq!(read_wav(&path), [frame(0, 0).pcm, speech].concat());
}
