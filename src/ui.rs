//! The few colours and controls every page shares. Controls stay quiet, so the
//! transcript and the canvases are what people see first.
use gpui::{prelude::*, *};
use gpui_component::tooltip::Tooltip;

pub(super) const TEXT: u32 = 0x233c38;
pub(super) const MUTED: u32 = 0x61736f;
pub(super) const LINE: u32 = 0xe8ecea;
pub(super) const HOVER: u32 = 0xeff3f1;
pub(super) const SIDE: u32 = 0xf8faf9;
pub(super) const ACCENT: u32 = 0x13594e;
/// The background of whatever is selected.
pub(super) const TINT: u32 = 0xe3eeea;

/// One height for every control in a bar.
pub(super) const CONTROL: Pixels = px(28.);

pub(super) fn button(id: &'static str, label: &'static str, on: bool) -> Stateful<Div> {
    div()
        .debug_selector(|| id.into())
        .id(id)
        .h(CONTROL)
        .flex_shrink_0()
        .px(px(10.))
        .rounded_md()
        .text_sm()
        .whitespace_nowrap()
        .cursor_pointer()
        .border_1()
        .border_color(rgb(if on { ACCENT } else { 0xdce3e0 }))
        .bg(rgb(if on { ACCENT } else { 0xffffff }))
        .text_color(rgb(if on { 0xffffff } else { TEXT }))
        .hover(|s| s.bg(rgb(if on { 0x1b6a5d } else { HOVER })))
        .active(|s| s.opacity(0.85))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .child(label)
}

/// A square control without a label. The tooltip names it.
pub(super) fn icon_button(
    id: impl Into<ElementId>,
    path: &'static str,
    tip: impl Into<SharedString>,
) -> Stateful<Div> {
    let tip = tip.into();
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(CONTROL)
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(rgb(HOVER)))
        .active(|s| s.bg(rgb(TINT)))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(glyph(path, 0x4b605b))
}

pub(super) fn glyph(path: &'static str, color: u32) -> Svg {
    svg()
        .path(path)
        .size(px(16.))
        .flex_shrink_0()
        .text_color(rgb(color))
}

pub(super) fn divider() -> Div {
    div().mx(px(4.)).h(px(16.)).w(px(1.)).bg(rgb(0xdce3e0))
}
