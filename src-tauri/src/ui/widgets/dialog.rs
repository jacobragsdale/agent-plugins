use super::Scrollbar;
use crate::ui::theme;
use gpui::{
    div, prelude::*, px, AnyElement, App, FontWeight, MouseButton, Pixels, ScrollHandle,
    SharedString, Window,
};

/// The panel every dialog draws itself in: a title, a sentence under it, a
/// body that scrolls when the window is short, and buttons that stay put.
#[derive(IntoElement)]
pub(crate) struct DialogFrame {
    title: SharedString,
    description: Option<SharedString>,
    width: Pixels,
    scroll: ScrollHandle,
    children: Vec<AnyElement>,
    footer: Option<AnyElement>,
}

impl DialogFrame {
    pub(crate) fn new(title: impl Into<SharedString>, scroll: &ScrollHandle) -> Self {
        Self {
            title: title.into(),
            description: None,
            width: px(520.),
            scroll: scroll.clone(),
            children: Vec::new(),
            footer: None,
        }
    }

    pub(crate) fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    pub(crate) fn width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    /// The row of buttons along the bottom.
    pub(crate) fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }
}

impl ParentElement for DialogFrame {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for DialogFrame {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let viewport = window.viewport_size();
        let width = self.width.min(viewport.width - px(32.));
        let max_height = (viewport.height - px(48.)).max(px(240.));
        div()
            .id("dialog")
            .occlude()
            .w(width)
            .max_h(max_height)
            .flex()
            .flex_col()
            .p_6()
            .rounded(theme::RADIUS_LARGE)
            .bg(gpui::rgb(theme::PANEL))
            .border_1()
            .border_color(gpui::rgba(theme::BORDER_STRONG))
            .text_color(theme::text())
            .text_size(theme::TEXT_SM)
            // A click inside the panel is not a click on the backdrop behind it.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_none()
                    .text_size(theme::TEXT_LG)
                    .font_weight(FontWeight::BOLD)
                    .child(self.title),
            )
            .when_some(self.description, |this, description| {
                this.child(
                    div()
                        .flex_none()
                        .mt_1()
                        .text_color(theme::muted())
                        .child(description),
                )
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_shrink()
                    .min_h_0()
                    .child(
                        div()
                            .id("dialog-body")
                            .flex()
                            .flex_col()
                            .flex_shrink()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .pr_3()
                            .children(self.children),
                    )
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right(px(-8.))
                            .w(px(12.))
                            .child(Scrollbar::new("dialog-scrollbar", self.scroll.clone())),
                    ),
            )
            .when_some(self.footer, |this, footer| {
                this.child(div().flex_none().child(footer))
            })
    }
}

/// A dialog's buttons, pushed to the right.
pub(crate) fn dialog_actions() -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(10.))
        .mt(px(22.))
}
