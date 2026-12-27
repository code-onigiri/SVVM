use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Guides { Off, Thirds, Safe, Golden }

impl Guides {
    const OPTIONS: [(Self, &'static str); 4] = [
        (Self::Off, "構図ガイド：非表示"),
        (Self::Thirds, "構図ガイド：三分割"),
        (Self::Safe, "構図ガイド：中心・安全枠"),
        (Self::Golden, "構図ガイド：黄金比"),
    ];

    pub(super) fn choices(self, theme: ThemeKind, cx: &Context<Gallery>) -> [gpui::Stateful<gpui::Div>; 4] {
        Self::OPTIONS.map(|(mode, label)| {
            editor_menu_command(label, None, self == mode, true, theme, cx,
                move |view, _, _| view.preview_guides = mode)
        })
    }

    pub(super) fn cycle(self, theme: ThemeKind, cx: &Context<Gallery>) -> gpui::Stateful<gpui::Div> {
        let next = match self {
            Self::Off => Self::Thirds,
            Self::Thirds => Self::Safe,
            Self::Safe => Self::Golden,
            Self::Golden => Self::Off,
        };
        editor_menu_command("構図ガイドを切り替え", None, self != Self::Off, true, theme, cx,
            move |view, _, _| view.preview_guides = next)
    }

    // A pair of perpendicular lines at each fraction. Only the safe frame stops short of the edges.
    fn lines(self, width: f32, height: f32, mut paint: impl FnMut(f32, f32, f32, f32)) {
        let mut cross = |fraction: f32, inset: f32| {
            paint(width * fraction, height * inset, 0., height * (1. - 2. * inset));
            paint(width * inset, height * fraction, width * (1. - 2. * inset), 0.);
        };
        let (fraction, inset) = match self {
            Self::Off => return,
            Self::Thirds => (1. / 3., 0.),
            Self::Safe => {
                cross(0.5, 0.);
                (0.1, 0.1)
            }
            Self::Golden => (0.381_966, 0.),
        };
        cross(fraction, inset);
        cross(1. - fraction, inset);
    }

    pub(super) fn overlay(self) -> impl IntoElement {
        gpui::canvas(|_, _, _| (), move |bounds, _, window, _| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            for (stroke, color) in [(3., rgba(0x00000070)), (1., rgba(0xffffffcc))] {
                self.lines(width, height, |x, y, w, h| {
                    let left = (x - stroke * 0.5).max(0.);
                    let top = (y - stroke * 0.5).max(0.);
                    let right = (x + w + stroke * 0.5).min(width);
                    let bottom = (y + h + stroke * 0.5).min(height);
                    let origin = gpui::point(bounds.left() + px(left), bounds.top() + px(top));
                    window.paint_quad(gpui::fill(gpui::Bounds::new(origin, size(px(right - left), px(bottom - top))), color));
                });
            }
        }).absolute().inset_0()
    }
}

#[test]
fn portrait_safe_frame_insets_each_axis_independently() {
    let mut lines = Vec::new();
    Guides::Safe.lines(100., 300., |x, y, w, h| lines.push((x, y, w, h)));
    assert_eq!(lines, [
        (50., 0., 0., 300.), (0., 150., 100., 0.),
        (10., 30., 0., 240.), (10., 30., 80., 0.),
        (90., 30., 0., 240.), (10., 270., 80., 0.),
    ]);
}
