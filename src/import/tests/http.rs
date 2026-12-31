//! Exercise the real request builders and streaming body with no sockets or API key.
use super::*;
use http_body_util::BodyExt;
use std::cell::{Cell, RefCell};

#[derive(PartialEq, Copy, Clone)]
enum Scenario {
    Success,
    Cancel,
    Rejected,
    BadUploadUrl,
    CleanupFailed,
    PartialOutput,
}

struct Fake {
    scenario: Scenario,
    audio: Vec<u8>,
    file: RefCell<String>,
    calls: RefCell<Vec<String>>,
    cancel: Cell<Option<oneshot::Sender<()>>>,
}

fn reply(status: u16, body: Value) -> Response {
    ::http::Response::builder()
        .status(status)
        .body(serde_json::to_vec(&body).unwrap())
        .unwrap()
        .into()
}

impl Transport for Fake {
    async fn execute(&self, request: RequestBuilder) -> reqwest::Result<Response> {
        let mut request = request.build()?;
        let path = request.url().path().to_owned();
        let route = format!("{} {path}", request.method());
        self.calls.borrow_mut().push(route.clone());
        assert_eq!(request.url().origin(), Url::parse(API).unwrap().origin());
        let data = request
            .body_mut()
            .take()
            .unwrap_or_default()
            .collect()
            .await
            .unwrap()
            .to_bytes();
        let headers = request.headers();
        if path == "/upload/bytes" {
            assert!(!headers.contains_key("x-goog-api-key"));
        } else {
            assert_eq!(headers["x-goog-api-key"], "test-key");
            assert!(headers["x-goog-api-key"].is_sensitive());
            assert!(request.url().query().is_none());
        }
        let name = self.file.borrow().clone();
        let uri = format!("{API}/v1beta/{name}");
        Ok(match route.as_str() {
            "POST /upload/v1beta/files" => {
                let file: Value = serde_json::from_slice(&data).unwrap();
                let id = file["file"]["name"].as_str().unwrap();
                assert!(id.starts_with("files/cue-") && id.len() <= 46);
                self.file.replace(id.to_owned());
                assert_eq!(headers["x-goog-upload-command"], "start");
                assert_eq!(headers["x-goog-upload-protocol"], "resumable");
                assert_eq!(
                    headers["x-goog-upload-header-content-length"],
                    self.audio.len().to_string()
                );
                assert_eq!(headers["x-goog-upload-header-content-type"], "audio/wav");
                let origin = if self.scenario == Scenario::BadUploadUrl {
                    "https://example.org"
                } else {
                    API
                };
                ::http::Response::builder()
                    .header(
                        "x-goog-upload-url",
                        format!("{origin}/upload/bytes?token=private"),
                    )
                    .body(Vec::new())
                    .unwrap()
                    .into()
            }
            "POST /upload/bytes" => {
                assert_eq!(headers["x-goog-upload-command"], "upload, finalize");
                assert_eq!(headers["x-goog-upload-offset"], "0");
                assert_eq!(headers["content-length"], self.audio.len().to_string());
                assert_eq!(data.as_ref(), self.audio);
                reply(
                    200,
                    json!({"file":{"name":name,"uri":uri,"state":"PROCESSING"}}),
                )
            }
            _ if route == format!("GET /v1beta/{name}") => {
                reply(200, json!({"name":name,"uri":uri,"state":"ACTIVE"}))
            }
            "POST /v1beta/interactions" => {
                let body: Value = serde_json::from_slice(&data).unwrap();
                assert_eq!(body["model"], "gemini-transcribe-1");
                assert_eq!(
                    body["input"],
                    json!([{"type":"audio","mime_type":"audio/wav","uri":uri}])
                );
                assert_eq!(body["background"], true);
                assert_eq!(
                    body["generation_config"]["transcription_config"],
                    json!({
                        "language_codes":["zh-TW"],
                        "mode":{"type":"verbatim","timestamp_granularities":["word"]}
                    })
                );
                match self.scenario {
                    Scenario::Rejected => {
                        reply(403, json!({"error":{"message":"test-key private"}}))
                    }
                    Scenario::PartialOutput => {
                        reply(200, json!({"id":"abc","status":"incomplete","steps":[]}))
                    }
                    _ => reply(200, json!({"id":"interactions/abc","status":"in_progress"})),
                }
            }
            "GET /v1beta/interactions/abc" => {
                if let Some(cancel) = self.cancel.take() {
                    cancel.send(()).unwrap();
                    return std::future::pending().await;
                }
                if self.calls.borrow().iter().filter(|r| **r == route).count() == 1 {
                    reply(503, json!({}))
                } else {
                    reply(
                        200,
                        response(
                            "「今天，明天。」",
                            json!([
                                {"type":"word_info","start_offset":"1s","end_offset":"2.2s","text":"今天"},
                                {"type":"word_info","start_offset":"6s","end_offset":"6.5s","text":"明天"}
                            ]),
                        ),
                    )
                }
            }
            "POST /v1beta/interactions/abc/cancel" | "DELETE /v1beta/interactions/abc" => {
                reply(200, json!({}))
            }
            _ if route == format!("DELETE /v1beta/{name}") => reply(
                if self.scenario == Scenario::CleanupFailed {
                    500
                } else {
                    200
                },
                json!({}),
            ),
            _ => panic!("unexpected {route}"),
        })
    }
}

async fn simulate(scenario: Scenario) -> (Result<Event>, Vec<Event>, Vec<String>) {
    let (out, rx) = mpsc::channel();
    let (cancel, stop) = oneshot::channel();
    let mut cancel = Some(cancel);
    let mock = Fake {
        scenario,
        audio: vec![71; 600_000],
        file: RefCell::default(),
        calls: RefCell::default(),
        cancel: Cell::new(if scenario == Scenario::Cancel {
            cancel.take()
        } else {
            None
        }),
    };
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), &mock.audio).unwrap();
    // The in-memory transport should never query the host's proxy configuration.
    let mut job = Job::new("test-key", &out, mock, Client::builder().no_proxy()).unwrap();
    let event = job
        .execute(file.path(), "audio/wav", &["zh-TW".into()], &mut { stop })
        .await;
    let calls = job.transport.calls.into_inner();
    (event, rx.try_iter().collect(), calls)
}

#[tokio::test(start_paused = true)]
async fn streaming_upload_poll_retry_and_cleanup() {
    let (result, events, calls) = simulate(Scenario::Success).await;
    let Event::Done { segments, elapsed } = result.unwrap() else {
        panic!()
    };
    assert_eq!(elapsed, 7);
    assert_eq!(segments[0].text, "「今天，");
    assert_eq!(segments[1].at, Some(6));
    assert!(
        events
            .iter()
            .any(|e| matches!(e,Event::Progress(p) if p.ends_with("100%")))
    );
    assert!(!events.iter().any(|e| matches!(e, Event::Warning(_))));
    assert_eq!(calls.len(), 8);
    assert_eq!(calls[6], "DELETE /v1beta/interactions/abc");
    assert!(calls[7].starts_with("DELETE /v1beta/files/cue-"));
}

#[tokio::test(start_paused = true)]
async fn cancelling_pending_job_requests_remote_cancel_then_deletes_both_resources() {
    let (result, _, calls) = simulate(Scenario::Cancel).await;
    assert!(matches!(result.unwrap(), Event::Cancelled));
    assert_eq!(calls[5], "POST /v1beta/interactions/abc/cancel");
    assert_eq!(calls[6], "DELETE /v1beta/interactions/abc");
    assert!(calls[7].starts_with("DELETE /v1beta/files/cue-"));
}

#[tokio::test(start_paused = true)]
async fn rejects_unsafe_upload_urls_provider_errors_and_truncated_output() {
    let (result, _, calls) = simulate(Scenario::BadUploadUrl).await;
    assert!(result.is_err());
    assert_eq!(calls.len(), 1);
    let (result, _, calls) = simulate(Scenario::Rejected).await;
    let reason = result.unwrap_err().to_string();
    assert!(reason.contains("授權") && !reason.contains("private") && !reason.contains("test-key"));
    assert_eq!(calls.len(), 5);
    assert!(calls[4].starts_with("DELETE /v1beta/files/cue-"));
    let (result, _, calls) = simulate(Scenario::PartialOutput).await;
    assert!(result.unwrap_err().to_string().contains("不完整"));
    assert_eq!(calls[4], "DELETE /v1beta/interactions/abc");
    assert!(calls[5].starts_with("DELETE /v1beta/files/cue-"));
}

#[tokio::test(start_paused = true)]
async fn cleanup_failure_warns_without_losing_the_completed_transcript() {
    let (result, events, _) = simulate(Scenario::CleanupFailed).await;
    assert!(matches!(result.unwrap(), Event::Done { .. }));
    assert!(matches!(events.last(), Some(Event::Warning(_))));
}
