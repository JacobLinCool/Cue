use super::{
    Desk, Item,
    ui::{self, divider},
};
use cue_notes::paper::Tool;
use gpui::{prelude::*, *};
use gpui_component::{kbd::Kbd, tooltip::Tooltip};

// The keyboard handler and the toolbar advertise the same shortcuts.
const TOOLS: &[(Tool, &str, &str, &str, &str, &str)] = &[
    (
        Tool::Select,
        "select",
        "選取與移動",
        "Select and move",
        "v",
        "select.svg",
    ),
    (Tool::Text, "type", "文字", "Text", "t", "type.svg"),
    (Tool::Pen, "pen", "手繪", "Pen", "p", "pencil.svg"),
    (Tool::Line, "line", "直線", "Line", "l", "minus.svg"),
    (
        Tool::Arrow,
        "arrow",
        "箭頭",
        "Arrow",
        "a",
        "arrow-up-right.svg",
    ),
    (Tool::Box, "rect", "矩形", "Rectangle", "r", "square.svg"),
    (
        Tool::Diamond,
        "diamond",
        "菱形",
        "Diamond",
        "d",
        "diamond.svg",
    ),
    (Tool::Oval, "oval", "橢圓", "Oval", "o", "circle.svg"),
    (Tool::Rubber, "rub", "橡皮擦", "Eraser", "e", "eraser.svg"),
];

pub(super) fn tool_for_key(key: &str) -> Option<Tool> {
    TOOLS
        .iter()
        .find_map(|&(tool, _, _, _, shortcut, _)| (key == shortcut).then_some(tool))
}

fn group() -> Div {
    div().flex().items_center().gap(px(2.))
}

fn control(
    id: &'static str,
    label: &'static str,
    shortcut: Option<&'static str>,
    selected: bool,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(|| id.into())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .size(ui::CONTROL)
        .when(selected, |d| d.bg(rgb(ui::TINT)))
        .when(!enabled, |d| d.opacity(0.35))
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(rgb(if selected { ui::TINT } else { ui::HOVER })))
        })
        .tooltip(move |w, cx| {
            let key = shortcut.map(|key| Kbd::new(Keystroke::parse(key).expect("canvas shortcut")));
            Tooltip::new(label).key_binding(key).build(w, cx)
        })
}

fn tone(selected: bool) -> u32 {
    if selected { ui::ACCENT } else { 0x4b605b }
}

fn icon(path: &'static str, selected: bool) -> impl IntoElement {
    ui::glyph(path, tone(selected))
}

impl Desk {
    fn canvas_drawing(&self, cx: &mut Context<Self>) -> Div {
        let mut tools = group().flex_wrap();
        for &(tool, id, chinese, english, key, path) in TOOLS {
            let selected = self.tool == tool;
            tools = tools.child(
                control(id, t!(chinese, english), Some(key), selected, true)
                    .child(icon(path, selected))
                    .on_click(cx.listener(move |s, _, w, cx| s.choose_tool(tool, w, cx))),
            );
        }

        let paste = control(
            "paste",
            t!("貼上文字、連結或圖片", "Paste text, a link or an image"),
            Some("secondary-v"),
            false,
            true,
        )
        .child(icon("paste.svg", false))
        .on_click(cx.listener(|s, _, w, cx| s.paste(w, cx)));
        tools.child(paste)
    }

    fn canvas_history(&self, cx: &mut Context<Self>) -> Div {
        let undo = self.history().can_undo();
        let redo = self.history().can_redo();
        group()
            .child(
                control("undo", t!("復原", "Undo"), Some("secondary-z"), false, undo)
                    .child(icon("undo-2.svg", false))
                    .when(undo, |d| {
                        d.on_click(cx.listener(|s, _, w, cx| s.undo_paper(w, cx)))
                    }),
            )
            .child(
                control(
                    "redo",
                    t!("重做", "Redo"),
                    Some("secondary-shift-z"),
                    false,
                    redo,
                )
                .child(icon("redo.svg", false))
                .when(redo, |d| {
                    d.on_click(cx.listener(|s, _, w, cx| s.redo_paper(w, cx)))
                }),
            )
    }

    fn canvas_style(&self, cx: &mut Context<Self>) -> Div {
        let (tool, color, width, filled) = match self.selection {
            Some(Item::Ink(i)) => {
                let stroke = &self.paper().ink[i];
                (stroke.tool, stroke.color, stroke.width, stroke.filled)
            }
            Some(Item::Block(i)) => (Tool::Text, self.paper().blocks[i].color, 0., false),
            Some(Item::Image(_)) => (Tool::Select, self.color, 0., false),
            None => (self.tool, self.color, self.stroke_width, self.filled),
        };
        let mut style = group().flex_wrap();
        if matches!(self.selection, Some(Item::Image(_))) {
            style = style.child(div().text_xs().text_color(rgb(ui::MUTED)).child(t!(
                "拖曳圖片四角可等比例縮放",
                "Drag a corner to scale the image"
            )));
        } else if matches!(tool, Tool::Select | Tool::Rubber) {
            return style
                .text_xs()
                .text_color(rgb(ui::MUTED))
                .child(if tool == Tool::Select {
                    t!(
                        "拖曳物件可移動，點兩下文字可編輯",
                        "Drag to move, double-click text to edit"
                    )
                } else {
                    t!(
                        "點選圖形或筆跡即可擦除",
                        "Click a shape or stroke to erase it"
                    )
                });
        }
        if tool != Tool::Select {
            for (id, label, value) in [
                ("graphite", t!("墨色", "Ink"), 0x233c38),
                ("green", t!("綠色", "Green"), 0x15594f),
                ("blue", t!("藍色", "Blue"), 0x305cbd),
                ("violet", t!("紫色", "Purple"), 0x8040aa),
                ("red", t!("紅色", "Red"), 0xc44d32),
            ] {
                style = style.child(
                    control(id, label, None, false, true)
                        .size(px(26.))
                        .rounded_full()
                        .when(color == value, |d| d.border_2().border_color(rgb(value)))
                        .child(div().size(px(16.)).rounded_full().bg(rgb(value)))
                        .on_click(cx.listener(move |s, _, _, cx| s.set_color(value, cx))),
                );
            }
            if tool != Tool::Text {
                style = style.child(divider());
                for (id, label, value) in [
                    ("thin", t!("細線", "Thin"), 1.5),
                    ("medium", t!("一般線條", "Medium"), 2.3),
                    ("thick", t!("粗線", "Thick"), 4.5),
                ] {
                    let selected = width == value;
                    style = style.child(
                        control(id, label, None, selected, true)
                            .child(
                                div()
                                    .w(px(17.))
                                    .h(px(value))
                                    .rounded_full()
                                    .bg(rgb(tone(selected))),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| s.set_width(value, cx))),
                    );
                }
                if matches!(tool, Tool::Box | Tool::Diamond | Tool::Oval) {
                    style = style.child(
                        control("fill", t!("填色", "Fill"), None, filled, true)
                            .child(icon("fill.svg", filled))
                            .on_click(cx.listener(|s, _, _, cx| s.toggle_fill(cx))),
                    );
                }
            }
        }
        if self.selection.is_some() {
            style = style
                .child(divider())
                .when(tool == Tool::Text, |d| {
                    d.child(
                        control(
                            "edit-block",
                            t!("編輯文字或連結", "Edit text or link"),
                            Some("enter"),
                            false,
                            true,
                        )
                        .child(icon("pencil.svg", false))
                        .on_click(cx.listener(|s, _, w, cx| s.edit_selected(w, cx))),
                    )
                })
                .child(
                    control(
                        "duplicate",
                        t!("建立副本", "Duplicate"),
                        Some("secondary-d"),
                        false,
                        true,
                    )
                    .child(icon("duplicate.svg", false))
                    .on_click(cx.listener(|s, _, _, cx| s.duplicate(cx))),
                )
                .child(
                    control(
                        "delete",
                        t!("刪除物件", "Delete"),
                        Some("backspace"),
                        false,
                        true,
                    )
                    .child(icon("delete.svg", false))
                    .on_click(cx.listener(|s, _, _, cx| s.delete_selected(cx))),
                );
        }
        style
    }

    /// The tools, then the style of the chosen tool or object. Undo keeps its
    /// place at the right end whatever the style row shows.
    pub(super) fn canvas_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let stacked = window.viewport_size().width < px(800.);
        let row = || div().flex().items_center().w_full().h(ui::CONTROL);
        let bar = div()
            .flex_shrink_0()
            .px(px(if stacked { 8. } else { 12. }))
            .py(px(5.))
            .border_b_1()
            .border_color(rgb(ui::LINE));
        let tools = self.canvas_drawing(cx);
        let style = self.canvas_style(cx);
        let history = self.canvas_history(cx);
        if stacked {
            bar.flex()
                .flex_col()
                .gap_1()
                .child(row().justify_between().child(tools).child(history))
                .child(row().child(style))
        } else {
            bar.child(
                row()
                    .child(tools)
                    .child(divider())
                    .child(style)
                    .child(div().flex_1())
                    .child(history),
            )
        }
    }
}
