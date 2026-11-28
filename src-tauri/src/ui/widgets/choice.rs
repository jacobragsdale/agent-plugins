use super::keyboard_in_use;
use crate::ui::assets;
use crate::ui::theme::{self, Tone};
use gpui::{div, prelude::*, px, svg, App, ElementId, SharedString, Window};

type Toggle = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;
type Pick = Box<dyn Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static>;

/// A tick box with its label; the whole row takes the click.
#[derive(IntoElement)]
pub(crate) struct Checkbox {
    id: ElementId,
    checked: bool,
    label: SharedString,
    detail: Option<SharedString>,
    on_toggle: Option<Toggle>,
}

impl Checkbox {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        checked: bool,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            checked,
            label: label.into(),
            detail: None,
            on_toggle: None,
        }
    }

    /// Grey text after the label, such as who published a package.
    pub(crate) fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub(crate) fn on_toggle(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Checkbox {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let checked = self.checked;
        let ring = keyboard_in_use(cx);
        div()
            .id(self.id)
            .flex()
            .items_center()
            .gap_2()
            .py(px(2.))
            .text_size(theme::TEXT_SM)
            .cursor_pointer()
            .focusable()
            .tab_index(0)
            .rounded(px(4.))
            .border_1()
            .border_color(gpui::transparent_black())
            .when(ring, |this| {
                this.focus(|style| style.border_color(theme::text()))
            })
            .when_some(self.on_toggle, |this, handler| {
                this.on_click(move |_, window, cx| handler(&!checked, window, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .rounded(px(3.))
                    .border_1()
                    .map(|this| {
                        if checked {
                            this.bg(Tone::Blue.solid()).border_color(Tone::Blue.solid())
                        } else {
                            this.bg(gpui::rgb(theme::FIELD))
                                .border_color(Tone::Gray.line())
                        }
                    })
                    .when(checked, |this| {
                        this.child(
                            svg()
                                .path(assets::CHECK)
                                .size(px(12.))
                                .text_color(gpui::white()),
                        )
                    }),
            )
            .child(div().child(self.label))
            .when_some(self.detail, |this, detail| {
                this.child(
                    div()
                        .text_size(theme::TEXT_XS)
                        .text_color(theme::muted())
                        .child(detail),
                )
            })
    }
}

/// One of a set of answers, of which exactly one is picked.
#[derive(IntoElement)]
pub(crate) struct Radio {
    id: ElementId,
    selected: bool,
    label: SharedString,
    disabled: bool,
    on_pick: Option<Pick>,
}

impl Radio {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        selected: bool,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            selected,
            label: label.into(),
            disabled: false,
            on_pick: None,
        }
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn on_pick(
        mut self,
        handler: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_pick = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Radio {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let selected = self.selected;
        let ring = keyboard_in_use(cx);
        div()
            .id(self.id)
            .flex()
            .items_center()
            .gap_2()
            .py(px(2.))
            .text_size(theme::TEXT_SM)
            .rounded(px(4.))
            .border_1()
            .border_color(gpui::transparent_black())
            .when(self.disabled, |this| this.opacity(0.6))
            .when(!self.disabled, |this| {
                this.cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .when(ring, |this| {
                        this.focus(|style| style.border_color(theme::text()))
                    })
                    .when_some(self.on_pick, |this, handler| {
                        this.on_click(move |event, window, cx| handler(event, window, cx))
                    })
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(16.))
                    .rounded_full()
                    .border_1()
                    .map(|this| {
                        if selected {
                            this.bg(Tone::Blue.solid()).border_color(Tone::Blue.solid())
                        } else {
                            this.bg(gpui::rgb(theme::FIELD))
                                .border_color(Tone::Gray.line())
                        }
                    })
                    .when(selected, |this| {
                        this.child(div().size(px(6.)).rounded_full().bg(gpui::white()))
                    }),
            )
            .child(div().child(self.label))
    }
}

/// A line that opens and closes what is under it. The caller keeps whether it
/// is open and draws the content.
#[derive(IntoElement)]
pub(crate) struct Disclosure {
    id: ElementId,
    open: bool,
    label: SharedString,
    on_toggle: Option<Toggle>,
}

impl Disclosure {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        open: bool,
        label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            open,
            label: label.into(),
            on_toggle: None,
        }
    }

    pub(crate) fn on_toggle(
        mut self,
        handler: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Disclosure {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = self.open;
        let ring = keyboard_in_use(cx);
        div().flex().child(
            div()
                .id(self.id)
                .flex()
                .items_center()
                .gap_1()
                .text_size(px(13.))
                .text_color(theme::muted())
                .cursor_pointer()
                .focusable()
                .tab_index(0)
                .rounded(px(4.))
                .border_1()
                .border_color(gpui::transparent_black())
                .hover(|style| style.text_color(theme::text()))
                .when(ring, |this| {
                    this.focus(|style| style.border_color(theme::text()))
                })
                .when_some(self.on_toggle, |this, handler| {
                    this.on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        handler(&!open, window, cx);
                    })
                })
                .child(
                    svg()
                        .path(if open {
                            assets::CHEVRON_DOWN
                        } else {
                            assets::CHEVRON_RIGHT
                        })
                        .size(px(12.))
                        .flex_none()
                        .text_color(theme::muted()),
                )
                .child(self.label),
        )
    }
}
