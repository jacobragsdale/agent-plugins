use gpui::{
    fill, point, prelude::*, px, App, Bounds, ElementId, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, LayoutId, ListState, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, ScrollHandle, Style, Window,
};
use std::cell::Cell;
use std::rc::Rc;

/// Something that scrolls up and down: a list, or a box with more in it than fits.
pub(crate) trait Scrolls: Clone + 'static {
    /// How far the content can scroll: its height less the viewport's.
    fn max_offset(&self) -> Pixels;
    /// How far it has scrolled from the top.
    fn offset(&self) -> Pixels;
    fn set_offset(&self, offset: Pixels);
    fn viewport(&self) -> Pixels;
    fn drag_started(&self) {}
    fn drag_ended(&self) {}
}

impl Scrolls for ScrollHandle {
    fn max_offset(&self) -> Pixels {
        ScrollHandle::max_offset(self).height
    }

    fn offset(&self) -> Pixels {
        -ScrollHandle::offset(self).y
    }

    fn set_offset(&self, offset: Pixels) {
        let x = ScrollHandle::offset(self).x;
        ScrollHandle::set_offset(self, point(x, -offset));
    }

    fn viewport(&self) -> Pixels {
        self.bounds().size.height
    }
}

impl Scrolls for ListState {
    fn max_offset(&self) -> Pixels {
        self.max_offset_for_scrollbar().height
    }

    fn offset(&self) -> Pixels {
        -self.scroll_px_offset_for_scrollbar().y
    }

    fn set_offset(&self, offset: Pixels) {
        self.set_offset_from_scrollbar(point(px(0.), -offset));
    }

    fn viewport(&self) -> Pixels {
        self.viewport_bounds().size.height
    }

    fn drag_started(&self) {
        self.scrollbar_drag_started();
    }

    fn drag_ended(&self) {
        self.scrollbar_drag_ended();
    }
}

const MIN_THUMB: Pixels = px(28.);

/// Where a drag began: the pointer's height and the scroll offset then.
#[derive(Clone, Copy)]
struct Drag {
    pointer: Pixels,
    offset: Pixels,
}

/// The bar along the right edge of something that scrolls. It fills the box
/// it is put in, draws nothing when everything fits, and can be dragged or
/// clicked beside to move a page.
pub(crate) struct Scrollbar<S: Scrolls> {
    id: ElementId,
    scrolls: S,
}

impl<S: Scrolls> Scrollbar<S> {
    pub(crate) fn new(id: impl Into<ElementId>, scrolls: S) -> Self {
        Self {
            id: id.into(),
            scrolls,
        }
    }

    fn thumb(&self, track: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        let max = self.scrolls.max_offset();
        let viewport = self.scrolls.viewport();
        if max <= px(0.5) || viewport <= px(0.) || track.size.height <= MIN_THUMB {
            return None;
        }
        let height = (track.size.height * (viewport / (viewport + max))).max(MIN_THUMB);
        let travel = track.size.height - height;
        let fraction = (self.scrolls.offset() / max).clamp(0., 1.);
        Some(Bounds::new(
            point(track.origin.x + px(3.), track.origin.y + travel * fraction),
            gpui::size(track.size.width - px(6.), height),
        ))
    }
}

impl<S: Scrolls> IntoElement for Scrollbar<S> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<S: Scrolls> Element for Scrollbar<S> {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
        style.size.height = gpui::relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        track: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let Some(thumb) = self.thumb(track) else {
            return;
        };
        let Some(id) = id else {
            return;
        };
        let drag = window.with_element_state(id, |state: Option<Rc<Cell<Option<Drag>>>>, _| {
            let state = state.unwrap_or_default();
            (state.clone(), state)
        });
        let active = drag.get().is_some() || hitbox.is_hovered(window);
        let color = if active { 0x777b84cc } else { 0x5a616999 };
        window.paint_quad(fill(thumb, gpui::rgba(color)).corner_radii(px(3.)));

        let max = self.scrolls.max_offset();
        let travel = track.size.height - thumb.size.height;

        window.on_mouse_event({
            let drag = drag.clone();
            let scrolls = self.scrolls.clone();
            let hitbox = hitbox.clone();
            move |event: &MouseDownEvent, phase, window, cx| {
                if !phase.bubble()
                    || event.button != MouseButton::Left
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                cx.stop_propagation();
                if !thumb.contains(&event.position) {
                    // Beside the thumb: one page toward the pointer.
                    let page = scrolls.viewport() * 0.9;
                    let direction = if event.position.y < thumb.origin.y {
                        -1.
                    } else {
                        1.
                    };
                    scrolls.set_offset((scrolls.offset() + page * direction).clamp(px(0.), max));
                    window.refresh();
                    return;
                }
                scrolls.drag_started();
                drag.set(Some(Drag {
                    pointer: event.position.y,
                    offset: scrolls.offset(),
                }));
                window.refresh();
            }
        });
        window.on_mouse_event({
            let drag = drag.clone();
            let scrolls = self.scrolls.clone();
            move |event: &MouseMoveEvent, _, window, cx| {
                let Some(start) = drag.get() else {
                    return;
                };
                if event.pressed_button != Some(MouseButton::Left) {
                    drag.set(None);
                    scrolls.drag_ended();
                    window.refresh();
                    return;
                }
                cx.stop_propagation();
                if travel > px(0.) {
                    let moved = event.position.y - start.pointer;
                    let offset = start.offset + max * (moved / travel);
                    scrolls.set_offset(offset.clamp(px(0.), max));
                    window.refresh();
                }
            }
        });
        window.on_mouse_event({
            let scrolls = self.scrolls.clone();
            move |_: &MouseUpEvent, _, window, _| {
                if drag.take().is_some() {
                    scrolls.drag_ended();
                    window.refresh();
                }
            }
        });
    }
}
