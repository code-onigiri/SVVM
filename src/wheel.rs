use super::{Gallery, TextInput, normalize_number};
use gpui::{
    App, Context, ElementId, Entity, Modifiers, Pixels, Point, ScrollDelta, ScrollWheelEvent,
    TouchPhase, Window, WindowId,
};
use std::time::{Duration, Instant};

// GPUI's Linux backends send three lines for a physical detent. Do not
// round high-resolution wheels or two-finger movement per event.
const LINES: f32 = if cfg!(target_os = "macos") { 1. } else { 3. };
const PIXELS: f32 = 40.;

pub(super) fn pixels(delta: ScrollDelta) -> Option<Point<Pixels>> {
    match delta {
        ScrollDelta::Pixels(point) => Some(point),
        // XInput2 smooth scroll arrives as fractional lines rather than Pixels.
        ScrollDelta::Lines(point)
            if cfg!(target_os = "linux") && (point.x % LINES != 0. || point.y % LINES != 0.) =>
        {
            Some(delta.pixel_delta(gpui::px(PIXELS / LINES)))
        }
        ScrollDelta::Lines(_) => None,
    }
}

pub(super) fn modified(event: &ScrollWheelEvent) -> bool {
    event.control || event.secondary()
}

pub(super) fn zoom(event: &ScrollWheelEvent) -> f32 {
    let delta = event.delta.pixel_delta(gpui::px(PIXELS / LINES));
    let (x, y) = (f32::from(delta.x), f32::from(delta.y));
    (if x.abs() > y.abs() { x } else { y }) / PIXELS
}

#[derive(Default)]
pub(super) struct Steps {
    target: Option<(WindowId, ElementId, Modifiers, bool, Instant)>,
    fraction: f32,
}

impl Steps {
    pub(super) fn take(
        &mut self,
        event: &ScrollWheelEvent,
        id: &ElementId,
        window: WindowId,
    ) -> Option<i32> {
        let precise = pixels(event.delta).is_some();
        // Leave unmodified touchpad scrolling to the containing property list.
        let delta = event.delta.pixel_delta(gpui::px(PIXELS / LINES));
        if (precise && !modified(event)) || (!event.shift && delta.x.abs() > delta.y.abs()) {
            self.target = None;
            return None;
        }
        let ticks = zoom(event);
        let now = Instant::now();
        if matches!(event.touch_phase, TouchPhase::Started)
            || self.fraction * ticks < 0.
            || !self.target.as_ref().is_some_and(|(w, i, m, p, t)| {
                *w == window
                    && i == id
                    && *m == event.modifiers
                    && *p == precise
                    && now.duration_since(*t) < Duration::from_millis(400)
            })
        {
            self.fraction = 0.;
        }
        self.target = Some((window, id.clone(), event.modifiers, precise, now));
        self.fraction += ticks;
        let steps = (self.fraction + self.fraction.signum() * 1e-6).trunc();
        self.fraction -= steps;
        if self.fraction.abs() < 1e-6 || matches!(event.touch_phase, TouchPhase::Ended) {
            self.fraction = 0.;
        }
        Some(steps as i32)
    }
}

fn listen(
    cx: &Context<Gallery>,
    id: impl Into<ElementId>,
    change: impl Fn(&mut Gallery, i32, bool, &mut Window, &mut Context<Gallery>) + 'static,
) -> impl Fn(&ScrollWheelEvent, &mut Window, &mut App) + 'static {
    let id = id.into();
    cx.listener(move |view, event: &ScrollWheelEvent, window, cx| {
        if view.open_menu.is_some() || view.clip_drag.is_some() {
            return;
        }
        let Some(ticks) = view
            .wheel_steps
            .take(event, &id, window.window_handle().window_id())
        else {
            return;
        };
        cx.stop_propagation();
        if ticks != 0 {
            let steps = if event.alt {
                ticks.saturating_mul(10)
            } else {
                ticks
            };
            change(view, steps, event.shift, window, cx);
        }
    })
}

pub(super) fn control(
    cx: &Context<Gallery>,
    id: impl Into<ElementId>,
    change: impl Fn(&mut Gallery, i32, &mut Window, &mut Context<Gallery>) + 'static,
) -> impl Fn(&ScrollWheelEvent, &mut Window, &mut App) + 'static {
    listen(cx, id, move |view, steps, _, window, cx| {
        change(view, steps, window, cx)
    })
}

pub(super) fn number(
    cx: &Context<Gallery>,
    id: impl Into<ElementId>,
    change: impl Fn(&mut Gallery, f32, &mut Window, &mut Context<Gallery>) + 'static,
) -> impl Fn(&ScrollWheelEvent, &mut Window, &mut App) + 'static {
    listen(cx, id, move |view, steps, fine, window, cx| {
        change(view, steps as f32 * if fine { 0.1 } else { 1. }, window, cx)
    })
}

fn adjusted(text: &str, min: f64, max: f64, increment: f64) -> Option<String> {
    let value = if text.trim().is_empty() {
        0.
    } else {
        normalize_number(text).parse::<f64>().ok()?
    };
    if !value.is_finite() {
        return None;
    }
    let next = (value + increment).clamp(min, max);
    if next == value || !next.is_finite() {
        return None;
    }
    let mut result = format!("{next:.10}");
    result.truncate(result.trim_end_matches('0').trim_end_matches('.').len());
    if result == "-0" {
        result.remove(0);
    }
    Some(result)
}

pub(super) fn field(
    cx: &Context<Gallery>,
    input: &Entity<TextInput>,
    min: f64,
    max: f64,
    step: f64,
) -> impl Fn(&ScrollWheelEvent, &mut Window, &mut App) + 'static {
    field_changed(cx, input, min, max, step, |_, _| {})
}

pub(super) fn field_changed(
    cx: &Context<Gallery>,
    input: &Entity<TextInput>,
    min: f64,
    max: f64,
    step: f64,
    changed: impl Fn(&mut Gallery, &mut Context<Gallery>) + 'static,
) -> impl Fn(&ScrollWheelEvent, &mut Window, &mut App) + 'static {
    let input = input.clone();
    listen(
        cx,
        ("numeric", input.entity_id()),
        move |view, steps, fine, _, cx| {
            let field = input.read(cx);
            if field.is_composing() || field.context_menu_open() {
                return;
            }
            let increment = f64::from(steps)
                * if fine && step.fract() != 0. {
                    step / 10.
                } else {
                    step
                };
            if let Some(text) = adjusted(field.text(), min, max, increment) {
                input.update(cx, |field, cx| field.set_text(text, cx));
                changed(view, cx);
                cx.notify();
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px};

    #[test]
    fn numeric_wheel_keeps_precision_and_invalid_drafts() {
        let edit = |text, increment| adjusted(text, -1., 1., increment);
        assert_eq!(edit("－０．３", 0.1).as_deref(), Some("-0.2"));
        assert_eq!(edit("0.2", -0.2).as_deref(), Some("0"));
        assert_eq!(edit("0.99", 0.1).as_deref(), Some("1"));
        assert_eq!(edit("", -0.01).as_deref(), Some("-0.01"));
        for invalid in ["12->20", "abc", "-", "NaN", "inf", "1"] {
            assert_eq!(edit(invalid, 1.), None);
        }
    }

    #[test]
    fn wheel_accumulates_only_on_same_control_and_gesture() {
        let mut steps = Steps::default();
        let window = WindowId::default();
        let a = ElementId::from("size");
        let b = ElementId::from("opacity");
        let mut event = ScrollWheelEvent {
            delta: ScrollDelta::Pixels(point(px(0.), px(20.))),
            ..Default::default()
        };
        assert_eq!(steps.take(&event, &a, window), None);
        #[cfg(target_os = "linux")]
        assert_eq!(
            steps.take(
                &ScrollWheelEvent {
                    delta: ScrollDelta::Lines(point(0., LINES / 2.)),
                    ..event.clone()
                },
                &a,
                window
            ),
            None
        );
        event.modifiers.control = true;
        assert_eq!(steps.take(&event, &a, window), Some(0));
        assert_eq!(steps.take(&event, &b, window), Some(0));
        assert_eq!(steps.take(&event, &b, window), Some(1));
        event.delta = ScrollDelta::Lines(point(0., -LINES * 0.5));
        assert_eq!(steps.take(&event, &b, window), Some(0));
        event.touch_phase = TouchPhase::Started;
        assert_eq!(steps.take(&event, &b, window), Some(0));
        event.touch_phase = TouchPhase::Moved;
        assert_eq!(steps.take(&event, &b, window), Some(-1));
        event.delta = ScrollDelta::Lines(point(2. * LINES, 0.));
        assert_eq!(steps.take(&event, &b, window), None);
        event.modifiers.shift = true;
        assert_eq!(steps.take(&event, &b, window), Some(2));
    }
}
