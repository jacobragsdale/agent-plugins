//! A one-line text field. gpui supplies keystrokes and the platform's input
//! method; the caret, selection, clipboard, and scrolling are done here.

use crate::ui::assets;
use crate::ui::theme::{self, Tone};
use gpui::{
    actions, div, fill, point, prelude::*, px, size, svg, App, Bounds, ClipboardItem, ContentMask,
    Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, GlobalElementId, InspectorElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ShapedLine, SharedString, Style,
    TextRun, UTF16Selection, UnderlineStyle, Window,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        Left,
        Right,
        WordLeft,
        WordRight,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Paste,
        Cut,
        Copy,
        Submit,
    ]
);

const CONTEXT: &str = "TextInput";
const MASK: &str = "•";

/// The keys a text field answers to. `secondary` is Ctrl, or Command on a Mac.
pub(crate) fn bindings() -> Vec<KeyBinding> {
    let word = if cfg!(target_os = "macos") {
        "alt"
    } else {
        "ctrl"
    };
    let context = Some(CONTEXT);
    vec![
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new(&format!("{word}-backspace"), DeleteWordLeft, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new(&format!("{word}-left"), WordLeft, context),
        KeyBinding::new(&format!("{word}-right"), WordRight, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new(&format!("{word}-shift-left"), SelectWordLeft, context),
        KeyBinding::new(&format!("{word}-shift-right"), SelectWordRight, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("secondary-a", SelectAll, context),
        KeyBinding::new("secondary-v", Paste, context),
        KeyBinding::new("secondary-x", Cut, context),
        KeyBinding::new("secondary-c", Copy, context),
        KeyBinding::new("enter", Submit, context),
    ]
}

pub(crate) enum InputEvent {
    /// The text is different; read it with [`TextInput::text`].
    Changed,
    /// The person pressed Enter.
    Submitted,
}

pub(crate) struct TextInput {
    focus: FocusHandle,
    text: String,
    placeholder: SharedString,
    /// Byte offsets into `text`, always on grapheme boundaries.
    selection: Range<usize>,
    /// The caret is at the start of the selection, not its end.
    reversed: bool,
    /// Text an input method is still composing.
    marked: Option<Range<usize>>,
    masked: bool,
    read_only: bool,
    lowercase: bool,
    max_chars: Option<usize>,
    icon: Option<&'static str>,
    clearable: bool,
    line: Option<ShapedLine>,
    bounds: Option<Bounds<Pixels>>,
    scroll: Pixels,
    selecting: bool,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_index(0).tab_stop(true);
        // The caret shows while the field has the keyboard, and holds still:
        // a blinking one would redraw a virtual desktop twice a second.
        cx.on_focus(&focus, window, |_, _, cx| cx.notify()).detach();
        cx.on_blur(&focus, window, |_, _, cx| cx.notify()).detach();
        Self {
            focus,
            text: String::new(),
            placeholder: SharedString::default(),
            selection: 0..0,
            reversed: false,
            marked: None,
            masked: false,
            read_only: false,
            lowercase: false,
            max_chars: None,
            icon: None,
            clearable: false,
            line: None,
            bounds: None,
            scroll: px(0.),
            selecting: false,
        }
    }

    pub(crate) fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Shows dots instead of the text, for a secret such as an API key.
    pub(crate) fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    /// The text can be selected and copied, not changed.
    pub(crate) fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    pub(crate) fn lowercase(mut self) -> Self {
        self.lowercase = true;
        self
    }

    pub(crate) fn max_chars(mut self, max: usize) -> Self {
        self.max_chars = Some(max);
        self
    }

    /// A search field: a magnifying glass in front, and a cross to clear it.
    pub(crate) fn search(mut self) -> Self {
        self.icon = Some(assets::SEARCH);
        self.clearable = true;
        self
    }

    pub(crate) fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self.selection = self.text.len()..self.text.len();
        self
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the text without saying it changed: the owner already knows.
    pub(crate) fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.selection = self.text.len()..self.text.len();
        self.reversed = false;
        self.marked = None;
        self.scroll = px(0.);
        cx.notify();
    }

    fn caret(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selection = offset..offset;
        self.reversed = false;
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.selection.start = offset;
        } else {
            self.selection.end = offset;
        }
        if self.selection.end < self.selection.start {
            self.reversed = !self.reversed;
            self.selection = self.selection.end..self.selection.start;
        }
        cx.notify();
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.text.len())
    }

    fn previous_word(&self, offset: usize) -> usize {
        self.text
            .unicode_word_indices()
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    fn next_word(&self, offset: usize) -> usize {
        self.text
            .unicode_word_indices()
            .find_map(|(index, word)| (index + word.len() > offset).then_some(index + word.len()))
            .unwrap_or(self.text.len())
    }

    fn word_at(&self, offset: usize) -> Range<usize> {
        self.text
            .unicode_word_indices()
            .map(|(index, word)| index..index + word.len())
            .find(|range| range.start <= offset && offset <= range.end)
            .unwrap_or(offset..offset)
    }

    /// Replaces `range` with `new_text`, as far as the field's limits allow.
    /// Returns the range the new text occupies.
    fn replace(
        &mut self,
        range: Range<usize>,
        new_text: &str,
        cx: &mut Context<Self>,
    ) -> Range<usize> {
        let mut inserted = new_text.replace(['\r', '\n'], " ");
        if self.lowercase {
            inserted = inserted.to_lowercase();
        }
        if let Some(max) = self.max_chars {
            let kept = self.text.chars().count() - self.text[range.clone()].chars().count();
            let room = max.saturating_sub(kept);
            inserted = inserted.chars().take(room).collect();
        }
        self.text.replace_range(range.clone(), &inserted);
        let end = range.start + inserted.len();
        self.selection = end..end;
        self.reversed = false;
        cx.emit(InputEvent::Changed);
        cx.notify();
        range.start..end
    }

    fn delete_selection_or(&mut self, fallback: Range<usize>, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let range = if self.selection.is_empty() {
            fallback
        } else {
            self.selection.clone()
        };
        if !range.is_empty() {
            self.marked = None;
            self.replace(range, "", cx);
        }
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        let caret = self.caret();
        self.delete_selection_or(self.previous_boundary(caret)..caret, cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        let caret = self.caret();
        self.delete_selection_or(caret..self.next_boundary(caret), cx);
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let caret = self.caret();
        self.delete_selection_or(self.previous_word(caret)..caret, cx);
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let target = if self.selection.is_empty() {
            self.previous_boundary(self.caret())
        } else {
            self.selection.start
        };
        self.move_to(target, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let target = if self.selection.is_empty() {
            self.next_boundary(self.caret())
        } else {
            self.selection.end
        };
        self.move_to(target, cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.previous_word(self.caret()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.next_word(self.caret()), cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.caret()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.caret()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_word(self.caret()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_word(self.caret()), cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.text.len(), cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(0, cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.text.len(), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selection = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.marked = None;
            self.replace(self.selection.clone(), text.trim_matches(['\r', '\n']), cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        // A secret is not copied back out of its field.
        if !self.selection.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.text[self.selection.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, window, cx);
        if !self.masked {
            self.delete_selection_or(0..0, cx);
        }
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(InputEvent::Submitted);
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        self.replace(0..self.text.len(), "", cx);
        window.focus(&self.focus);
    }

    /// The text as drawn: itself, or one dot per character when masked.
    fn shown(&self) -> String {
        if self.masked {
            MASK.repeat(self.text.graphemes(true).count())
        } else {
            self.text.clone()
        }
    }

    /// Where an offset into the text falls in the drawn text.
    fn shown_offset(&self, offset: usize) -> usize {
        if self.masked {
            self.text[..offset].graphemes(true).count() * MASK.len()
        } else {
            offset
        }
    }

    /// Where an offset into the drawn text falls in the text.
    fn text_offset(&self, shown: usize) -> usize {
        if self.masked {
            self.text
                .grapheme_indices(true)
                .nth(shown / MASK.len())
                .map_or(self.text.len(), |(index, _)| index)
        } else {
            shown.min(self.text.len())
        }
    }

    fn offset_at(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.bounds.as_ref(), self.line.as_ref()) else {
            return 0;
        };
        if self.text.is_empty() {
            return 0;
        }
        let shown = line.closest_index_for_x(position.x - bounds.left() + self.scroll);
        self.text_offset(shown)
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        let offset = self.offset_at(event.position);
        match event.click_count {
            2 => {
                self.selection = self.word_at(offset);
                self.reversed = false;
                cx.notify();
            }
            count if count > 2 => {
                self.selection = 0..self.text.len();
                self.reversed = false;
                cx.notify();
            }
            _ => {
                self.selecting = true;
                if event.modifiers.shift {
                    self.select_to(offset, cx);
                } else {
                    self.move_to(offset, cx);
                }
            }
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.offset_at(event.position), cx);
        }
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for ch in self.text.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())]
            .encode_utf16()
            .count()
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selection),
            reversed: self.reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked.clone())
            .unwrap_or(self.selection.clone());
        self.marked = None;
        self.replace(range, new_text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .or(self.marked.clone())
            .unwrap_or(self.selection.clone());
        let written = self.replace(range, new_text, cx);
        self.marked = (!written.is_empty()).then(|| written.clone());
        if let Some(selected) = new_selected_range_utf16 {
            let inserted = &self.text[written.clone()];
            let within = |offset: usize| {
                let utf8: usize = inserted
                    .chars()
                    .scan(0, |utf16, ch| {
                        let before = *utf16;
                        *utf16 += ch.len_utf16();
                        Some((before, ch.len_utf8()))
                    })
                    .take_while(|(before, _)| *before < offset)
                    .map(|(_, len)| len)
                    .sum();
                written.start + utf8
            };
            self.selection = within(selected.start)..within(selected.end);
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let x = |offset: usize| {
            bounds.left() + line.x_for_index(self.shown_offset(offset)) - self.scroll
        };
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.offset_to_utf16(self.offset_at(point)))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        div()
            .id("text-input")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .h(px(32.))
            .px_2()
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(if focused {
                Tone::Blue.solid()
            } else {
                Tone::Gray.line()
            })
            .bg(gpui::rgb(theme::FIELD))
            .text_size(theme::TEXT_SM)
            .line_height(px(20.))
            .text_color(theme::text())
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::submit))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .when_some(self.icon, |this, icon| {
                this.child(
                    svg()
                        .path(icon)
                        .size(px(14.))
                        .flex_none()
                        .text_color(theme::muted()),
                )
            })
            .child(div().flex_1().min_w_0().child(Line { input: cx.entity() }))
            .when(self.clearable && !self.text.is_empty(), |this| {
                this.child(
                    div()
                        .id("clear")
                        .flex_none()
                        .cursor_pointer()
                        .rounded(px(4.))
                        .p(px(2.))
                        .hover(|style| style.bg(Tone::Gray.soft_hover()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx)))
                        .child(
                            svg()
                                .path(assets::CLOSE)
                                .size(px(12.))
                                .text_color(theme::muted()),
                        ),
                )
            })
    }
}

/// The line of text inside the field, with its selection and caret.
struct Line {
    input: Entity<TextInput>,
}

struct LinePaint {
    line: ShapedLine,
    scroll: Pixels,
    selection: Option<Bounds<Pixels>>,
    caret: Option<Bounds<Pixels>>,
}

impl IntoElement for Line {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for Line {
    type RequestLayoutState = ();
    type PrepaintState = LinePaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let style = window.text_style();
        let shown = input.shown();
        let (display, color): (SharedString, gpui::Hsla) = if shown.is_empty() {
            (input.placeholder.clone(), theme::muted().into())
        } else {
            (shown.into(), style.color)
        };
        let run = TextRun {
            len: display.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let marked = input
            .marked
            .as_ref()
            .filter(|_| !input.text.is_empty())
            .map(|range| input.shown_offset(range.start)..input.shown_offset(range.end));
        let runs = match marked {
            Some(marked) => vec![
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display, font_size, &runs, None);

        let empty = input.text.is_empty();
        let x = |offset: usize| {
            if empty {
                px(0.)
            } else {
                line.x_for_index(input.shown_offset(offset))
            }
        };
        let caret_x = x(input.caret());
        // Keep the caret in view: scroll just far enough to show it.
        let width = bounds.size.width;
        let mut scroll = input.scroll;
        if empty || line.width <= width {
            scroll = px(0.);
        } else {
            scroll = scroll.min(line.width - width + px(2.));
            if caret_x < scroll {
                scroll = caret_x;
            } else if caret_x > scroll + width - px(2.) {
                scroll = caret_x - width + px(2.);
            }
        }
        let left = bounds.left() - scroll;
        let selection = (!input.selection.is_empty()).then(|| {
            Bounds::from_corners(
                point(left + x(input.selection.start), bounds.top()),
                point(left + x(input.selection.end), bounds.bottom()),
            )
        });
        let caret = (input.selection.is_empty() && !input.read_only).then(|| {
            Bounds::new(
                point(left + caret_x, bounds.top() + px(1.)),
                size(px(1.5), bounds.size.height - px(2.)),
            )
        });
        LinePaint {
            line,
            scroll,
            selection,
            caret,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        paint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.input.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        let focused = focus.is_focused(window);
        let origin = point(bounds.left() - paint.scroll, bounds.top());
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if let Some(selection) = paint.selection.take() {
                window.paint_quad(fill(selection, gpui::rgba(theme::SELECTION)));
            }
            // Painting fails only for a font that vanished mid-frame; the next frame shapes again.
            let _ = paint.line.paint(origin, window.line_height(), window, cx);
            if let Some(caret) = paint.caret.take().filter(|_| focused) {
                window.paint_quad(fill(caret, theme::text()));
            }
        });
        let line = paint.line.clone();
        let scroll = paint.scroll;
        self.input.update(cx, |input, _| {
            input.line = Some(line);
            input.bounds = Some(bounds);
            input.scroll = scroll;
        });
    }
}
