use super::keyboard_in_use;
use crate::ui::assets;
use crate::ui::theme::{self, Tone};
use gpui::{
    div, prelude::*, px, radians, svg, App, ClickEvent, ElementId, FontWeight, Global, Pixels,
    SharedString, Task, Transformation, Window,
};
use std::time::{Duration, Instant};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum ButtonStyle {
    /// The one action a row or dialog is for.
    Solid,
    /// Everything else.
    Soft,
    /// Text alone, for an action inside a sentence or a tight row.
    Ghost,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum ButtonSize {
    Small,
    Medium,
}

#[derive(IntoElement)]
pub(crate) struct Button {
    id: ElementId,
    label: SharedString,
    tone: Tone,
    style: ButtonStyle,
    size: ButtonSize,
    disabled: bool,
    loading: bool,
    min_width: Option<Pixels>,
    menu_arrow: bool,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub(crate) fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            tone: Tone::Blue,
            style: ButtonStyle::Solid,
            size: ButtonSize::Medium,
            disabled: false,
            loading: false,
            min_width: None,
            menu_arrow: false,
            on_click: None,
        }
    }

    pub(crate) fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    pub(crate) fn soft(mut self) -> Self {
        self.style = ButtonStyle::Soft;
        self
    }

    pub(crate) fn ghost(mut self) -> Self {
        self.style = ButtonStyle::Ghost;
        self
    }

    pub(crate) fn small(mut self) -> Self {
        self.size = ButtonSize::Small;
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Spins in place of the label, and takes no clicks, while its action runs.
    pub(crate) fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub(crate) fn min_width(mut self, width: Pixels) -> Self {
        self.min_width = Some(width);
        self
    }

    /// A small arrow after the label: the button opens a menu.
    pub(crate) fn menu_arrow(mut self) -> Self {
        self.menu_arrow = true;
        self
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let inert = self.disabled || self.loading;
        let tone = self.tone;
        let (background, hover, color) = match self.style {
            ButtonStyle::Solid => (Some(tone.solid()), tone.solid_hover(), tone.on_solid()),
            ButtonStyle::Soft => (Some(tone.soft()), tone.soft_hover(), tone.text()),
            ButtonStyle::Ghost => (None, tone.soft(), tone.text()),
        };
        let (height, padding, text_size) = match self.size {
            ButtonSize::Small => (px(24.), px(8.), theme::TEXT_XS),
            ButtonSize::Medium => (px(32.), px(12.), theme::TEXT_SM),
        };
        let ring = keyboard_in_use(cx);
        let spinner_size = if self.size == ButtonSize::Small {
            px(12.)
        } else {
            px(14.)
        };

        div()
            .id(self.id)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap_1()
            .h(height)
            .px(padding)
            .rounded(theme::RADIUS)
            .text_size(text_size)
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .whitespace_nowrap()
            .border_1()
            .border_color(gpui::transparent_black())
            .when_some(self.min_width, |this, width| this.min_w(width))
            .when_some(background, |this, background| this.bg(background))
            .when(inert, |this| this.opacity(0.55).cursor_default())
            .when(!inert, |this| {
                this.cursor_pointer()
                    .focusable()
                    .tab_index(0)
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.opacity(0.85))
                    .when(ring, |this| {
                        this.focus(|style| style.border_color(theme::text()))
                    })
                    .when_some(self.on_click, |this, handler| {
                        this.on_click(move |event, window, cx| {
                            cx.stop_propagation();
                            handler(event, window, cx);
                        })
                    })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(self.loading, |this| this.opacity(0.))
                    .child(self.label)
                    .when(self.menu_arrow, |this| {
                        this.child(
                            svg()
                                .path(assets::CHEVRON_DOWN)
                                .size(px(12.))
                                .text_color(color),
                        )
                    }),
            )
            .when(self.loading, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Spinner::new(spinner_size).color(color)),
                )
            })
    }
}

/// How often a spinner turns one step. The target desktops are virtual and
/// often draw without a graphics card, where every frame is rendered on the
/// processor and sent over the network; ten steps a second read as motion and
/// cost a sixth of a smooth animation.
const SPINNER_STEP: Duration = Duration::from_millis(100);
const SPINNER_STEPS: u32 = 8;

/// Redraws the window once a step for as long as some spinner is on screen.
#[derive(Default)]
struct SpinnerClock {
    started: Option<Instant>,
    ticking: Option<Task<()>>,
    /// A spinner was drawn since the last step.
    wanted: bool,
}

impl Global for SpinnerClock {}

impl SpinnerClock {
    /// The current step, and a promise to redraw when it changes.
    fn step(cx: &mut App) -> u32 {
        let clock = cx.default_global::<Self>();
        clock.wanted = true;
        let started = *clock.started.get_or_insert_with(Instant::now);
        if clock.ticking.is_none() {
            let ticking = cx.spawn(async move |cx| loop {
                cx.background_executor().timer(SPINNER_STEP).await;
                let keep_going = cx.update(|cx| {
                    let clock = cx.default_global::<Self>();
                    if std::mem::take(&mut clock.wanted) {
                        cx.refresh_windows();
                        true
                    } else {
                        false
                    }
                });
                if !matches!(keep_going, Ok(true)) {
                    // Nothing is spinning. The next spinner starts a new clock.
                    let _ = cx
                        .update(|cx| cx.default_global::<Self>().ticking.take().map(Task::detach));
                    break;
                }
            });
            cx.default_global::<Self>().ticking = Some(ticking);
        }
        let steps = started.elapsed().as_millis() / SPINNER_STEP.as_millis();
        u32::try_from(steps % u128::from(SPINNER_STEPS)).unwrap_or(0)
    }
}

/// A turning arc: the only thing in the window that moves.
#[derive(IntoElement)]
pub(crate) struct Spinner {
    size: Pixels,
    color: gpui::Hsla,
}

impl Spinner {
    pub(crate) fn new(size: Pixels) -> Self {
        Self {
            size,
            color: theme::muted().into(),
        }
    }

    pub(crate) fn color(mut self, color: impl Into<gpui::Hsla>) -> Self {
        self.color = color.into();
        self
    }
}

impl RenderOnce for Spinner {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let turn = std::f32::consts::TAU * SpinnerClock::step(cx) as f32 / SPINNER_STEPS as f32;
        svg()
            .path(assets::SPINNER)
            .size(self.size)
            .flex_none()
            .text_color(self.color)
            .with_transformation(Transformation::rotate(radians(turn)))
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum BadgeStyle {
    Soft,
    Solid,
    Outline,
}

/// A word or two that labels a card: its kind, its state, where it came from.
/// With `on_click` it is a small toggle.
#[derive(IntoElement)]
pub(crate) struct Badge {
    label: SharedString,
    tone: Tone,
    style: BadgeStyle,
    tooltip: Option<SharedString>,
    click: Option<(ElementId, ClickHandler)>,
    disabled: bool,
}

impl Badge {
    pub(crate) fn new(label: impl Into<SharedString>, tone: Tone) -> Self {
        Self {
            label: label.into(),
            tone,
            style: BadgeStyle::Soft,
            tooltip: None,
            click: None,
            disabled: false,
        }
    }

    pub(crate) fn style(mut self, style: BadgeStyle) -> Self {
        self.style = style;
        self
    }

    pub(crate) fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn on_click(
        mut self,
        id: impl Into<ElementId>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.click = Some((id.into(), Box::new(handler)));
        self
    }
}

impl RenderOnce for Badge {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = self.tone;
        let ring = keyboard_in_use(cx);
        let base = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(20.))
            .px(px(6.))
            .rounded(px(4.))
            .text_size(theme::TEXT_XS)
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap()
            .border_1()
            .map(|this| match self.style {
                BadgeStyle::Soft => this
                    .bg(tone.soft())
                    .text_color(tone.text())
                    .border_color(gpui::transparent_black()),
                BadgeStyle::Solid => this
                    .bg(tone.solid())
                    .text_color(tone.on_solid())
                    .border_color(gpui::transparent_black()),
                BadgeStyle::Outline => this.text_color(tone.text()).border_color(tone.line()),
            })
            .child(self.label);
        let tooltip = self.tooltip;
        match self.click {
            Some((id, handler)) => base
                .id(id)
                .when(self.disabled, |this| this.opacity(0.6))
                .when(!self.disabled, |this| {
                    this.cursor_pointer()
                        .focusable()
                        .tab_index(0)
                        .hover(move |style| style.bg(tone.soft_hover()))
                        .when(ring, |this| {
                            this.focus(|style| style.border_color(theme::text()))
                        })
                        .on_click(move |event, window, cx| {
                            cx.stop_propagation();
                            handler(event, window, cx);
                        })
                })
                .when_some(tooltip, |this, text| {
                    this.tooltip(move |_, cx| cx.new(|_| Hint(text.clone())).into())
                })
                .into_any_element(),
            None => match tooltip {
                Some(text) => base
                    .id(ElementId::Name(text.clone()))
                    .tooltip(move |_, cx| cx.new(|_| Hint(text.clone())).into())
                    .into_any_element(),
                None => base.into_any_element(),
            },
        }
    }
}

/// The text that appears when the pointer rests on something.
pub(crate) struct Hint(pub(crate) SharedString);

impl Render for Hint {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(360.))
            .mt_1()
            .px_2()
            .py_1()
            .rounded(theme::RADIUS)
            .bg(gpui::rgb(theme::SURFACE_RAISED))
            .border_1()
            .border_color(gpui::rgba(theme::BORDER_STRONG))
            .text_size(theme::TEXT_XS)
            .text_color(theme::text())
            .child(self.0.clone())
    }
}
