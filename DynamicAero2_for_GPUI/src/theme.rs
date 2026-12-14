use gpui::Rgba;
use serde_json::Value;
use std::sync::OnceLock;

static RESOURCES: OnceLock<Value> = OnceLock::new();
static PALETTES: [OnceLock<Palette>; ThemeKind::ALL.len()] =
    [const { OnceLock::new() }; ThemeKind::ALL.len()];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeKind {
    NormalColor,
    Black,
    Dark,
    Light,
}

impl ThemeKind {
    pub const ALL: [Self; 4] = [Self::NormalColor, Self::Black, Self::Dark, Self::Light];

    pub fn next(self) -> Self {
        let index = Self::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::NormalColor => "NormalColor",
            Self::Black => "Black",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    pub fn palette(self) -> Palette {
        *PALETTES[self as usize].get_or_init(|| self.resolve_palette())
    }

    fn resolve_palette(self) -> Palette {
        let theme = self.resources();
        let dark = matches!(self, Self::Black | Self::Dark);
        let foreground = resource(theme, "ForegroundColor").unwrap_or(rgb(if dark {
            0xffffff
        } else {
            0x202020
        }));
        Palette {
            theme: self,
            window: resource(theme, "Color900").unwrap_or(rgb(if dark {
                0x212121
            } else {
                0xf0f0f0
            })),
            surface: resource(theme, "Color850").unwrap_or(rgb(0xffffff)),
            raised: resource(theme, "Color800").unwrap_or(rgb(0xf5f5f5)),
            input: resource(theme, "TextBox.Static.Background").unwrap_or(rgb(0xffffff)),
            foreground,
            muted: resource(theme, "ForegroundSecondaryColor")
                .or_else(|| resource(theme, "Button.Disabled.Foreground"))
                .unwrap_or(rgb(0x777777)),
            border: resource(theme, "Button.Static.Border").unwrap_or(rgb(0xb5b5b5)),
            button: resource(theme, "Button.Static.Background").unwrap_or(rgb(0xdddddd)),
            hover: resource(theme, "Button.MouseOver.Background").unwrap_or(rgb(0xbee6fd)),
            pressed: resource(theme, "Button.Pressed.Background").unwrap_or(rgb(0xc4e5f6)),
            selected: resource(theme, "Button.Checked.Background").unwrap_or(rgb(0xcde8ff)),
            track: resource(theme, "SliderThumb.Track.Background").unwrap_or(rgb(0xe5e5e5)),
            preview: rgb(if dark { 0x050505 } else { 0x252525 }),
            is_dark: dark,
        }
    }

    /// Returns a resolved ARGB/RGB brush resource when it is a supported color value.
    pub fn color_resource(self, key: &str) -> Option<Rgba> {
        resource(self.resources(), key)
    }

    /// True if the upstream dictionary declares this key as an explicit XAML null.
    pub fn is_null_resource(self, key: &str) -> bool {
        self.resources().get(key).is_some_and(Value::is_null)
    }

    fn resources(self) -> &'static Value {
        let themes = RESOURCES.get_or_init(|| {
            serde_json::from_str(include_str!("../assets/themes.json"))
                .expect("generated DynamicAero2 theme resources must be valid JSON")
        });
        &themes[self.name()]
    }

    /// Returns the first and last resolved colors of a pinned linear gradient brush.
    ///
    /// GPUI backgrounds currently expose two-stop linear gradients, so intermediate WPF
    /// stops are intentionally collapsed to the endpoints. Solid brushes return `None`.
    pub fn linear_gradient_resource(self, key: &str) -> Option<(Rgba, Rgba)> {
        gradient(self.resources(), key)
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    theme: ThemeKind,
    pub window: Rgba,
    pub surface: Rgba,
    pub raised: Rgba,
    pub input: Rgba,
    pub foreground: Rgba,
    pub muted: Rgba,
    pub border: Rgba,
    pub button: Rgba,
    pub hover: Rgba,
    pub pressed: Rgba,
    pub selected: Rgba,
    pub track: Rgba,
    pub preview: Rgba,
    pub is_dark: bool,
}

impl Palette {
    /// The Aero2 theme from which these layout colors were resolved.
    pub fn theme(self) -> ThemeKind {
        self.theme
    }
}

const fn rgb(value: u32) -> Rgba {
    Rgba {
        r: ((value >> 16) & 0xff) as f32 / 255.0,
        g: ((value >> 8) & 0xff) as f32 / 255.0,
        b: (value & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

fn resource(theme: &Value, key: &str) -> Option<Rgba> {
    let brush = theme.get(key)?;
    let value = brush.as_str().or_else(|| brush.get("color")?.as_str())?;
    color_with_opacity(value, brush)
}

fn color_with_opacity(value: &str, brush: &Value) -> Option<Rgba> {
    let mut color = parse_color(value)?;
    color.a *= brush.get("opacity").and_then(Value::as_f64).unwrap_or(1.) as f32;
    Some(color)
}

fn gradient(theme: &Value, key: &str) -> Option<(Rgba, Rgba)> {
    let brush = theme.get(key)?;
    let stops = brush.get("stops")?.as_array()?;
    let first = stops.first()?.get("color")?.as_str()?;
    let last = stops.last()?.get("color")?.as_str()?;
    Some((
        color_with_opacity(first, brush)?,
        color_with_opacity(last, brush)?,
    ))
}

fn parse_color(value: &str) -> Option<Rgba> {
    if value == "White" {
        return Some(rgb(0xffffff));
    }
    if value == "Transparent" {
        return Some(Rgba {
            a: 0.,
            ..rgb(0xffffff)
        });
    }
    let hex = value.strip_prefix('#')?;
    let argb = u32::from_str_radix(hex, 16).ok()?;
    if hex.len() == 8 {
        Some(Rgba {
            a: ((argb >> 24) & 0xff) as f32 / 255.0,
            r: ((argb >> 16) & 0xff) as f32 / 255.0,
            g: ((argb >> 8) & 0xff) as f32 / 255.0,
            b: (argb & 0xff) as f32 / 255.0,
        })
    } else if hex.len() == 6 {
        Some(rgb(argb))
    } else {
        None
    }
}

/// Looks up a supported color resource in the selected DynamicAero2 theme.
pub fn color_resource(theme: ThemeKind, key: &str) -> Option<Rgba> {
    theme.color_resource(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_brushes_preserve_color_and_brush_alpha() {
        let theme = ThemeKind::Dark;
        let circle = theme
            .color_resource("Expander.Static.Circle.Stroke")
            .unwrap();
        assert_eq!(circle.a, 0.);
        let selection = theme.color_resource("SelectionColor1").unwrap();
        let highlight = theme
            .color_resource("MenuItem.Highlight.Background")
            .unwrap();
        assert_eq!(
            highlight,
            Rgba {
                a: selection.a * 0.5,
                ..selection
            }
        );
    }

    #[test]
    fn null_resources_are_distinct_from_transparent_and_missing_resources() {
        let theme = ThemeKind::NormalColor;
        let key = "DataGrid.ColumnHeader.Static.Background";
        assert!(theme.is_null_resource(key));
        assert_eq!(theme.color_resource(key), None);
        assert!(!theme.is_null_resource("missing-key"));
        assert!(!ThemeKind::Dark.is_null_resource("Expander.Static.Circle.Fill"));
    }
}
