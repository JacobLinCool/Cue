//! Cloud services besides Gemini that can transcribe: their settings and keys.
use super::{Desk, button, credentials, manager::muted, settings};
use cue_notes::live::{PRESETS, Service};
use gpui::{prelude::*, *};
use gpui_component::input::{Input, InputState};
use std::path::PathBuf;
use uuid::Uuid;

const DANGER: u32 = 0xa43b28;

/// The fields of a service that is being added.
pub(super) struct Form {
    preset: usize,
    name: Entity<InputState>,
    url: Entity<InputState>,
    model: Entity<InputState>,
    key: Entity<InputState>,
}

#[derive(Default)]
pub(super) struct Services {
    form: Option<Form>,
    removing: Option<Uuid>,
    error: Option<String>,
}

impl Services {
    /// Put the hints of an open form into the language in use.
    pub fn translate(&self, w: &mut Window, cx: &mut Context<Desk>) {
        let Some(form) = &self.form else { return };
        for (field, hint) in [
            (&form.name, t!("名稱", "Name")),
            (&form.model, t!("模型名稱", "Model name")),
            (&form.key, t!("貼上 API 金鑰", "Paste the API key")),
        ] {
            field.update(cx, |f, cx| f.set_placeholder(hint, w, cx));
        }
    }
}

fn row() -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap_3()
}

impl Desk {
    pub(super) fn service_key(&self, id: Uuid) -> PathBuf {
        self.key_path.with_file_name(format!("{id}.key"))
    }

    fn choose_preset(&mut self, preset: usize, w: &mut Window, cx: &mut Context<Self>) {
        let (name, url, model) = PRESETS.get(preset).copied().unwrap_or_default();
        let field =
            |value: &'static str, hint: &'static str, w: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(hint)
                        .default_value(value)
                })
            };
        let form = Form {
            preset,
            name: field(name, t!("名稱", "Name"), w, cx),
            url: field(url, "https://example.com/v1", w, cx),
            model: field(model, t!("模型名稱", "Model name"), w, cx),
            key: cx.new(|cx| {
                InputState::new(w, cx)
                    .masked(true)
                    .placeholder(t!("貼上 API 金鑰", "Paste the API key"))
            }),
        };
        let first = if preset < PRESETS.len() {
            &form.key
        } else {
            &form.name
        };
        first.update(cx, |input, cx| input.focus(w, cx));
        if let Some(settings) = &mut self.settings {
            settings.services = Services {
                form: Some(form),
                ..Default::default()
            };
        }
        cx.notify();
    }

    fn add_service(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self
            .settings
            .as_ref()
            .and_then(|s| s.services.form.as_ref())
        else {
            return;
        };
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
        let service = Service {
            id: Uuid::new_v4(),
            name: text(&form.name),
            url: text(&form.url),
            model: text(&form.model),
        };
        let (key, custom) = (text(&form.key), form.preset >= PRESETS.len());
        let result = self.store_service(service, &key, custom);
        if let Some(settings) = &mut self.settings {
            match result {
                Ok(()) => {
                    settings.services = Services::default();
                    settings.focus(w);
                }
                Err(e) => settings.services.error = Some(e),
            }
        }
        self.refresh_key();
        cx.notify();
    }

    fn store_service(&mut self, service: Service, key: &str, custom: bool) -> Result<(), String> {
        service.validate()?;
        let path = self.service_key(service.id);
        if key.is_empty() && !custom {
            return Err(t!(
                "請貼上這個服務的 API 金鑰。",
                "Paste the API key of this service."
            )
            .into());
        }
        if !key.is_empty() {
            credentials::save(&path, key).map_err(|e| {
                if e.kind() == std::io::ErrorKind::InvalidInput {
                    t!(
                        "金鑰只能包含英文字母、數字、連字號與底線。",
                        "A key has only letters, digits, hyphens and underscores."
                    )
                } else {
                    t!(
                        "無法儲存金鑰，請檢查 Cue 設定資料夾的權限。",
                        "Could not save the key. Check the permissions of the Cue settings folder."
                    )
                }
            })?;
        }
        let mut services = self.library.services().to_vec();
        services.push(service);
        let result = self.library.set_services(services);
        if result.is_err() {
            let _ = credentials::clear(&path);
        }
        result
    }

    fn change_services(&mut self, change: impl FnOnce(&mut Vec<Service>), cx: &mut Context<Self>) {
        let mut services = self.library.services().to_vec();
        change(&mut services);
        let result = self.library.set_services(services);
        if let Some(settings) = &mut self.settings {
            settings.services.removing = None;
            settings.services.error = result.err();
        }
        self.refresh_key();
        cx.notify();
    }

    fn remove_service(&mut self, id: Uuid, cx: &mut Context<Self>) {
        // The key goes first. A leftover key would have no entry to remove it by.
        if credentials::clear(&self.service_key(id)).is_err() {
            if let Some(settings) = &mut self.settings {
                settings.services.error =
                    Some(t!("無法移除金鑰，請檢查 Cue 設定資料夾的權限。", "Could not remove the key. Check the permissions of the Cue settings folder.").into());
            }
            cx.notify();
            return;
        }
        self.change_services(|all| all.retain(|s| s.id != id), cx);
    }

    fn service_row(
        &self,
        index: usize,
        service: &Service,
        removing: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = service.id;
        let action =
            |name: &'static str, label: &'static str| super::manager::action(name, index, label);
        let host = service
            .url
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .unwrap_or_default();
        let details = format!("{} · {host}", service.model);
        row()
            .child(
                div()
                    .flex_1()
                    .min_w(px(160.))
                    .child(div().text_sm().child(service.name.clone()))
                    .child(muted(details).text_xs()),
            )
            .child(if removing {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(muted(t!(
                        "移除服務和金鑰？",
                        "Remove the service and its key?"
                    )))
                    .child(
                        action("service-keep", t!("取消", "Cancel")).on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Some(settings) = &mut s.settings {
                                    settings.services.removing = None;
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        action("service-confirm", t!("移除", "Remove"))
                            .text_color(rgb(DANGER))
                            .on_click(cx.listener(move |s, _, _, cx| s.remove_service(id, cx))),
                    )
            } else {
                div().flex().items_center().gap_1().child(
                    action("service-remove", t!("移除", "Remove")).on_click(cx.listener(
                        move |s, _, _, cx| {
                            if let Some(settings) = &mut s.settings {
                                settings.services.removing = Some(id);
                            }
                            cx.notify();
                        },
                    )),
                )
            })
    }

    fn service_form(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let custom = form.preset >= PRESETS.len();
        let mut presets = div().flex().flex_wrap().gap_1();
        let names = PRESETS
            .iter()
            .map(|p| p.0)
            .chain([t!("其他相容服務", "Other compatible service")]);
        for (i, name) in names.enumerate() {
            presets = presets.child(
                settings::choice(("preset", i), name, form.preset == i)
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_preset(i, w, cx))),
            );
        }
        let field = |id: &'static str, input: &Entity<InputState>| {
            div()
                .debug_selector(move || id.into())
                .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "enter" {
                        cx.stop_propagation();
                        s.add_service(w, cx);
                    }
                }))
                .child(Input::new(input))
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(presets)
            .when(custom, |d| {
                d.child(muted(
                    t!("適用提供 OpenAI 格式 /audio/transcriptions 的服務，包括自己架設的伺服器。", "For services with the OpenAI format for /audio/transcriptions, including your own server."),
                ))
                .child(field("service-name", &form.name))
                .child(field("service-url", &form.url))
                .child(field("service-model", &form.model))
            })
            .child(field("service-key", &form.key))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("service-cancel", t!("取消", "Cancel"), false).on_click(cx.listener(
                            |s, _, w, cx| {
                                if let Some(settings) = &mut s.settings {
                                    settings.services = Services::default();
                                    settings.focus(w);
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button("service-save", t!("加入", "Add"), true)
                            .on_click(cx.listener(|s, _, w, cx| s.add_service(w, cx))),
                    ),
            )
    }

    /// The added services and a way to add one.
    pub(super) fn backup_services(&self, state: &Services, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap_3();
        for (i, service) in self.library.services().iter().enumerate() {
            let removing = state.removing == Some(service.id);
            list = list.child(self.service_row(i, service, removing, cx));
        }
        list.map(|d| match &state.form {
            Some(form) => d.child(self.service_form(form, cx)),
            None => d.child(
                div().flex().child(
                    button(
                        "service-add",
                        t!("新增轉錄服務", "Add a transcription service"),
                        false,
                    )
                    .on_click(cx.listener(|s, _, w, cx| s.choose_preset(0, w, cx))),
                ),
            ),
        })
        .when_some(state.error.clone(), |d, e| {
            d.child(muted(e).text_color(rgb(DANGER)))
        })
    }
}
