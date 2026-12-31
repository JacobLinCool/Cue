use super::Event;
use crate::Segment;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct Interaction {
    pub id: String,
    pub status: String,
    #[serde(default)]
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Step {
    ModelOutput {
        content: Vec<Content>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Content {
    Text {
        text: String,
        #[serde(default)]
        annotations: Vec<Annotation>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Annotation {
    WordInfo {
        text: Option<String>,
        start_index: Option<usize>,
        end_index: Option<usize>,
        start_offset: String,
        end_offset: String,
    },
    #[serde(other)]
    Other,
}

fn seconds(duration: &str) -> Result<f64> {
    duration
        .strip_suffix('s')
        .and_then(|s| s.parse().ok())
        .filter(|v: &f64| v.is_finite() && (0.0..=28800.0).contains(v))
        .context(t!(
            "Gemini 回傳無效的時間標記",
            "Gemini returned an invalid timestamp"
        ))
}

fn push(segments: &mut Vec<Segment>, text: &str, at: Option<f64>) {
    let text = text.trim();
    if !text.is_empty() {
        segments.push(Segment {
            text: text.to_owned(),
            at: at.map(|t| t.floor() as u64),
            marks: Vec::new(),
        });
    }
}

impl Interaction {
    pub fn transcript(self) -> Result<Event> {
        let mut segments = Vec::new();
        let mut elapsed = 0;
        for step in self.steps {
            let Step::ModelOutput { content } = step else {
                continue;
            };
            for part in content {
                let Content::Text { text, annotations } = part else {
                    continue;
                };
                let mut row = 0;
                let mut row_start = None;
                let mut cursor = 0;
                let mut previous = 0.;
                for annotation in annotations {
                    let Annotation::WordInfo {
                        text: word,
                        start_index,
                        end_index,
                        start_offset,
                        end_offset,
                    } = annotation
                    else {
                        continue;
                    };
                    let start = seconds(&start_offset)?;
                    let end = seconds(&end_offset)?;
                    ensure!(
                        start <= end,
                        t!(
                            "Gemini 回傳的時間標記順序有誤",
                            "Gemini returned timestamps in the wrong order"
                        )
                    );
                    elapsed = elapsed.max(end.ceil() as u64);

                    // Segment the original text, never concatenate the annotated
                    // words. That would drop punctuation or add spaces in CJK.
                    // The API specifies UTF-8 byte offsets. The REST example also
                    // documents annotations with exact words but no byte indices.
                    let word = word.as_deref().filter(|s| !s.is_empty());
                    let a = start_index
                        .or_else(|| text[cursor..].find(word?).map(|i| cursor + i))
                        .context(t!(
                            "無法定位 Gemini 回傳的轉錄文字",
                            "Could not locate the text that Gemini returned"
                        ))?;
                    let b = end_index
                        .or_else(|| a.checked_add(word?.len()))
                        .context(t!("Gemini 未提供轉錄文字範圍", "Gemini gave no text range"))?;
                    ensure!(
                        cursor <= a && a <= b && text.get(a..b).is_some(),
                        t!(
                            "Gemini 回傳無效的轉錄文字範圍",
                            "Gemini returned an invalid text range"
                        )
                    );
                    if let Some(first) = row_start {
                        let since = start - first;
                        let line = &text[row..a];
                        if start - previous >= 1.0
                            || since >= 12.0
                            || line.contains('\n')
                            || (since >= 4.0
                                && line.trim_end().ends_with(['.', '?', '!', '。', '？', '！']))
                        {
                            push(&mut segments, line, row_start);
                            row = a;
                            row_start = Some(start);
                        }
                    } else {
                        row_start = Some(start);
                    }
                    cursor = b;
                    previous = end;
                }
                push(&mut segments, &text[row..], row_start);
            }
        }
        ensure!(
            !segments.is_empty(),
            t!(
                "音檔中沒有可辨識的語音",
                "No speech was recognized in the file"
            )
        );
        Ok(Event::Done { segments, elapsed })
    }
}
