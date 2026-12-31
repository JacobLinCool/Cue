use cue_notes::links;
use gpui::{
    AnyElement, HighlightStyle, InteractiveText, IntoElement, SharedString, StyledText,
    UnderlineStyle, px, rgb,
};

pub(crate) const LINE_HEIGHT: f32 = 24.;
pub(crate) const PADDING_X: f32 = 8.;
pub(crate) const PADDING_Y: f32 = 4.;

pub(crate) fn render(text: String, interactive: bool) -> AnyElement {
    let links = links::ranges(&text);
    if links.is_empty() {
        return text.into_any_element();
    }

    let text = SharedString::from(text);
    let style = HighlightStyle {
        color: Some(rgb(0x1767ac).into()),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            ..Default::default()
        }),
        ..Default::default()
    };
    let styled = StyledText::new(text.clone())
        .with_highlights(links.iter().cloned().map(|link| (link, style)));
    if !interactive {
        return styled.into_any_element();
    }
    InteractiveText::new("note-links", styled)
        .on_click(links.clone(), move |index, _, cx| {
            cx.stop_propagation();
            cx.open_url(&text[links[index].clone()]);
        })
        .into_any_element()
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use gpui::{Modifiers, TestAppContext, Window, div, point, prelude::*, px};

    struct Note {
        editing: bool,
    }

    impl Render for Note {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("note")
                .debug_selector(|| "note".into())
                .line_height(px(24.))
                .child(super::render(
                    "https://one.example\nhttps://two.example\n文字".into(),
                    true,
                ))
                .on_click(cx.listener(|note, _, _, _| note.editing = true))
        }
    }

    #[gpui::test]
    fn link_click_opens_only_the_chosen_url_and_plain_text_still_edits(cx: &mut TestAppContext) {
        let (note, cx) = cx.add_window_view(|_, _| Note { editing: false });
        let origin = cx.debug_bounds("note").unwrap().origin;
        assert_eq!(cx.opened_url(), None);
        cx.simulate_click(origin + point(px(5.), px(36.)), Modifiers::none());
        assert_eq!(cx.opened_url().as_deref(), Some("https://two.example"));
        note.read_with(cx, |note, _| assert!(!note.editing));
        cx.simulate_click(origin + point(px(5.), px(60.)), Modifiers::none());
        note.read_with(cx, |note, _| assert!(note.editing));
    }
}
