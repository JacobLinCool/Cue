// The Developer API has no per-audio-packet acknowledgement. A local turn is
// therefore the unit of replay. Only one can be in flight. A new socket always
// starts empty, so an interrupted turn can be replayed from its first sample.
//
// Gemini returns no final at all for audio without clear speech, such as room
// noise or an isolated fragment of a word, and sometimes for a few seconds of
// real speech that starts mid-sentence. It still reports the end of the
// activity (`voiceActivity` ACTIVITY_END). That report tells "no final is
// coming" apart from a lost reply, so only a lost reply is replayed, and the
// last preview, if any, stands in for the final.
//
// Gemini also closes a connection that has received no audio for 60 s, with
// close code 1008 and "The operation was aborted.". Cue releases an idle
// connection before that, and treats a 1008 close after setup as a dropped
// connection rather than a rejected request.
use super::{Engine, Event, Frame, backup::Lines};
use anyhow::anyhow;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use futures_util::{Sink, SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{collections::VecDeque, future::pending, pin::pin, sync::mpsc::Sender, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    sync::mpsc::Receiver,
    time::{Instant, sleep, sleep_until, timeout, timeout_at},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{self, Message, protocol::frame::coding::CloseCode},
};

const RENEW_AFTER: Duration = Duration::from_secs(9 * 60);
/// Well under the 60 s after which Gemini closes a connection without audio.
const IDLE_LIMIT: Duration = Duration::from_secs(45);
/// How long to wait for any reply after activityEnd, plus half of the audio
/// that was sent faster than real time. Gemini finished a 15 s burst, as sent
/// after a reconnect, about 4 s after activityEnd.
const FINAL_WAIT: Duration = Duration::from_secs(5);
/// After Gemini reports the end of the activity, a final that has not arrived
/// within this time (plus the same burst allowance) is not coming.
const FINISHED_GRACE: Duration = Duration::from_secs(2);
const MAX_TURN_FRAMES: usize = 150;
/// A pause ends a turn only once it holds this much audio, so a word between
/// two short pauses rides along with the speech after it. Digital silence,
/// which means the source stopped, ends a turn of any length.
const MIN_TURN_FRAMES: usize = 30;
/// Quiet frames kept before the first loud frame, so a soft onset is not cut.
const LEAD_FRAMES: usize = 3;
/// A frame is quiet when every sample stays below this level.
const QUIET_LEVEL: u16 = 500;
/// A turn is sent this many times at most when no reply comes back, so one
/// turn cannot hold back all later audio until the queue overflows.
pub(super) const MAX_ATTEMPTS: u32 = 4;
/// With a backup at hand, a turn does not wait for more than this many sends.
const ATTEMPTS_BEFORE_BACKUP: u32 = 2;
/// How long speech waits for Gemini to come back before a backup takes over.
pub(super) const SWITCH_AFTER: Duration = Duration::from_secs(4);
/// How often Gemini is tried again while a backup is in use.
const PROBE_FIRST: Duration = Duration::from_secs(15);
const PROBE_LIMIT: Duration = Duration::from_secs(60);
/// A refused key or an empty quota rarely changes within minutes.
const PROBE_REFUSED: Duration = Duration::from_secs(300);
const ACTIVITY_START: &str = r#"{"realtimeInput":{"activityStart":{}}}"#;
const ACTIVITY_END: &str = r#"{"realtimeInput":{"activityEnd":{}}}"#;

#[derive(Debug, PartialEq)]
pub(super) enum Failure {
    Interrupted,
    Rotate,
    Rejected,
    InvalidResponse,
    /// No reply at all after activityEnd. The turn is replayed on a new socket.
    NoFinal,
    /// Gemini finished the turn without a final. The turn is not replayed, and a
    /// new socket keeps a late reply from being taken for the next turn.
    Unrecognized,
    /// Someone the user prefers over Gemini can take the turn.
    Preferred,
    /// The server closed an established session with a policy code, as it does
    /// after 60 s without audio. Setup turns this into `Rejected`.
    Closed,
}

pub(super) type Result<T> = std::result::Result<T, Failure>;

impl Failure {
    pub(super) fn report(self) -> anyhow::Error {
        match self {
            Self::Rejected => anyhow!(t!(
                "Gemini 拒絕請求，請檢查金鑰、語言和配額",
                "Gemini refused the request. Check the API key, the language and the quota"
            )),
            Self::InvalidResponse => anyhow!(t!(
                "Gemini 回應格式有誤",
                "Gemini sent an answer that Cue cannot read"
            )),
            Self::NoFinal => anyhow!(t!("Gemini 未回傳定稿", "Gemini returned no final text")),
            Self::Interrupted
            | Self::Rotate
            | Self::Unrecognized
            | Self::Preferred
            | Self::Closed => {
                anyhow!(t!("無法連線至 Gemini", "Cannot reach Gemini"))
            }
        }
    }

    fn fatal(&self) -> bool {
        matches!(self, Self::Rejected | Self::InvalidResponse)
    }
}

pub(super) async fn connect(key: &str) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>> {
    let url = format!(
        "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent?key={key}"
    );
    // Never propagate a request URL or a server-supplied diagnostic to the UI.
    match connect_async(url).await {
        Ok((ws, _)) => Ok(ws),
        Err(tungstenite::Error::Http(r)) if r.status().is_client_error() => Err(Failure::Rejected),
        Err(_) => Err(Failure::Interrupted),
    }
}

fn decode(message: Option<tungstenite::Result<Message>>) -> Result<Option<Value>> {
    let message = match message {
        Some(Ok(msg @ (Message::Text(_) | Message::Binary(_)))) => msg,
        Some(Ok(Message::Close(Some(frame)))) if frame.code == CloseCode::Policy => {
            return Err(Failure::Closed);
        }
        Some(Ok(Message::Close(Some(frame))))
            if matches!(
                frame.code,
                CloseCode::Protocol | CloseCode::Unsupported | CloseCode::Invalid | CloseCode::Size
            ) =>
        {
            return Err(Failure::Rejected);
        }
        Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(Failure::Interrupted),
        _ => return Ok(None),
    };
    let v: Value =
        serde_json::from_slice(&message.into_data()).map_err(|_| Failure::InvalidResponse)?;
    if let Some(error) = v.get("error") {
        return Err(match error["code"].as_u64() {
            Some(500..=599) => Failure::Interrupted,
            _ => Failure::Rejected,
        });
    }
    if v.get("goAway").is_some() {
        return Err(Failure::Rotate);
    }
    Ok(Some(v))
}

pub(super) async fn open<S: AsyncRead + AsyncWrite + Unpin>(
    connection: impl Future<Output = Result<WebSocketStream<S>>>,
    langs: &[String],
) -> Result<WebSocketStream<S>> {
    timeout(Duration::from_secs(12), async {
        let mut ws = connection.await?;
        let request = json!({"setup": {
            "model": format!("models/{}", super::MODEL),
            "generationConfig": {"responseModalities": ["TEXT"]},
            "realtimeInputConfig": {"automaticActivityDetection": {"disabled": true}},
            "inputAudioTranscription": {"languageCodes": langs, "mode": "VERBATIM"}
        }});
        ws.send(Message::text(request.to_string()))
            .await
            .map_err(|_| Failure::Interrupted)?;
        loop {
            // During setup, a policy close is a refusal of the key, model or settings.
            let reply = decode(ws.next().await).map_err(|e| match e {
                Failure::Closed => Failure::Rejected,
                e => e,
            })?;
            if let Some(v) = reply {
                return if v["setupComplete"].is_object() {
                    Ok(ws)
                } else {
                    Err(Failure::InvalidResponse)
                };
            }
        }
    })
    .await
    .map_err(|_| Failure::Interrupted)?
}

fn packet(buf: &[u8]) -> Message {
    Message::text(
        json!({"realtimeInput": {"audio": {
            "mimeType": "audio/pcm;rate=16000",
            "data": STANDARD.encode(buf)
        }}})
        .to_string(),
    )
}

#[derive(Default)]
pub(crate) struct Turn {
    pub(crate) frames: Vec<Vec<u8>>,
    quiet: usize,
    /// Consecutive frames of digital silence.
    silent: usize,
    pub(crate) sealed: bool,
    /// Seconds from the session start to the first frame.
    pub(crate) at: u64,
    /// Sends that ended without any reply.
    attempts: u32,
    /// Quiet but not silent frames seen before the turn starts.
    lead: VecDeque<Frame>,
}

fn quiet(pcm: &[u8]) -> bool {
    pcm.as_chunks::<2>()
        .0
        .iter()
        .all(|s| i16::from_le_bytes(*s).unsigned_abs() < QUIET_LEVEL)
}

fn activity_end(v: &Value) -> bool {
    v["voiceActivity"]["type"] == "ACTIVITY_END"
}

async fn send(
    writer: &mut (impl Sink<Message, Error = tungstenite::Error> + Unpin),
    message: Message,
) -> Result<()> {
    timeout(Duration::from_secs(3), writer.send(message))
        .await
        .map_err(|_| Failure::Interrupted)?
        .map_err(|_| Failure::Interrupted)
}

impl Turn {
    // Silence and room noise alone have no transcript: Gemini answers them with
    // no final or an invented phrase. A turn starts at the first loud frame,
    // with a few quiet frames before it, and keeps every sample after that.
    async fn begin(&mut self, rx: &mut Receiver<Frame>, out: &Sender<Event>) -> bool {
        while self.frames.is_empty() {
            let Some(frame) = rx.recv().await else {
                return false;
            };
            if self.feed(frame) {
                let _ = out.send(Event::TurnStarted(self.at));
            }
        }
        true
    }

    /// Take a frame before the turn has started. Returns whether it starts now.
    pub(crate) fn feed(&mut self, frame: Frame) -> bool {
        if !quiet(&frame.pcm) {
            self.at = self.lead.front().map_or(frame.at, |f| f.at);
            for lead in std::mem::take(&mut self.lead) {
                self.push(lead.pcm);
            }
            self.push(frame.pcm);
            return true;
        }
        if frame.pcm.iter().any(|&b| b != 0) {
            if self.lead.len() == LEAD_FRAMES {
                self.lead.pop_front();
            }
            self.lead.push_back(frame);
        } else {
            self.lead.clear();
        }
        false
    }

    pub(crate) fn push(&mut self, pcm: Vec<u8>) {
        // The level only influences where a turn ends. Never trim quiet frames.
        self.quiet = if quiet(&pcm) { self.quiet + 1 } else { 0 };
        self.silent = if pcm.iter().all(|&b| b == 0) {
            self.silent + 1
        } else {
            0
        };
        self.frames.push(pcm);
        let pause = self.quiet >= 4 && self.quiet < self.frames.len();
        self.sealed = (pause && (self.frames.len() >= MIN_TURN_FRAMES || self.silent >= 4))
            || self.frames.len() == MAX_TURN_FRAMES;
    }

    async fn upload(
        &mut self,
        writer: &mut (impl Sink<Message, Error = tungstenite::Error> + Unpin),
        rx: &mut Receiver<Frame>,
    ) -> Result<usize> {
        send(writer, Message::text(ACTIVITY_START)).await?;
        let mut sent = 0;
        loop {
            if sent == self.frames.len() {
                if self.sealed {
                    break;
                }
                let Some(frame) = rx.recv().await else {
                    self.sealed = true;
                    break;
                };
                self.push(frame.pcm);
            }
            // The frame is owned by the turn before the first cancellable write.
            send(writer, packet(&self.frames[sent])).await?;
            sent += 1;
        }
        send(writer, Message::text(ACTIVITY_END)).await?;
        Ok(sent)
    }
}

// Receive previews and GoAway even while a socket write is backpressured.
// A completed upload still belongs to the client until its transcription arrives.
async fn connected<S: AsyncRead + AsyncWrite + Unpin>(
    ws: WebSocketStream<S>,
    turn: &mut Turn,
    rx: &mut Receiver<Frame>,
    lines: &Lines<'_>,
    failures: &mut u32,
) -> Result<()> {
    let out = lines.out;
    let renew = Instant::now() + RENEW_AFTER;
    let hard_limit = renew + Duration::from_secs(30);
    let (mut writer, mut reader) = ws.split();
    // Gemini reports the end of every activity, usually right after its final.
    // A report still owed for an earlier turn must not end the next one.
    let mut owed_ends = 0u32;
    loop {
        // Drain stale responses before admitting another activity. The API
        // supplies neither a turn ID nor packet acknowledgements.
        let idle = (Instant::now() + IDLE_LIMIT).min(renew);
        loop {
            tokio::select! {
                biased;
                _ = sleep_until(idle) => return Err(Failure::Rotate),
                incoming = reader.next() => {
                    if let Some(v) = decode(incoming)? && activity_end(&v) {
                        owed_ends = owed_ends.saturating_sub(1);
                    }
                }
                more = turn.begin(rx, out) => {
                    if !more { return Ok(()); }
                    break;
                }
            }
        }
        if lines.preferred() {
            return Err(Failure::Preferred);
        }
        let mut preview = String::new();
        let result = async {
            let upload = turn.upload(&mut writer, rx);
            tokio::pin!(upload);
            let started = Instant::now();
            let mut uploaded = false;
            let mut finished = false;
            let mut unplayed = Duration::ZERO;
            let mut deadline = hard_limit;
            loop {
                tokio::select! {
                    biased;
                    _ = sleep_until(deadline) => {
                        return if deadline == hard_limit {
                            Err(Failure::Rotate)
                        } else if finished {
                            Err(Failure::Unrecognized)
                        } else {
                            Err(Failure::NoFinal)
                        };
                    }
                    result = &mut upload, if !uploaded => {
                        let frames = u32::try_from(result?).unwrap_or(u32::MAX);
                        uploaded = true;
                        unplayed = (super::FRAME_TIME * frames).saturating_sub(started.elapsed());
                        deadline = hard_limit.min(Instant::now() + FINAL_WAIT + unplayed / 2);
                    }
                    incoming = reader.next() => {
                        let Some(v) = decode(incoming)? else { continue };
                        if activity_end(&v) {
                            if owed_ends > 0 {
                                owed_ends -= 1;
                            } else if uploaded && !finished {
                                finished = true;
                                deadline = deadline.min(Instant::now() + FINISHED_GRACE + unplayed / 2);
                            }
                        }
                        let c = &v["serverContent"];
                        if let Some(finalized) = c.get("inputTranscription") {
                            if !uploaded {
                                // A final cannot acknowledge a turn we haven't ended.
                                continue;
                            }
                            let text = match finalized.get("text") {
                                Some(Value::String(s)) => s.as_str(),
                                None if finalized.is_object() => "",
                                _ => return Err(Failure::InvalidResponse),
                            };
                            // Sending the same audio again gets the same answer, so an
                            // empty final is not replayed. The last preview stands in.
                            if text.trim().is_empty() {
                                if !preview.trim().is_empty() {
                                    let _ = out.send(Event::Final(preview.trim().to_owned()));
                                }
                            } else {
                                let _ = out.send(Event::Final(text.to_owned()));
                            }
                            if !finished {
                                owed_ends += 1;
                            }
                            return Ok(());
                        }
                        if let Some(text) = c["interimInputTranscription"]["text"].as_str() {
                            text.clone_into(&mut preview);
                            let _ = out.send(Event::Preview(text.to_owned()));
                        }
                    }
                }
            }
        }.await;
        if let Err(failure) = result {
            if failure == Failure::Unrecognized {
                // Keep what Gemini previewed rather than lose speech it heard.
                let _ = out.send(if preview.trim().is_empty() {
                    Event::Preview(String::new())
                } else {
                    Event::Final(preview.trim().to_owned())
                });
                *turn = Turn::default();
                *failures = 0;
            } else if matches!(
                failure,
                Failure::NoFinal | Failure::Interrupted | Failure::Closed
            ) {
                turn.attempts += 1;
                if turn.attempts == MAX_ATTEMPTS && lines.order.is_empty() {
                    // Give up on this turn only. The caller still opens a fresh
                    // socket, so a late final cannot be taken for the next turn.
                    let _ = out.send(Event::Preview(String::new()));
                    let _ = out.send(Event::Gap(tf!(
                        "{} 起的一段音訊送了 {MAX_ATTEMPTS} 次都沒有收到回應，已略過，之後的轉錄照常進行。", "The sound from {} was sent {MAX_ATTEMPTS} times without an answer, so it was skipped. Transcription goes on.",
                        crate::stamp(turn.at)
                    )));
                    *turn = Turn::default();
                }
            }
            return Err(failure);
        }
        *turn = Turn::default();
        *failures = 0;
    }
}

/// Why Gemini is not in use, which decides when it is tried again.
#[derive(Clone, Copy)]
enum Away {
    /// One turn needs a backup. Gemini itself may be fine.
    OneTurn,
    Unreachable,
    Refused,
}

/// Keep Gemini connected and hand every turn to it, unless someone before it in
/// the order takes the turn. When it cannot be used, the backups take the turns until it is back. This returns an error only
/// when nothing is left that is worth keeping the session open for.
pub(super) async fn transcribe<S, F, Fut>(
    connect: Option<F>,
    lines: &Lines<'_>,
    mut rx: Receiver<Frame>,
) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<WebSocketStream<S>>>,
{
    let out = lines.out;
    let mut turn = Turn::default();
    let Some(mut connect) = connect else {
        relay(None::<&mut F>, Away::Refused, &mut turn, &mut rx, lines).await;
        return Ok(());
    };
    let mut failures = 0;
    let mut away = None;
    // The first connection is as immediate as a planned renewal.
    let mut reason = Failure::Rotate;
    let mut first = true;
    let mut announced = false;
    loop {
        while lines.preferred() {
            if !turn.begin(&mut rx, out).await {
                return Ok(());
            }
            if lines.first(&mut turn, &mut rx).await {
                turn = Turn::default();
            }
        }
        if !std::mem::replace(&mut announced, true) {
            let _ = out.send(Event::Connecting);
        }
        let ws = match away.take() {
            None => {
                let opened = {
                    let mut opening =
                        pin!(open_soon(&mut connect, lines, &mut failures, &mut reason));
                    loop {
                        tokio::select! {
                            biased;
                            opened = &mut opening => break opened,
                            // Stop needs no connection when nobody has spoken yet.
                            more = turn.begin(&mut rx, out), if turn.frames.is_empty() => {
                                if !more { return Ok(()); }
                            }
                        }
                    }
                };
                match opened {
                    Ok(ws) => {
                        if std::mem::take(&mut first) {
                            // Opening the session is not a failure to back off from.
                            failures = 0;
                        } else {
                            let _ = out.send(Event::Reconnected);
                        }
                        Some(ws)
                    }
                    Err(e) => {
                        away = Some(lines.leave(e)?);
                        None
                    }
                }
            }
            Some(why) => match relay(Some(&mut connect), why, &mut turn, &mut rx, lines).await {
                Some(ws) => {
                    first = false;
                    failures = 0;
                    let _ = out.send(Event::Reconnected);
                    Some(ws)
                }
                None => return Ok(()),
            },
        };
        let Some(ws) = ws else { continue };
        lines.using(Engine::Gemini);
        reason = match connected(ws, &mut turn, &mut rx, lines, &mut failures).await {
            Ok(()) => return Ok(()),
            Err(Failure::Preferred) => {
                reason = Failure::Rotate;
                continue;
            }
            Err(e) if e.fatal() => {
                away = Some(lines.leave(e)?);
                continue;
            }
            Err(e) => e,
        };
        if !lines.order.is_empty() && turn.attempts >= ATTEMPTS_BEFORE_BACKUP {
            away = Some(Away::OneTurn);
            continue;
        }
        // Do not reconnect an idle microphone. The next non-silent frame is
        // retained before attempting setup, or Stop closes the queue immediately.
        if !turn.begin(&mut rx, out).await {
            return Ok(());
        }
        if lines.preferred() {
            continue;
        }
        let _ = out.send(Event::Reconnecting);
    }
}

/// Connect, retrying with growing pauses. Without a backup this only gives up
/// on a refusal, as the queued speech has nowhere else to go.
async fn open_soon<S, F, Fut>(
    connect: &mut F,
    lines: &Lines<'_>,
    failures: &mut u32,
    reason: &mut Failure,
) -> Result<WebSocketStream<S>>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<WebSocketStream<S>>>,
{
    let patience = (!lines.order.is_empty()).then(|| Instant::now() + SWITCH_AFTER);
    loop {
        // A planned renewal or a dropped turn reconnects at once.
        if !matches!(reason, Failure::Rotate | Failure::Unrecognized) || *failures > 0 {
            sleep(Duration::from_millis(250 << (*failures).min(3))).await;
        }
        *failures += 1;
        let attempt = open(connect(), lines.langs);
        let result = match patience {
            Some(end) => timeout_at(end, attempt)
                .await
                .unwrap_or(Err(Failure::Interrupted)),
            None => attempt.await,
        };
        match result {
            Ok(ws) => return Ok(ws),
            Err(e) if e.fatal() || patience.is_some_and(|end| Instant::now() >= end) => {
                return Err(e);
            }
            Err(e) => *reason = e,
        }
    }
}

impl Lines<'_> {
    /// Give up on Gemini for now, or on the session when nothing else runs.
    fn leave(&self, failure: Failure) -> anyhow::Result<Away> {
        if !failure.fatal() {
            return Ok(Away::Unreachable);
        }
        let error = failure.report();
        if self.order.is_empty() && !self.recording {
            return Err(error);
        }
        let _ = self.out.send(Event::Refused(format!("{error}")));
        Ok(Away::Refused)
    }
}

/// Transcribe turns with the backups until Gemini accepts a new connection.
/// Returns that connection, or None once the audio has ended.
async fn relay<S, F, Fut>(
    connect: Option<&mut F>,
    away: Away,
    turn: &mut Turn,
    rx: &mut Receiver<Frame>,
    lines: &Lines<'_>,
) -> Option<WebSocketStream<S>>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<WebSocketStream<S>>>,
{
    let mut probe = pin!(async {
        let Some(connect) = connect else {
            return pending().await;
        };
        let mut wait = match away {
            Away::OneTurn => Duration::ZERO,
            Away::Unreachable => PROBE_FIRST,
            Away::Refused => PROBE_REFUSED,
        };
        loop {
            sleep(wait).await;
            wait = match open(connect(), lines.langs).await {
                Ok(ws) => return ws,
                Err(e) if e.fatal() => PROBE_REFUSED,
                Err(_) => (wait * 2).clamp(PROBE_FIRST, PROBE_LIMIT),
            };
        }
    });
    let mut recovered = None;
    loop {
        if turn.frames.is_empty() {
            if recovered.is_some() {
                return recovered;
            }
            tokio::select! {
                biased;
                ws = &mut probe => return Some(ws),
                more = turn.begin(rx, lines.out) => if !more { return None },
            }
        }
        {
            let mut work = pin!(lines.finish(turn, rx));
            loop {
                tokio::select! {
                    biased;
                    () = &mut work => break,
                    ws = &mut probe, if recovered.is_none() => recovered = Some(ws),
                }
            }
        }
        *turn = Turn::default();
    }
}
