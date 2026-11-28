use super::{Button, Menu, MenuItem};
use crate::ui::theme::Tone;
use gpui::{div, prelude::*, Context, EventEmitter, KeyDownEvent, SharedString, Window};

/// One choice out of a short list, shown as a button that opens the list.
pub(crate) struct Select {
    /// Each choice: the value the owner reads, and the words the person sees.
    options: Vec<(SharedString, SharedString)>,
    selected: usize,
    open: bool,
    small: bool,
}

pub(crate) enum SelectEvent {
    /// The person picked a different choice; read it with [`Select::value`].
    Changed,
}

impl EventEmitter<SelectEvent> for Select {}

impl Select {
    pub(crate) fn new(options: Vec<(SharedString, SharedString)>, value: &str) -> Self {
        let selected = options
            .iter()
            .position(|(option, _)| option == value)
            .unwrap_or(0);
        Self {
            options,
            selected,
            open: false,
            small: false,
        }
    }

    pub(crate) fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub(crate) fn value(&self) -> SharedString {
        self.options
            .get(self.selected)
            .map(|(value, _)| value.clone())
            .unwrap_or_default()
    }

    /// Sets the choice without saying it changed: the owner already knows.
    pub(crate) fn set_value(&mut self, value: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.options.iter().position(|(option, _)| option == value) {
            self.selected = index;
            cx.notify();
        }
    }

    fn pick(&mut self, index: usize, cx: &mut Context<Self>) {
        self.open = false;
        if index != self.selected && index < self.options.len() {
            self.selected = index;
            cx.emit(SelectEvent::Changed);
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let last = self.options.len().saturating_sub(1);
        let next = match event.keystroke.key.as_str() {
            "down" => self.selected.saturating_add(1).min(last),
            "up" => self.selected.saturating_sub(1),
            "escape" if self.open => {
                self.open = false;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        self.pick(next, cx);
    }
}

impl Render for Select {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let label = self
            .options
            .get(self.selected)
            .map(|(_, label)| label.clone())
            .unwrap_or_default();
        let trigger = Button::new("select-trigger", label)
            .soft()
            .tone(Tone::Gray)
            .menu_arrow()
            .on_click(cx.listener(|this, _, _, cx| {
                this.open = !this.open;
                cx.notify();
            }));
        let entity = cx.entity();
        div()
            .relative()
            .flex_none()
            .on_key_down(cx.listener(Self::key_down))
            .child(if self.small { trigger.small() } else { trigger })
            .when(self.open, |this| {
                let items = self
                    .options
                    .iter()
                    .enumerate()
                    .map(|(index, (_, label))| {
                        let entity = entity.clone();
                        MenuItem::new(label.clone(), move |_, cx| {
                            entity.update(cx, |select, cx| select.pick(index, cx));
                        })
                        .checked(index == self.selected)
                    })
                    .collect();
                let entity = entity.clone();
                this.child(div().absolute().top_full().left_0().child(Menu::new(
                    "select-menu",
                    items,
                    move |_, cx| {
                        entity.update(cx, |select, cx| {
                            select.open = false;
                            cx.notify();
                        });
                    },
                )))
            })
    }
}
