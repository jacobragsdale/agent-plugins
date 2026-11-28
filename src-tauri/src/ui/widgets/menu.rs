use crate::ui::assets;
use crate::ui::theme::{self, Tone};
use gpui::{
    anchored, deferred, div, prelude::*, px, svg, App, Corner, ElementId, SharedString, Window,
};
use std::rc::Rc;

type Action = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

pub(crate) struct MenuItem {
    label: SharedString,
    danger: bool,
    disabled: bool,
    checked: bool,
    action: Option<Action>,
}

impl MenuItem {
    pub(crate) fn new(
        label: impl Into<SharedString>,
        action: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            danger: false,
            disabled: false,
            checked: false,
            action: Some(Rc::new(action)),
        }
    }

    /// A line that says there is nothing to pick.
    pub(crate) fn note(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            danger: false,
            disabled: true,
            checked: false,
            action: None,
        }
    }

    /// Something that removes or discards: drawn in red.
    pub(crate) fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// The choice in force, marked with a tick.
    pub(crate) fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
}

/// A list of choices that opens under the thing that was clicked. It draws
/// over everything else, closes on a click elsewhere, and closes after a
/// choice. The owner keeps whether it is open and puts it, when it is, in a
/// zero-size box at the corner it should hang from.
#[derive(IntoElement)]
pub(crate) struct Menu {
    id: ElementId,
    items: Vec<MenuItem>,
    corner: Corner,
    on_dismiss: Action,
}

impl Menu {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        items: Vec<MenuItem>,
        on_dismiss: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            items,
            corner: Corner::TopLeft,
            on_dismiss: Rc::new(on_dismiss),
        }
    }

    /// The corner of the menu that sits on the anchor point.
    pub(crate) fn corner(mut self, corner: Corner) -> Self {
        self.corner = corner;
        self
    }
}

impl RenderOnce for Menu {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let dismiss = self.on_dismiss;
        let has_ticks = self.items.iter().any(|item| item.checked);
        let panel = div()
            .id(self.id)
            .occlude()
            .mt_1()
            .min_w(px(180.))
            .p_1()
            .flex()
            .flex_col()
            .rounded(theme::RADIUS)
            .bg(gpui::rgb(theme::PANEL))
            .border_1()
            .border_color(gpui::rgba(theme::BORDER_STRONG))
            .text_size(theme::TEXT_SM)
            .text_color(theme::text())
            .on_mouse_down_out({
                let dismiss = dismiss.clone();
                move |_, window, cx| dismiss(window, cx)
            })
            .children(self.items.into_iter().enumerate().map(|(index, item)| {
                let color = if item.danger {
                    Tone::Red.text()
                } else {
                    theme::text()
                };
                let highlight = if item.danger {
                    Tone::Red.solid()
                } else {
                    Tone::Blue.solid()
                };
                div()
                    .id(index)
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(30.))
                    .px_2()
                    .rounded(px(4.))
                    .whitespace_nowrap()
                    .text_color(color)
                    .when(has_ticks, |this| {
                        this.child(
                            svg()
                                .path(assets::CHECK)
                                .size(px(12.))
                                .flex_none()
                                .text_color(color)
                                .when(!item.checked, |tick| tick.opacity(0.)),
                        )
                    })
                    .child(item.label)
                    .when(item.disabled, |this| this.text_color(theme::muted()))
                    .when(!item.disabled, |this| {
                        this.cursor_pointer()
                            .focusable()
                            .tab_index(0)
                            .hover(move |style| style.bg(highlight).text_color(gpui::white()))
                            .focus(move |style| style.bg(highlight).text_color(gpui::white()))
                            .when_some(item.action, |this, action| {
                                let dismiss = dismiss.clone();
                                this.on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    dismiss(window, cx);
                                    action(window, cx);
                                })
                            })
                    })
            }));
        deferred(
            anchored()
                .anchor(self.corner)
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        )
        .with_priority(2)
    }
}
