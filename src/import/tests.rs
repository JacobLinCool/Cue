mod http;
use super::*;
use serde_json::Value;

#[test]
fn input_validation_precedes_upload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("測試.M4A");
    assert_eq!(mime_type(&path).unwrap(), "audio/m4a");
    assert_eq!(mime_type(Path::new("test.aif")).unwrap(), "audio/aiff");
    assert!(validate(&path).is_err());
    assert!(
        validate(&dir.path().join("test.mp4"))
            .unwrap_err()
            .contains("格式")
    );
    let file = std::fs::File::create(&path).unwrap();
    assert!(validate(&path).unwrap_err().contains("空"));
    file.set_len(MAX_BYTES + 1).unwrap();
    assert!(validate(&path).unwrap_err().contains("2 GB"));
    file.set_len(123).unwrap();
    validate(&path).unwrap();
    let (events, _cancel) = start(path, vec![Engine::Gemini("invalid key".into())], vec![]);
    assert!(
        matches!(events.recv().unwrap(), Event::Error(e) if e.contains("API Key") && !e.contains("invalid key"))
    );
}

fn response(text: &str, annotations: Value) -> Value {
    json!({"id":"interactions/abc","status":"completed","steps":[
        {"type":"user_input","content":[{"type":"text","text":"do not include"}]},
        {"type":"model_output","content":[{"type":"thought"},{"type":"text","text":text,"annotations":annotations}]}
    ]})
}

#[test]
fn word_offsets_preserve_unicode_spaces_and_punctuation() {
    let output: Interaction = serde_json::from_value(response("早安，早安！\nHello world.",json!([
        {"type":"word_info","start_index":0,"end_index":6,"start_offset":"0.500s","end_offset":"1s"},
        {"type":"word_info","start_index":9,"end_index":15,"start_offset":"1.1s","end_offset":"2.1s"},
        {"type":"word_info","text":"Hello","start_offset":"2.5s","end_offset":"3s"},
        {"type":"word_info","text":"world","start_offset":"3s","end_offset":"3.400s"}
    ]))).unwrap();
    let Event::Done { segments, elapsed } = output.transcript().unwrap() else {
        panic!()
    };
    assert_eq!(elapsed, 4);
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0].text, "早安，早安！");
    assert_eq!(segments[0].at, Some(0));
    assert_eq!(segments[1].text, "Hello world.");
    assert_eq!(segments[1].at, Some(2));
}

#[test]
fn rejects_bad_timings_invalid_utf8_offsets_and_empty_results() {
    for annotation in [
        json!({"type":"word_info","start_index":1,"end_index":3,"start_offset":"1s","end_offset":"2s"}),
        json!({"type":"word_info","text":"字","start_offset":"2s","end_offset":"1s"}),
        json!({"type":"word_info","text":"字","start_offset":"NaNs","end_offset":"1s"}),
        json!({"type":"word_info","text":"字","start_offset":"1s","end_offset":"-3s"}),
    ] {
        let output: Interaction =
            serde_json::from_value(response("字", json!([annotation]))).unwrap();
        assert!(output.transcript().is_err());
    }
    let silent: Interaction = serde_json::from_value(response("   ", json!([]))).unwrap();
    assert!(silent.transcript().is_err());
}

#[test]
#[ignore = "Uploads the supplied synthetic speech sample to Gemini and may incur charges"]
fn live_synthetic_audio() {
    let key = std::env::var("GEMINI_API_KEY").expect("Set GEMINI_API_KEY for the live test");
    let path = std::env::var_os("CUE_TEST_AUDIO")
        .map(PathBuf::from)
        .expect("Set CUE_TEST_AUDIO to a short synthetic speech file");
    validate(&path).unwrap();
    let (events, _cancel) = start(path, vec![Engine::Gemini(key)], vec![]);
    let mut warning = None;
    loop {
        match events
            .recv_timeout(Duration::from_secs(180))
            .expect("No response from Gemini")
        {
            Event::Progress(_) => {}
            Event::Warning(message) => warning = Some(message),
            Event::Done { segments, elapsed } => {
                assert!(warning.is_none(), "Remote cleanup failed");
                assert!(elapsed > 0 && !segments.is_empty());
                assert!(
                    segments
                        .iter()
                        .all(|s| s.at.is_some() && !s.text.is_empty())
                );
                break;
            }
            Event::Error(reason) => panic!("Import failed: {reason}"),
            Event::Cancelled => panic!("Import cancelled"),
        }
    }
}
