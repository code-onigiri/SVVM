use gpui::{App, DispatchPhase, Div, Element, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderOnce, Size, Stateful, Window, canvas, div, point, prelude::*, px};
use std::cell::Cell;

#[derive(Default)]
struct Position {
    offset: Cell<Point<Pixels>>,
    grab: Cell<Option<Point<Pixels>>>,
}

fn bounded(offset: Point<Pixels>, panel: Size<Pixels>, viewport: Size<Pixels>) -> Point<Pixels> {
    let axis = |value: Pixels, size: Pixels, available: Pixels| {
        let limit = ((available - size) * 0.5).floor();
        if limit < px(0.) { limit } else { value.clamp(-limit, limit) }
    };
    point(axis(offset.x, panel.width, viewport.width), axis(offset.y, panel.height, viewport.height))
}

#[derive(IntoElement)]
struct Movable(Stateful<Div>);

pub(super) fn movable(panel: Stateful<Div>) -> impl IntoElement { Movable(panel) }

impl RenderOnce for Movable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // GPUI drops this state when the dialog closes. Nested dialogs get separate IDs.
        let state = window.with_element_namespace("popup-position", |window| {
            window.use_keyed_state(Element::id(&self.0).unwrap(), cx, |_, _| Position::default())
        });
        let offset = state.read(cx).offset.get();
        let title = state.clone();
        self.0.relative().left(offset.x).top(offset.y)
            .child(div().absolute().top_0().left_0().right_0().h(px(24.))
                .cursor(if state.read(cx).grab.get().is_some() { gpui::CursorStyle::ClosedHand } else { gpui::CursorStyle::OpenHand })
                .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                    let position = title.read(cx);
                    if event.click_count == 2 {
                        position.offset.set(Point::default());
                        position.grab.set(None);
                    } else {
                        position.grab.set(Some(event.position - position.offset.get()));
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    window.refresh();
                }))
            .child(canvas(|_, _, _| (), move |bounds, _, window, cx| {
                let position = state.read(cx);
                let limit = bounded(offset, bounds.size, window.viewport_size());
                if limit != offset {
                    position.offset.set(limit);
                    window.on_next_frame(|window, _| window.refresh());
                }
                let drag = state.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture { return; }
                    let position = drag.read(cx);
                    let Some(grab) = position.grab.get() else { return };
                    if event.pressed_button == Some(MouseButton::Left) {
                        position.offset.set(bounded(event.position - grab, bounds.size, window.viewport_size()));
                        cx.stop_propagation();
                    } else {
                        position.grab.set(None);
                    }
                    window.refresh();
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left && state.read(cx).grab.take().is_some() {
                        cx.stop_propagation();
                        window.refresh();
                    }
                });
            }).absolute().inset_0())
    }
}

#[test]
fn popup_stays_reachable_after_resize() {
    let panel = gpui::size(px(400.), px(240.));
    let offset = point(px(300.), px(-200.));
    assert_eq!(bounded(offset, panel, gpui::size(px(800.), px(500.))), point(px(200.), px(-130.)));
    assert_eq!(bounded(offset, panel, gpui::size(px(360.), px(200.))), point(px(-20.), px(-20.)));
}
