//! Which models do the work, in which order, and the ones to download. People
//! may put a model on this computer first or keep it for when the network fails.
use super::{Desk, button, credentials, manager, manager::muted, settings, ui};
use cue_notes::{
    apple,
    assist::{self, Tool},
    import,
    live::{self, Transcriber},
    local::{CHOOSER, PACKAGES, Package, SMALL_WRITER, SPEECH, WRITER},
};
use gpui::{prelude::*, *};
use gpui_component::switch::Switch;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
};

const DANGER: u32 = 0xa43b28;
const GEMINI: &str = "gemini";
const APPLE: &str = "apple";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Work {
    Transcribe,
    Write,
    Place,
}

/// A model in the order of one kind of work.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Choice {
    pub id: String,
    pub on: bool,
}

/// The stored order without what no longer exists. What it does not mention yet
/// goes after the entry it follows by default.
fn arranged(stored: &[Choice], defaults: Vec<Choice>) -> Vec<Choice> {
    let known = |c: &&Choice| defaults.iter().any(|d| d.id == c.id);
    let mut all: Vec<_> = stored.iter().filter(known).cloned().collect();
    let mut previous: Option<String> = None;
    for choice in defaults {
        let id = choice.id.clone();
        if !all.iter().any(|c| c.id == id) {
            let after = previous.and_then(|p| all.iter().position(|c| c.id == p));
            all.insert(after.map_or(0, |i| i + 1), choice);
        }
        previous = Some(id);
    }
    all
}

/// A model on this computer. A download goes on while the settings are closed.
#[derive(Default)]
struct Model {
    download: Option<Download>,
    confirm: bool,
    error: Option<String>,
}

#[derive(Default)]
pub(super) struct Models {
    states: HashMap<&'static str, Model>,
    /// The one that comes with macOS can be used.
    pub apple: bool,
    error: Option<String>,
}

struct Download {
    done: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    result: mpsc::Receiver<anyhow::Result<()>>,
    shown: u64,
}

impl Drop for Download {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn package(id: &str) -> Option<&'static Package> {
    PACKAGES.into_iter().find(|p| p.id == id)
}

fn size(bytes: u64) -> String {
    match bytes / 1_000_000 {
        mb @ ..1000 => format!("{mb} MB"),
        mb => format!("{:.1} GB", mb as f64 / 1000.),
    }
}

fn about(package: &Package) -> &'static str {
    match package.id {
        id if id == SPEECH.id => t!("中文與英文", "Chinese and English"),
        id if id == WRITER.id => t!(
            "較切題，執行時約用 3.3 GB 記憶體",
            "stays on topic, 3.3 GB of memory"
        ),
        id if id == SMALL_WRITER.id => t!(
            "較快，偶爾離題，執行時約用 2 GB 記憶體",
            "faster, may stray, 2 GB of memory"
        ),
        _ => t!("執行時約用 1.3 GB 記憶體", "1.3 GB of memory"),
    }
}

impl Desk {
    /// Look for the model of macOS, which can be turned on at any time.
    pub(super) fn look_for_apple(&self, cx: &mut Context<Self>) {
        if cfg!(test) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async { apple::available() }).await;
            let _ = this.update(cx, |s, cx| {
                s.models.apple = found;
                cx.notify();
            });
        })
        .detach();
    }

    fn installed(&self, package: &Package) -> bool {
        package.installed(self.library.root())
    }

    /// Every model for this work, in order, whether or not it can be used now.
    pub(super) fn choices(&self, work: Work) -> Vec<Choice> {
        let choice = |id: &str, on| Choice { id: id.into(), on };
        let defaults = match work {
            Work::Transcribe => {
                let services = self.library.services().iter();
                [choice(GEMINI, true)]
                    .into_iter()
                    .chain(services.map(|s| choice(&s.id.to_string(), true)))
                    .chain([choice(SPEECH.id, true)])
                    .collect()
            }
            Work::Write => vec![
                choice(GEMINI, true),
                choice(WRITER.id, true),
                choice(SMALL_WRITER.id, true),
                // Often misses the point, so people have to ask for it.
                choice(APPLE, false),
            ],
            Work::Place => vec![
                choice(GEMINI, true),
                choice(CHOOSER.id, true),
                choice(APPLE, true),
            ],
        };
        arranged(self.library.order(work), defaults)
    }

    fn usable(&self, id: &str) -> bool {
        match (id, package(id)) {
            (GEMINI, _) => self.key_available(),
            (APPLE, _) => self.models.apple,
            (_, Some(package)) => self.installed(package),
            _ => true,
        }
    }

    /// The models that will be tried, in order.
    fn active(&self, work: Work) -> impl Iterator<Item = String> {
        self.choices(work)
            .into_iter()
            .filter(|c| c.on && self.usable(&c.id))
            .map(|c| c.id)
    }

    /// Whether anything can write a transcript.
    pub(super) fn can_transcribe(&self) -> bool {
        self.active(Work::Transcribe).next().is_some()
    }

    /// `gemini` is its key, or None if that could not be read.
    pub(super) fn transcribers(&self, gemini: Option<String>) -> Vec<Transcriber> {
        let root = self.library.root();
        self.active(Work::Transcribe)
            .filter_map(|id| match id.as_str() {
                GEMINI => gemini.clone().map(Transcriber::Gemini),
                id if id == SPEECH.id => Some(Transcriber::Local(root.into())),
                id => {
                    let mut services = self.library.services().iter();
                    let service = services.find(|s| s.id.to_string() == id)?;
                    let key = credentials::load(&self.service_key(service.id));
                    let key = key.ok().flatten().unwrap_or_default();
                    Some(Transcriber::Service(service.clone(), key))
                }
            })
            .collect()
    }

    /// A file goes to the first of these two. One that is meant for this computer
    /// is not sent to Gemini later on.
    pub(super) fn import_engines(&self, key: Option<String>) -> Vec<import::Engine> {
        let mut engines = Vec::new();
        for id in self.active(Work::Transcribe) {
            if id == SPEECH.id {
                engines.push(import::Engine::Local(self.library.root().into()));
                break;
            } else if id == GEMINI
                && let Some(key) = &key
            {
                engines.push(import::Engine::Gemini(key.clone()));
            }
        }
        engines
    }

    /// Whether an imported file stays on this computer.
    pub(super) fn imports_locally(&self) -> bool {
        let first = self
            .active(Work::Transcribe)
            .find(|id| id == GEMINI || id == SPEECH.id);
        first.is_some_and(|id| id == SPEECH.id)
    }

    pub(super) fn tools(&self, work: Work) -> Vec<Tool> {
        self.active(work)
            .filter_map(|id| match id.as_str() {
                GEMINI => self.assistant_key().map(Tool::Gemini),
                APPLE => Some(Tool::Apple),
                id => Some(Tool::Local(package(id)?, self.library.root().into())),
            })
            .collect()
    }

    /// Looks up the sentence for a small writer. It is asked at every pause, so
    /// only the fast local one will do.
    pub(super) fn finder(&self) -> Option<Tool> {
        let local = |tool: &Tool| matches!(tool, Tool::Local(..));
        self.tools(Work::Place).into_iter().find(local)
    }

    /// Someone began to write. Load the local models that will be asked first.
    pub(super) fn warm_models(&self) {
        let local = |tool: &Tool| matches!(tool, Tool::Local(..));
        let write = self.tools(Work::Write).into_iter().next().filter(local);
        let place = if write.is_some() {
            self.finder()
        } else {
            self.tools(Work::Place).into_iter().next().filter(local)
        };
        let tools: Vec<_> = write.into_iter().chain(place).collect();
        if !tools.is_empty() {
            self.assistant.warm(tools);
        }
    }

    pub(super) fn poll_models(&mut self, cx: &mut Context<Self>) {
        for package in PACKAGES {
            let Some(model) = self.models.states.get_mut(package.id) else {
                continue;
            };
            let Some(download) = &mut model.download else {
                continue;
            };
            match download.result.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    let done = download.done.load(Ordering::Relaxed) / 1_000_000;
                    if done == download.shown {
                        continue;
                    }
                    download.shown = done;
                }
                result => {
                    let cancelled = download.cancel.load(Ordering::Relaxed);
                    model.error = match result {
                        _ if cancelled => None,
                        Ok(result) => result.err().map(|e| e.to_string()),
                        Err(_) => Some(
                            t!(
                                "模型下載中斷，請再試一次",
                                "The download was interrupted. Try again"
                            )
                            .into(),
                        ),
                    };
                    model.download = None;
                    // The system prepares a new model once, which takes a while.
                    if package.served && self.installed(package) {
                        let root = self.library.root().into();
                        self.assistant.warm(vec![Tool::Local(package, root)]);
                    }
                    self.refresh_key();
                }
            }
            cx.notify();
        }
    }

    fn download_model(&mut self, package: &'static Package, cx: &mut Context<Self>) {
        let model = self.models.states.entry(package.id).or_default();
        if model.download.is_some() {
            return;
        }
        let (done, cancel) = (
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (tx, result) = mpsc::channel();
        let (root, count, stop) = (self.library.root().to_owned(), done.clone(), cancel.clone());
        std::thread::spawn(move || {
            let _ = tx.send(package.download(&root, &stop, |n| count.store(n, Ordering::Relaxed)));
        });
        model.error = None;
        model.download = Some(Download {
            done,
            cancel,
            result,
            shown: 0,
        });
        cx.notify();
    }

    fn remove_model(&mut self, package: &'static Package, cx: &mut Context<Self>) {
        let result = package.remove(self.library.root());
        let model = self.models.states.entry(package.id).or_default();
        model.confirm = false;
        model.error = result.err().map(|e| e.to_string());
        self.refresh_key();
        cx.notify();
    }

    fn arrange(
        &mut self,
        work: Work,
        change: impl FnOnce(&mut Vec<Choice>),
        cx: &mut Context<Self>,
    ) {
        let mut order = self.choices(work);
        change(&mut order);
        self.models.error = self.library.set_order(work, order).err();
        self.refresh_key();
        cx.notify();
    }

    /// The models for one kind of work, in the order they are tried.
    pub(super) fn model_list(&self, work: Work, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap_3();
        let mut number = 0;
        for (i, choice) in self.choices(work).into_iter().enumerate() {
            let place = (choice.on && self.usable(&choice.id)).then(|| {
                number += 1;
                number
            });
            list = list.child(self.model_row(work, i, &choice, place, cx));
        }
        list.when_some(self.models.error.clone(), |d, e| {
            d.child(muted(e).text_color(rgb(DANGER)))
        })
    }

    fn model_row(
        &self,
        work: Work,
        index: usize,
        choice: &Choice,
        place: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Div {
        // Actions of the three lists need names of their own.
        let [up, switch, act] = match work {
            Work::Transcribe => ["transcribe-up", "transcribe-on", "transcribe-act"],
            Work::Write => ["write-up", "write-on", "write-act"],
            Work::Place => ["place-up", "place-on", "place-act"],
        };
        let package = package(&choice.id);
        let state = package.and_then(|p| self.models.states.get(p.id));
        let usable = self.usable(&choice.id);
        let (name, details) = match (choice.id.as_str(), package) {
            (GEMINI, _) if !usable => (
                "Gemini".into(),
                t!("雲端 · 尚未設定金鑰", "Cloud · no key yet").into(),
            ),
            (GEMINI, _) => {
                let model = match work {
                    Work::Transcribe => live::MODEL,
                    Work::Write => assist::WRITER,
                    Work::Place => assist::CHOOSER,
                };
                ("Gemini".into(), tf!("雲端 · {model}", "Cloud · {model}"))
            }
            (APPLE, _) => {
                let details = match (usable, work) {
                    (false, _) => t!(
                        "本機 · 需要 macOS 26 並開啟 Apple Intelligence",
                        "Local · needs macOS 26 with Apple Intelligence"
                    ),
                    (_, Work::Write) => t!(
                        "本機 · 不用下載，常離題或用錯語言",
                        "Local · no download, often strays"
                    ),
                    _ => t!("本機 · 不用下載", "Local · no download"),
                };
                (
                    t!("macOS 內建模型", "Built into macOS").into(),
                    details.into(),
                )
            }
            (_, Some(package)) => {
                let details = if package.supported() {
                    tf!(
                        "本機 · {} · {}",
                        "Local · {} · {}",
                        size(package.size()),
                        about(package)
                    )
                } else {
                    t!(
                        "本機 · 需要 Apple 晶片的 Mac",
                        "Local · needs a Mac with Apple silicon"
                    )
                    .into()
                };
                (package.name.to_owned(), details)
            }
            _ => {
                let mut services = self.library.services().iter();
                let service = services.find(|s| s.id.to_string() == choice.id);
                service.map_or_else(Default::default, |s| {
                    (s.name.clone(), tf!("雲端 · {}", "Cloud · {}", s.model))
                })
            }
        };
        let action = |label| manager::action(act, index, label);
        let model_action: Option<AnyElement> = match package {
            None if choice.id == GEMINI && !usable => Some(
                action(t!("設定金鑰", "Add key"))
                    .on_click(cx.listener(|s, _, w, cx| s.show_services(w, cx)))
                    .into_any_element(),
            ),
            Some(package) if state.is_some_and(|s| s.download.is_some()) => Some(
                action(t!("取消", "Cancel"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        // The entry stays until the thread has cleaned up.
                        if let Some(model) = s.models.states.get(package.id)
                            && let Some(download) = &model.download
                        {
                            download.cancel.store(true, Ordering::Relaxed);
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            Some(package) if usable => Some(
                action(t!("移除", "Remove"))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.models.states.entry(package.id).or_default().confirm = true;
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            Some(package) if package.supported() => Some(
                action(t!("下載", "Download"))
                    .on_click(cx.listener(move |s, _, _, cx| s.download_model(package, cx)))
                    .into_any_element(),
            ),
            _ => None,
        };
        let controls =
            div()
                .flex()
                .items_center()
                .gap_1()
                .children(model_action)
                .when(index > 0, |d| {
                    d.child(manager::action(up, index, t!("上移", "Move up")).on_click(
                        cx.listener(move |s, _, _, cx| {
                            s.arrange(work, |all| all.swap(index, index - 1), cx)
                        }),
                    ))
                })
                .child(
                    div()
                        .debug_selector(move || format!("{switch}-{index}"))
                        .ml_1()
                        .child(Switch::new((switch, index)).checked(choice.on).on_click(
                            cx.listener(move |s, on: &bool, _, cx| {
                                let on = *on;
                                s.arrange(work, |all| all[index].on = on, cx)
                            }),
                        )),
                );
        let row = div()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(200.))
                    .gap_2()
                    .when(place.is_none(), |d| d.opacity(0.65))
                    // Only what will really be tried has a number.
                    .child(
                        div()
                            .w(px(16.))
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(rgb(ui::MUTED))
                            .child(place.map_or("–".to_owned(), |n| n.to_string())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().child(name))
                            .child(muted(details).text_xs()),
                    ),
            )
            .child(controls);
        let mut block = div().flex().flex_col().gap_2().child(row);
        let (Some(package), Some(state)) = (package, state) else {
            return block;
        };
        if let Some(download) = &state.download {
            let (done, total) = (download.done.load(Ordering::Relaxed), package.size());
            block = block
                .child(
                    muted(tf!(
                        "下載中 · {} / {}",
                        "Downloading · {} / {}",
                        size(done),
                        size(total)
                    ))
                    .text_xs(),
                )
                .child(
                    div().h(px(3.)).rounded_full().bg(rgb(0xe8ecea)).child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(rgb(0x13594e))
                            .w(relative(done as f32 / total as f32)),
                    ),
                );
        } else if state.confirm {
            block = block.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(muted(t!(
                        "移除後要重新下載才能使用。",
                        "You will have to download it again to use it."
                    )))
                    .child(
                        button("model-keep", t!("取消", "Cancel"), false).on_click(cx.listener(
                            move |s, _, _, cx| {
                                s.models.states.entry(package.id).or_default().confirm = false;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button("model-confirm", t!("移除", "Remove"), false)
                            .text_color(rgb(DANGER))
                            .on_click(cx.listener(move |s, _, _, cx| s.remove_model(package, cx))),
                    ),
            );
        }
        block.when_some(state.error.clone(), |d, e| {
            d.child(muted(e).text_color(rgb(DANGER)))
        })
    }

    pub(super) fn model_page(&self, cx: &mut Context<Self>) -> Div {
        let part = |title, about: &'static str, list: Div, last: &'static str| {
            settings::section()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(settings::label(title))
                        .child(settings::caption(about)),
                )
                .child(list)
                .child(settings::caption(last).text_xs())
        };
        div()
            .child(settings::heading(
                t!("模型", "Models"),
                t!("每項工作由上往下使用，前一個不能用時自動換下一個。把本機模型移到最上面，就會優先在這台電腦上執行。", "For each kind of work, Cue starts at the top and moves on when a model cannot be used. Move a local model to the top to work on this computer first."),
            ))
            .child(part(
                t!("轉錄", "Transcribe"),
                t!("把聲音變成逐字稿。", "Turns sound into text."),
                self.model_list(Work::Transcribe, cx),
                t!("下次開始轉錄時生效。匯入音檔只使用這裡的 Gemini 或 X-ASR，以排在前面的優先。", "Applies from the next start. Importing audio uses only Gemini or X-ASR from this list, whichever comes first."),
            ))
            .child(part(
                t!("整理筆記", "Tidy up notes"),
                t!("把匆忙打下的幾個字寫成三種看得懂的說法。", "Turns a few hasty words into three clear versions."),
                self.model_list(Work::Write, cx),
                t!("都不能用時不會出現建議，仍可放上原文。", "If none can be used there are no suggestions, and you can still place your own words."),
            ))
            .child(part(
                t!("找對應的句子", "Find the sentence"),
                t!("決定筆記要放在哪一句話旁邊。", "Decides which sentence a note goes beside."),
                self.model_list(Work::Place, cx),
                t!("都不能用時，依開始打字的時間放置。", "If none can be used, the time you began typing decides."),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Choice, WRITER, arranged, size};

    fn all(ids: &str) -> Vec<Choice> {
        ids.split_whitespace()
            .map(|id| Choice {
                id: id.trim_start_matches('-').into(),
                on: !id.starts_with('-'),
            })
            .collect()
    }

    #[test]
    fn new_models_join_an_order_and_missing_ones_leave_it() {
        for (stored, defaults, result) in [
            ("", "a b -c", "a b -c"),
            ("c -a b", "a b c", "c -a b"),
            ("c a", "a b c", "c a b"),
            ("c a gone", "a c", "c a"),
            ("c", "a b c", "a b c"),
        ] {
            assert_eq!(
                arranged(&all(stored), all(defaults)),
                all(result),
                "{stored}"
            );
        }
    }

    #[test]
    fn sizes_are_short() {
        assert_eq!(size(175_693_762), "175 MB");
        assert_eq!(size(WRITER.size()), "2.8 GB");
    }
}
