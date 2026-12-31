//! The columns of the workspace: their widths, headers and folded strips, and
//! which canvas the tools and shortcuts apply to.
use super::{Desk, ui};
use crate::board::{History, Surface};
use cue_notes::layout::View;
use gpui::{prelude::*, *};
use gpui_component::{
    Sizable,
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

/// The width of a folded column.
pub(super) const STRIP: Pixels = px(36.);
/// Open columns share the window, but never get narrower than this. When they
/// no longer fit, the columns scroll sideways.
const MIN_WIDTH: Pixels = px(220.);
/// Below this width a header keeps only its icons.
const COMPACT: Pixels = px(330.);

fn view_name(view: View) -> String {
    match view {
        View::Canvas(i) => tf!("畫布 {}", "Canvas {}", i + 1),
    }
}

fn icon_button(id: (&'static str, usize), path: &'static str, tip: &'static str) -> Stateful<Div> {
    ui::icon_button(id, path, tip).debug_selector(move || format!("{}-{}", id.0, id.1))
}

/// The width of each open column, and of all columns together.
pub(super) struct Widths {
    pub open: Pixels,
    pub total: Pixels,
}

impl Desk {
    pub(super) fn widths(&self, window: &Window) -> Widths {
        let layout = &self.book.layout;
        let open = layout.open_columns();
        let strips = STRIP * (layout.columns() - open) as f32;
        let width = ((window.viewport_size().width - strips) / open as f32).max(MIN_WIDTH);
        Widths {
            open: width,
            total: width * open as f32 + strips,
        }
    }

    /// Start afresh after another note replaces the open one.
    pub(super) fn reset_canvases(&mut self) {
        self.editor = None;
        self.selection = None;
        self.gesture = None;
        self.surfaces = self.book.canvases().map(|_| Surface::default()).collect();
        self.canvas = self.book.layout.open_canvases().next().unwrap_or(0);
    }

    pub(super) fn canvas_open(&self) -> bool {
        self.book.layout.open_canvases().any(|c| c == self.canvas)
    }

    /// Point the tools and shortcuts at another canvas.
    pub(super) fn activate(&mut self, canvas: usize, cx: &mut Context<Self>) {
        if self.canvas != canvas {
            self.end_editor();
            self.selection = None;
            self.gesture = None;
            self.canvas = canvas;
            cx.notify();
        }
    }

    /// Save a changed layout and keep the tools on a canvas people can see.
    fn columns_changed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.surfaces
            .resize_with(self.book.canvases().count(), Surface::default);
        if !self.canvas_open() {
            self.end_editor();
            self.selection = None;
            self.gesture = None;
            if let Some(next) = self.book.layout.open_canvases().next() {
                self.canvas = next;
            }
        }
        if self.editor.is_none() {
            // A menu gives up the focus only after its item has run.
            let focus = self.canvas_focus.clone();
            w.defer(cx, move |w, _| w.focus(&focus));
        }
        self.save();
        cx.notify();
    }

    pub(super) fn toggle_fold(&mut self, column: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.book.layout.toggle_fold(column) {
            // The player folds away with the transcript.
            if self.book.layout.transcript_folded {
                self.pause_playback();
            }
            self.columns_changed(w, cx);
        }
    }

    /// Add a pane at the right end. Without a view it gets a blank canvas.
    pub(super) fn add_pane(&mut self, view: Option<View>, w: &mut Window, cx: &mut Context<Self>) {
        let view = view.unwrap_or_else(|| View::Canvas(self.book.blank_canvas()));
        self.book.layout.add(view);
        self.columns_changed(w, cx);
        let View::Canvas(canvas) = view;
        self.activate(canvas, cx);
        // Prepaint clamps this to the right end.
        self.across.set_offset(point(px(-1e6), px(0.)));
    }

    pub(super) fn show_in_pane(
        &mut self,
        pane: usize,
        view: Option<View>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = view.unwrap_or_else(|| View::Canvas(self.book.blank_canvas()));
        self.book.layout.show(pane, view);
        self.columns_changed(w, cx);
        let View::Canvas(canvas) = view;
        self.activate(canvas, cx);
    }

    pub(super) fn close_pane(&mut self, pane: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.book.layout.close(pane);
        self.columns_changed(w, cx);
    }

    /// The title of a pane, which opens the choice of what the pane shows.
    fn pane_menu(&self, pane: usize, view: View, cx: &mut Context<Self>) -> impl IntoElement {
        let mut views: Vec<_> = self
            .book
            .layout
            .panes
            .iter()
            .map(|p| p.view)
            .chain(self.book.closed_canvases().into_iter().map(View::Canvas))
            .collect();
        views.sort_by_key(|View::Canvas(c)| *c);
        let desk = cx.weak_entity();
        Button::new(("pane-menu", pane))
            .ghost()
            .small()
            .label(view_name(view))
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, _| {
                let choose = |view: Option<View>| {
                    let desk = desk.clone();
                    move |_: &ClickEvent, w: &mut Window, cx: &mut App| {
                        let _ = desk.update(cx, |s, cx| s.show_in_pane(pane, view, w, cx));
                    }
                };
                for &item in &views {
                    menu = menu.item(
                        PopupMenuItem::new(view_name(item))
                            .checked(item == view)
                            .on_click(choose(Some(item))),
                    );
                }
                let closing = desk.clone();
                menu.item(
                    PopupMenuItem::new(t!("新的空白畫布", "New blank canvas"))
                        .on_click(choose(None)),
                )
                .separator()
                .item(
                    PopupMenuItem::new(t!("關閉這一欄，保留內容", "Close column, keep content"))
                        .on_click(move |_, w, cx| {
                            let _ = closing.update(cx, |s, cx| s.close_pane(pane, w, cx));
                        }),
                )
            })
    }

    /// Adds a blank canvas at once, or offers the closed canvases first when there are any.
    fn add_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let closed = self.book.closed_canvases();
        if closed.is_empty() {
            return icon_button(
                ("column-add", 0),
                "add-column.svg",
                t!("在右側新增一欄", "Add a column on the right"),
            )
            .on_click(cx.listener(|s, _, w, cx| s.add_pane(None, w, cx)))
            .into_any_element();
        }
        let desk = cx.weak_entity();
        div()
            .debug_selector(|| "column-add-0".into())
            .child(
                Button::new("column-add-menu")
                    .ghost()
                    .small()
                    .tooltip(t!("在右側新增一欄", "Add a column on the right"))
                    .icon(gpui_component::Icon::empty().path("add-column.svg"))
                    .dropdown_menu_with_anchor(Corner::TopRight, move |mut menu, _, _| {
                        let views = closed.iter().map(|&c| Some(View::Canvas(c)));
                        for view in views.chain([None]) {
                            let desk = desk.clone();
                            let name = view
                                .map_or(t!("新的空白畫布", "New blank canvas").into(), view_name);
                            menu = menu.item(PopupMenuItem::new(name).on_click(move |_, w, cx| {
                                let _ = desk.update(cx, |s, cx| s.add_pane(view, w, cx));
                            }));
                        }
                        menu
                    }),
            )
            .into_any_element()
    }

    pub(super) fn column_headers(
        &self,
        width: Pixels,
        marks: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let layout = &self.book.layout;
        let compact = width < COMPACT;
        let last_open = (0..layout.columns()).rev().find(|&c| !layout.folded(c));
        let several = layout.open_canvases().count() > 1;
        let mut headers = div()
            .flex()
            .flex_shrink_0()
            .h(px(40.))
            .border_b_1()
            .border_color(rgb(ui::LINE));
        for column in 0..layout.columns() {
            if layout.folded(column) {
                headers = headers.child(
                    div()
                        .w(STRIP)
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(column > 0, |d| d.border_l_1().border_color(rgb(ui::LINE)))
                        .child(
                            icon_button(
                                ("unfold", column),
                                "unfold.svg",
                                t!("展開這一欄", "Open this column"),
                            )
                            .on_click(cx.listener(move |s, _, w, cx| s.toggle_fold(column, w, cx))),
                        ),
                );
                continue;
            }
            let mut header = div()
                .w(width)
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.))
                .text_sm()
                .pl(px(if column == 0 { 16. } else { 8. }))
                .pr_2();
            match column.checked_sub(1) {
                None => {
                    let tip = if self.filter {
                        t!("顯示完整逐字稿", "Show the whole transcript")
                    } else {
                        t!("只看劃記的重點", "Show only highlights")
                    };
                    header = header
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(t!("轉錄", "Transcript")),
                                )
                                .when(!compact && marks > 0, |d| {
                                    d.child(
                                        div()
                                            .truncate()
                                            .text_color(rgb(ui::MUTED))
                                            .child(tf!("{marks} 處劃記", "{marks} highlighted")),
                                    )
                                }),
                        )
                        .child(
                            ui::icon_button("filter", "highlighter.svg", tip)
                                .debug_selector(|| "filter".into())
                                .when(self.filter, |d| d.bg(rgb(ui::TINT)))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.filter = !s.filter;
                                    s.follow = false;
                                    cx.notify()
                                })),
                        );
                }
                Some(pane) => {
                    let view = layout.panes[pane].view;
                    let View::Canvas(canvas) = view;
                    header = header
                        .border_l_1()
                        .border_color(rgb(ui::LINE))
                        // With several canvases, show which one the tools apply to.
                        .when(several && canvas == self.canvas, |d| d.bg(rgb(ui::SIDE)))
                        .child(
                            div()
                                .debug_selector(move || format!("pane-menu-{pane}"))
                                .child(self.pane_menu(pane, view, cx)),
                        )
                        .child(div().flex_1())
                        .when(!compact, |d| {
                            d.child(
                                div().id(("write", pane)).child(
                                    ui::icon_button(
                                        "write",
                                        "plus.svg",
                                        t!("在目前位置新增文字", "Add text here"),
                                    )
                                    .debug_selector(|| "write".into())
                                    .on_click(cx.listener(
                                        move |s, _, w, cx| {
                                            s.activate(canvas, cx);
                                            s.filter = false;
                                            let y = f32::from(
                                                -s.scroll.offset().y
                                                    + s.scroll.bounds().size.height * 0.6,
                                            );
                                            s.put([20., y], w, cx);
                                        },
                                    )),
                                ),
                            )
                        });
                }
            }
            headers = headers.child(
                header
                    .when(layout.open_columns() > 1, |d| {
                        d.child(
                            icon_button(
                                ("fold", column),
                                "fold.svg",
                                t!("收合這一欄", "Fold this column"),
                            )
                            .on_click(cx.listener(move |s, _, w, cx| s.toggle_fold(column, w, cx))),
                        )
                    })
                    .when(last_open == Some(column), |d| d.child(self.add_button(cx))),
            );
        }
        headers
    }

    /// The place a folded column keeps in the scrolled page. Its label is a
    /// strip on top, which stays put while the page scrolls.
    pub(super) fn folded_space(&self) -> Div {
        div().w(STRIP).flex_none()
    }

    pub(super) fn folded_strips(&self, width: Pixels, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let layout = &self.book.layout;
        let mut left = px(0.);
        let mut strips = Vec::new();
        for column in 0..layout.columns() {
            if !layout.folded(column) {
                left += width;
                continue;
            }
            let name = match column.checked_sub(1) {
                None => t!("轉錄", "Transcript").to_owned(),
                Some(pane) => view_name(layout.panes[pane].view),
            };
            strips.push(
                div()
                    .id(("strip", column))
                    .debug_selector(move || format!("strip-{column}"))
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(left)
                    .w(STRIP)
                    .pt_4()
                    .flex()
                    .flex_col()
                    .items_center()
                    .when(column > 0, |d| d.border_l_1().border_color(rgb(ui::LINE)))
                    .bg(rgb(ui::SIDE))
                    .text_xs()
                    .text_color(rgb(ui::MUTED))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(ui::HOVER)))
                    .block_mouse_except_scroll()
                    // GPUI cannot rotate text, so the name reads downwards.
                    .children(
                        name.chars()
                            .filter(|c| !c.is_whitespace())
                            .map(|c| div().child(c.to_string())),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.toggle_fold(column, w, cx)))
                    .into_any_element(),
            );
            left += STRIP;
        }
        strips
    }

    pub(super) fn surface(&self) -> &Surface {
        &self.surfaces[self.canvas]
    }

    pub(super) fn paper(&self) -> &cue_notes::Paper {
        self.book.canvas(self.canvas)
    }

    pub(super) fn history(&self) -> &History {
        &self.surface().history
    }
}
