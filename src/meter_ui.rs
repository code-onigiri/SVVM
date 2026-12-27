use gpui::{div, px, rgb, prelude::*};

use svvm_core::meter::Levels;
use dynamic_aero2_for_gpui::Palette;

const BAR_WIDTH: f32 = 91.;

pub(super) fn render(levels: Levels, palette: Palette) -> impl IntoElement {
    let rows = [
        ("L", levels.rms[0], levels.peak[0], levels.hold[0], None),
        ("R", levels.rms[1], levels.peak[1], levels.hold[1], None),
        (
            "LUFS",
            levels.rms[2],
            levels.peak[2],
            levels.hold[2],
            Some(format_db(levels.peak[2])),
        ),
    ];
    div()
        .w(px(180.))
        .ml(px(10.))
        .flex_none()
        .h(px(19.))
        .flex()
        .flex_col()
        .justify_center()
        .overflow_hidden()
        .children(rows.into_iter().map(|(label, rms, peak, hold, value)| {
            meter_row(label, rms, peak, hold, value, palette)
        }))
}

fn meter_row(
    label: &'static str,
    rms: f32,
    peak: f32,
    hold: f32,
    value: Option<String>,
    palette: Palette,
) -> impl IntoElement {
    let rms_pos = db_position(rms);
    let peak_pos = db_position(peak);
    let hold_pos = db_position(hold);
    let clipped = peak >= 0.0;
    let rms_color = if clipped {
        rgb(0xf04b4b)
    } else {
        rgb(0x59b86c)
    };
    let tick_color = if clipped {
        rgb(0xff5c5c)
    } else {
        palette.foreground
    };

    div()
        .h(px(6.))
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(3.))
        .child(
            div()
                .w(px(27.))
                .flex_shrink_0()
                .text_size(px(8.))
                .line_height(px(6.))
                .text_color(if clipped { rgb(0xff5c5c) } else { palette.foreground })
                .child(label),
        )
        .child(
            div()
                .relative()
                .w(px(BAR_WIDTH))
                .h(px(3.))
                .flex_shrink_0()
                .bg(palette.border)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .h_full()
                        .w(px(BAR_WIDTH * rms_pos))
                        .bg(rms_color),
                )
                .child(
                    div()
                        .absolute()
                        .left(px((BAR_WIDTH * peak_pos).min(BAR_WIDTH - 1.)))
                        .top_0()
                        .w(px(1.))
                        .h_full()
                        .bg(tick_color),
                )
                .child(
                    div()
                        .absolute()
                        .left(px((BAR_WIDTH * hold_pos).min(BAR_WIDTH - 1.)))
                        .top(px(-1.))
                        .w(px(1.))
                        .h(px(5.))
                        .bg(if hold >= 0. { rgb(0xff5c5c) } else { rgb(0xffca55) }),
                ),
        )
        .child(div().w(px(48.)).flex_shrink_0().text_size(px(9.)).line_height(px(6.)).text_color(if clipped {
            rgb(0xff5c5c)
        } else {
            palette.foreground
        }).child(value.unwrap_or_default()))
}

fn db_position(db: f32) -> f32 {
    if db.is_finite() {
        ((db + 60.0) / 60.0).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn format_db(db: f32) -> String {
    if db.is_finite() && db > -60. {
        format!("{db:.1}")
    } else {
        "−∞".into()
    }
}
