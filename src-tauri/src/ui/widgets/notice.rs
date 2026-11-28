use crate::ui::theme::{self, Tone};
use gpui::{div, prelude::*, AnyElement, App, Window};

/// A tinted box for something the person should read: an error, where a
/// backup went, that the computer is offline. Text on the left, what can be
/// done about it on the right.
#[derive(IntoElement)]
pub(crate) struct Callout {
    tone: Tone,
    children: Vec<AnyElement>,
    actions: Vec<AnyElement>,
}

impl Callout {
    pub(crate) fn new(tone: Tone) -> Self {
        Self {
            tone,
            children: Vec::new(),
            actions: Vec::new(),
        }
    }

    pub(crate) fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl ParentElement for Callout {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Callout {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .p_3()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(self.tone.wash_line())
            .bg(self.tone.wash())
            .text_color(self.tone.text())
            .text_size(theme::TEXT_SM)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(self.children),
            )
            .when(!self.actions.is_empty(), |this| {
                this.child(div().flex().flex_none().gap_2().children(self.actions))
            })
    }
}
