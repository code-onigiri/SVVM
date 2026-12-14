//! Small Aero2-styled GPUI controls shared by applications and the gallery example.

use crate::ThemeKind;
use std::{cell::Cell, rc::Rc};

use gpui::{
    Background, Div, ElementId, PathBuilder, Rgba, SharedString, Stateful, canvas, div,
    linear_color_stop, linear_gradient, point, prelude::*, px, rgb, rgba,
};

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: ThemeKind,
) -> Stateful<Div> {
    button_with_state(id, label, theme, ButtonState::default())
}

/// Aero2 button with explicit visual state for menus, toolbars and dialog actions.
///
/// `enabled` only changes presentation and pointer affordance; attach an event handler with
/// [`button`] when the button should activate. The caller remains the source of truth for state.
pub fn button_with_state(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: ThemeKind,
    state: ButtonState,
) -> Stateful<Div> {
    let palette = theme.palette();
    let (background_key, border_key) = if !state.enabled {
        ("Button.Disabled.Background", "Button.Disabled.Border")
    } else if state.selected {
        ("Button.Checked.Background", "Button.Checked.Border")
    } else {
        ("Button.Static.Background", "Button.Static.Border")
    };
    let background = resource_background(theme, background_key, palette.button);
    let border = theme.color_resource(border_key).unwrap_or(palette.border);
    let hover = resource_background(theme, "Button.MouseOver.Background", palette.hover);
    let hover_border = theme
        .color_resource("Button.MouseOver.Border")
        .unwrap_or(palette.border);
    let pressed = resource_background(theme, "Button.Pressed.Background", palette.pressed);
    let pressed_border = theme
        .color_resource("Button.Pressed.Border")
        .unwrap_or(palette.border);
    let disabled_foreground = theme
        .color_resource("Button.Disabled.Foreground")
        .unwrap_or(palette.muted);
    div()
        .id(id)
        .h(px(22.))
        .min_w(px(56.))
        .px(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .bg(background)
        .border_1()
        .border_color(if state.enabled && state.focused {
            palette.foreground
        } else {
            border
        })
        .when(state.enabled && state.focused, |this| this.border_dashed())
        .text_color(if state.enabled {
            palette.foreground
        } else {
            disabled_foreground
        })
        .text_size(px(11.))
        .when(state.enabled, |this| this.cursor_pointer())
        .when(state.enabled && !state.selected, |this| {
            this.hover(move |style| style.bg(hover).border_color(hover_border))
                .active(move |style| style.bg(pressed).border_color(pressed_border))
        })
        .child(label.into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonState {
    pub enabled: bool,
    pub selected: bool,
    pub focused: bool,
}

impl Default for ButtonState {
    fn default() -> Self {
        Self::NORMAL
    }
}

impl ButtonState {
    pub const NORMAL: Self = Self {
        enabled: true,
        selected: false,
        focused: false,
    };
}

pub fn disabled_button(label: impl Into<SharedString>, theme: ThemeKind) -> impl IntoElement {
    let palette = theme.palette();
    let disabled_background = theme
        .color_resource("Button.Disabled.Background")
        .unwrap_or(palette.button);
    let disabled_border = theme
        .color_resource("Button.Disabled.Border")
        .unwrap_or(palette.border);
    let disabled_foreground = theme
        .color_resource("Button.Disabled.Foreground")
        .unwrap_or(palette.muted);
    div()
        .h(px(22.))
        .min_w(px(56.))
        .px(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .bg(disabled_background)
        .border_1()
        .border_color(disabled_border)
        .text_color(disabled_foreground)
        .text_size(px(11.))
        .child(label.into())
}

/// A horizontal toolbar surface. Add actions and separators as children.
pub fn toolbar(theme: ThemeKind) -> Div {
    let palette = theme.palette();
    div()
        .flex()
        .items_center()
        .gap(px(3.))
        .px(px(4.))
        .min_h(px(26.))
        .flex_shrink_0()
        .bg(theme
            .color_resource("ToolBarHorizontalBackground")
            .unwrap_or(palette.raised))
        .text_color(palette.foreground)
}

pub fn toolbar_separator(theme: ThemeKind) -> Div {
    div()
        .w(px(1.))
        .h(px(16.))
        .mx(px(3.))
        .flex_shrink_0()
        .bg(theme
            .color_resource("ToolBarSeparatorFill")
            .unwrap_or(theme.palette().border))
}

/// A flat toolbar action with the host-supplied click handler.
pub fn toolbar_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: ThemeKind,
) -> Stateful<Div> {
    let palette = theme.palette();
    let hover = theme
        .color_resource("ToolBarButtonHover")
        .unwrap_or(palette.hover);
    let hover_border = theme
        .color_resource("ToolBarButtonHoverBorder")
        .unwrap_or(palette.border);
    let pressed = theme
        .color_resource("ToolBarButtonPressed")
        .unwrap_or(palette.pressed);
    let pressed_border = theme
        .color_resource("ToolBarButtonPressedBorder")
        .unwrap_or(palette.border);
    div()
        .id(id)
        .h(px(22.))
        .px(px(5.))
        .flex()
        .items_center()
        .border_1()
        .border_color(rgba(0))
        .focusable()
        .tab_stop(true)
        .focus(move |style| style.border_dashed().border_color(palette.foreground))
        .hover(move |style| style.bg(hover).border_color(hover_border))
        .active(move |style| style.bg(pressed).border_color(pressed_border))
        .cursor_pointer()
        .text_size(px(12.))
        .child(label.into())
}

/// A top-aligned tab header. The host owns tab selection and content.
pub fn tab_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    theme: ThemeKind,
) -> Stateful<Div> {
    let palette = theme.palette();
    let (background_key, border_key) = if selected {
        ("TabItem.Selected.Background", "TabItem.Selected.Border")
    } else {
        ("TabItem.Static.Background", "TabItem.Static.Border")
    };
    let background = resource_background(theme, background_key, palette.surface);
    let border = theme.color_resource(border_key).unwrap_or(palette.border);
    let hover = resource_background(theme, "TabItem.MouseOver.Background", palette.hover);
    let hover_border = theme
        .color_resource("TabItem.MouseOver.Border")
        .unwrap_or(palette.border);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .min_h(px(23.))
        .px(px(6.))
        .border_t_1()
        .border_x_1()
        .border_color(border)
        .bg(background)
        .text_color(palette.foreground)
        .text_size(px(12.))
        .focusable()
        .tab_stop(true)
        .focus(move |style| style.border_dashed().border_color(palette.foreground))
        .when(!selected, |this| {
            this.hover(move |style| style.bg(hover).border_color(hover_border))
                .cursor_pointer()
        })
        .child(label.into())
}

pub fn status_bar(theme: ThemeKind) -> Div {
    let palette = theme.palette();
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(6.))
        .min_h(px(22.))
        .flex_shrink_0()
        .bg(theme
            .color_resource("StatusBar.Background")
            .unwrap_or(palette.surface))
        .text_color(palette.foreground)
        .text_size(px(11.))
}

/// A horizontal determinate progress bar. The fraction is clamped to 0–1.
pub fn progress_bar(fraction: f32, theme: ThemeKind) -> Div {
    let palette = theme.palette();
    let fraction = if fraction.is_nan() {
        0.
    } else {
        fraction.clamp(0., 1.)
    };
    div()
        .w_full()
        .h(px(12.))
        .border_1()
        .border_color(
            theme
                .color_resource("ProgressBar.Border")
                .unwrap_or(palette.border),
        )
        .bg(resource_background(
            theme,
            "ProgressBar.Background",
            palette.input,
        ))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(gpui::relative(fraction))
                .bg(resource_background(
                    theme,
                    "ProgressBar.Progress",
                    palette.selected,
                )),
        )
}

/// A bordered group with an inline legend.
pub fn group_box(
    legend: impl Into<SharedString>,
    content: impl IntoElement,
    theme: ThemeKind,
) -> Div {
    let palette = theme.palette();
    let border = theme
        .color_resource("GroupBox.Static.MiddleBorder")
        .unwrap_or(palette.border);
    div()
        .relative()
        .flex()
        .flex_col()
        .child(
            div()
                .absolute()
                .top(px(9.))
                .left(px(0.))
                .right(px(0.))
                .bottom(px(0.))
                .rounded(px(3.))
                .border_x_1()
                .border_b_1()
                .border_color(border),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(3.))
                .h(px(19.))
                .pl(px(2.))
                .pr(px(2.))
                .text_size(px(12.))
                .text_color(palette.foreground)
                .child(div().w(px(5.)).h(px(1.)).bg(border))
                .child(legend.into())
                .child(div().flex_1().h(px(1.)).bg(border)),
        )
        .child(div().px(px(7.)).pb(px(7.)).child(content))
}

/// A bordered list surface. The host supplies the rows and their selection state.
pub fn list_box(theme: ThemeKind) -> Div {
    let palette = theme.palette();
    div()
        .flex()
        .flex_col()
        .p(px(1.))
        .border_1()
        .border_color(
            theme
                .color_resource("ListBox.Static.Border")
                .unwrap_or(palette.border),
        )
        .bg(resource_background(
            theme,
            "ListBox.Static.Background",
            palette.input,
        ))
        .text_color(palette.foreground)
}

pub fn list_box_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    theme: ThemeKind,
) -> Stateful<Div> {
    let palette = theme.palette();
    let hover = resource_background(theme, "Item.MouseOver.Background", palette.hover);
    let hover_border = theme
        .color_resource("Item.MouseOver.Border")
        .unwrap_or(palette.border);
    let selected_background =
        resource_background(theme, "Item.SelectedActive.Background", palette.selected);
    let selected_border = theme
        .color_resource("Item.SelectedActive.Border")
        .unwrap_or(palette.border);
    div()
        .id(id)
        .flex()
        .items_center()
        .min_h(px(22.))
        .px(px(4.))
        .border_1()
        .border_color(rgba(0))
        .when(!selected, |row| {
            row.hover(move |style| style.bg(hover).border_color(hover_border))
                .active(move |style| style.bg(palette.pressed).border_color(hover_border))
        })
        .when(selected, |row| {
            row.bg(selected_background).border_color(selected_border)
        })
        .focusable()
        .tab_stop(true)
        .focus(move |style| style.border_dashed().border_color(palette.foreground))
        .cursor_pointer()
        .text_size(px(12.))
        .child(label.into())
}

/// Top-level menu strip, following the Aero2 Menu template.
pub fn menu_bar(theme: ThemeKind) -> Div {
    let palette = theme.palette();
    div().flex().items_center().flex_shrink_0().h(px(24.))
        .bg(resource_background(theme, "Menu.Static.Background", palette.window))
        .text_color(theme.color_resource("Menu.Static.Foreground").unwrap_or(palette.foreground))
}

/// Top-level menu label; only available entries participate in keyboard focus.
pub fn menu_header(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: ThemeKind,
    enabled: bool,
    open: bool,
) -> Stateful<Div> {
    menu_cell(id, theme, enabled, open)
        .h_full().px(px(7.)).child(label.into())
}

/// Scrollable menu surface with the Aero2 icon/check gutter.
pub fn menu_popup(theme: ThemeKind) -> Div {
    let palette = theme.palette();
    div().occlude().relative().flex().flex_col().p(px(2.))
        .border_1().border_color(theme.color_resource("Menu.Static.Border").unwrap_or(palette.border))
        .bg(resource_background(theme, "Menu.Static.Background", palette.surface))
        .shadow_sm()
}

pub fn menu_separator(theme: ThemeKind) -> Div {
    div().h(px(1.)).my(px(2.)).ml(px(29.)).flex_shrink_0()
        .bg(theme.color_resource("Menu.Static.Separator").unwrap_or(theme.palette().border))
}

pub fn menu_group_label(label: impl Into<SharedString>, theme: ThemeKind) -> Div {
    div().pl(px(31.)).pr(px(8.)).py(px(3.)).flex_shrink_0()
        .text_size(px(10.)).text_color(theme.palette().muted).child(label.into())
}

/// Left-aligned menu row with an optional check mark in the shared gutter.
pub fn menu_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    theme: ThemeKind,
) -> Stateful<Div> {
    menu_command(id, label, checked, None, true, theme)
}

/// Menu row with an optional trailing accelerator label and explicit enabled state.
pub fn menu_command(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    shortcut: Option<&'static str>,
    enabled: bool,
    theme: ThemeKind,
) -> Stateful<Div> {
    menu_cell(id, theme, enabled, false)
        .h(px(23.)).pr(px(9.)).flex_shrink_0()
        .child(div().flex_shrink_0().w(px(29.)).text_center().child(if checked { "✓" } else { "" }))
        .child(div().flex_1().min_w(px(0.)).truncate().child(label.into()))
        .children(shortcut.map(|key| div().pl(px(12.)).flex_shrink_0().child(key)))
}

fn menu_cell(id: impl Into<ElementId>, theme: ThemeKind, enabled: bool, open: bool) -> Stateful<Div> {
    let palette = theme.palette();
    let background = resource_background(theme, "MenuItem.Highlight.Background", palette.hover);
    let border = theme.color_resource("MenuItem.Highlight.Border").unwrap_or(palette.border);
    let foreground = theme.color_resource(if enabled { "Menu.Static.Foreground" } else { "Menu.Disabled.Foreground" })
        .unwrap_or(if enabled { palette.foreground } else { palette.muted });
    div().id(id).flex().items_center().border_1().border_color(rgba(0))
        .text_color(foreground).text_size(px(11.))
        .when(enabled, |cell| {
            cell.focusable().tab_stop(true).cursor_pointer()
                .focus(move |style| style.bg(background).border_color(border))
                .hover(move |style| style.bg(background).border_color(border))
                .active(move |style| style.bg(background).border_color(border))
        })
        .when(open, |cell| cell.bg(background).border_color(border))
}

/// A grouped docking-title strip. The host may append a spacer and actions.
pub fn pane_header(label: impl Into<SharedString>, theme: ThemeKind) -> Div {
    let palette = theme.palette();
    div()
        .h(px(24.))
        .px(px(6.))
        .flex()
        .items_center()
        .bg(resource_background(
            theme,
            "ContextMenu.Header.Background",
            palette.surface,
        ))
        .text_color(palette.foreground)
        .text_size(px(12.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(label.into())
}

/// A read-only color preview.
pub fn color_swatch(color: Rgba, theme: ThemeKind) -> Div {
    let palette = theme.palette();
    div()
        .size(px(16.))
        .border_1()
        .border_color(palette.border)
        .bg(color)
}

/// The themed body of a GPUI tooltip.
pub fn tool_tip(label: impl Into<SharedString>, theme: ThemeKind) -> Div {
    let palette = theme.palette();
    div()
        .px(px(6.))
        .py(px(4.))
        .border_1()
        .border_color(
            theme
                .color_resource("ToolTip.Border")
                .unwrap_or(palette.border),
        )
        .bg(resource_background(
            theme,
            "ToolTip.Background",
            palette.surface,
        ))
        .text_color(
            theme
                .color_resource("ToolTip.Foreground")
                .unwrap_or(palette.foreground),
        )
        .text_size(px(12.))
        .shadow_sm()
        .child(label.into())
}

fn resource_background(theme: ThemeKind, key: &str, fallback: Rgba) -> Background {
    if let Some((top, bottom)) = theme.linear_gradient_resource(key) {
        linear_gradient(
            180.,
            linear_color_stop(top, 0.),
            linear_color_stop(bottom, 1.),
        )
    } else {
        theme.color_resource(key).unwrap_or(fallback).into()
    }
}

pub fn text_box(value: impl Into<SharedString>, theme: ThemeKind) -> Div {
    let palette = theme.palette();
    let border = theme
        .color_resource("TextBox.Static.Border")
        .unwrap_or(palette.border);
    let hover_border = theme
        .color_resource("TextBox.MouseOver.Border")
        .unwrap_or(border);
    div()
        .h(px(26.))
        .flex_1()
        .px(px(6.))
        .flex()
        .items_center()
        .bg(palette.input)
        .border_1()
        .border_color(border)
        .hover(move |style| style.border_color(hover_border))
        .min_w(px(0.))
        .overflow_hidden()
        .text_color(palette.foreground)
        .text_size(px(13.))
        .child(div().min_w(px(0.)).truncate().child(value.into()))
}

pub fn combo_box(value: impl Into<SharedString>, theme: ThemeKind) -> Stateful<Div> {
    let value = value.into();
    combo_box_impl(
        ElementId::Name(format!("combo-box-{value}").into()),
        value,
        theme,
        true,
        false,
    )
}

/// ComboBox with a caller-provided stable identifier for repeated values.
pub fn combo_box_with_id(
    id: impl Into<ElementId>,
    value: impl Into<SharedString>,
    theme: ThemeKind,
) -> Stateful<Div> {
    combo_box_with_state(id, value, theme, true)
}

/// ComboBox with an explicit stable ID and enabled state.
pub fn combo_box_with_state(
    id: impl Into<ElementId>,
    value: impl Into<SharedString>,
    theme: ThemeKind,
    enabled: bool,
) -> Stateful<Div> {
    combo_box_impl(id.into(), value.into(), theme, enabled, false)
}

/// Aero2 ComboBox display with the WPF disabled surface and glyph colors.
pub fn disabled_combo_box(value: impl Into<SharedString>, theme: ThemeKind) -> Stateful<Div> {
    let value = value.into();
    combo_box_impl(
        ElementId::Name(format!("disabled-combo-box-{value}").into()),
        value,
        theme,
        false,
        false,
    )
}

/// Disabled ComboBox with a caller-provided stable identifier for repeated values.
pub fn disabled_combo_box_with_id(
    id: impl Into<ElementId>,
    value: impl Into<SharedString>,
    theme: ThemeKind,
) -> Stateful<Div> {
    combo_box_with_state(id, value, theme, false)
}

/// ComboBox trigger with the pressed Aero2 appearance while its popup is open.
pub fn combo_box_trigger(
    id: impl Into<ElementId>,
    value: impl Into<SharedString>,
    theme: ThemeKind,
    expanded: bool,
) -> Stateful<Div> {
    combo_box_impl(id.into(), value.into(), theme, true, expanded)
}

/// Surface for a ComboBox options list. The caller supplies placement and dismissal.
pub fn combo_box_popup(theme: ThemeKind) -> Div {
    let palette = theme.palette();
    div()
        .flex()
        .flex_col()
        .occlude()
        .border_1()
        .border_color(
            theme
                .color_resource("ListBox.Static.Border")
                .unwrap_or(palette.border),
        )
        .bg(theme
            .color_resource("ListBox.Static.Background")
            .unwrap_or(palette.input))
        .text_color(palette.foreground)
        .shadow_sm()
}

/// A ComboBox option. The caller supplies the selection handler.
pub fn combo_box_option(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    highlighted: bool,
    theme: ThemeKind,
) -> Stateful<Div> {
    let palette = theme.palette();
    let selected = resource_background(
        theme,
        "ComboBoxItem.ItemsviewSelected.Background",
        palette.selected,
    );
    let selected_border = theme
        .color_resource("ComboBoxItem.ItemsviewSelected.Border")
        .unwrap_or(palette.border);
    let hover = resource_background(
        theme,
        "ComboBoxItem.ItemsviewHover.Background",
        palette.hover,
    );
    let hover_border = theme
        .color_resource("ComboBoxItem.ItemsviewHover.Border")
        .unwrap_or(palette.border);
    div()
        .id(id)
        .h(px(26.))
        .px(px(6.))
        .flex()
        .items_center()
        .border_1()
        .border_color(rgba(0))
        .text_size(px(13.))
        .when(highlighted, |this| {
            this.bg(selected).border_color(selected_border)
        })
        .hover(move |style| style.bg(hover).border_color(hover_border))
        .cursor_pointer()
        .child(label.into())
}

fn combo_box_impl(
    id: ElementId,
    value: SharedString,
    theme: ThemeKind,
    enabled: bool,
    expanded: bool,
) -> Stateful<Div> {
    let palette = theme.palette();
    let static_background = resource_background(theme, "ComboBox.Static.Background", palette.input);
    let hover_background =
        resource_background(theme, "ComboBox.MouseOver.Background", palette.hover);
    let pressed_background =
        resource_background(theme, "ComboBox.Pressed.Background", palette.pressed);
    let static_border = theme
        .color_resource("ComboBox.Static.Border")
        .unwrap_or(palette.border);
    let hover_border = theme
        .color_resource("ComboBox.MouseOver.Border")
        .unwrap_or(palette.border);
    let pressed_border = theme
        .color_resource("ComboBox.Pressed.Border")
        .unwrap_or(palette.border);
    let disabled_background = theme
        .color_resource("ComboBox.Disabled.Background")
        .unwrap_or(palette.input);
    let disabled_border = theme
        .color_resource("ComboBox.Disabled.Border")
        .unwrap_or(palette.border);
    let static_glyph = theme
        .color_resource("ComboBox.Static.Glyph")
        .unwrap_or(palette.muted);
    let hover_glyph = theme
        .color_resource("ComboBox.MouseOver.Glyph")
        .unwrap_or(palette.foreground);
    let pressed_glyph = theme
        .color_resource("ComboBox.Pressed.Glyph")
        .unwrap_or(palette.foreground);
    let disabled_glyph = theme
        .color_resource("ComboBox.Disabled.Glyph")
        .unwrap_or(palette.muted);
    div()
        .id(id.clone())
        .h(px(26.))
        .min_w(px(128.))
        .pl(px(6.))
        .pr(px(5.))
        .flex()
        .items_center()
        .bg(if !enabled {
            disabled_background.into()
        } else if expanded {
            pressed_background
        } else {
            static_background
        })
        .border_1()
        .border_color(if !enabled {
            disabled_border
        } else if expanded {
            pressed_border
        } else {
            static_border
        })
        .text_color(if enabled {
            palette.foreground
        } else {
            palette.muted
        })
        .text_size(px(13.))
        .child(value)
        .child(div().flex_1())
        .child(
            div()
                .id((id, "arrow"))
                .w(px(18.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000000))
                .text_size(px(9.))
                .text_color(if !enabled {
                    disabled_glyph
                } else if expanded {
                    pressed_glyph
                } else {
                    static_glyph
                })
                .when(enabled, |this| {
                    this.hover(move |style| style.text_color(hover_glyph))
                        .active(move |style| style.text_color(pressed_glyph))
                })
                .child(glyph_path(5.34, 4.45, &COMBO_CHEVRON, None)),
        )
        .when(enabled, |this| {
            this.focusable()
                .tab_stop(true)
                .focus(|style| style.border_dashed().border_color(palette.foreground))
                .when(!expanded, |this| {
                    this.hover(move |style| style.bg(hover_background).border_color(hover_border))
                })
                .active(move |style| style.bg(pressed_background).border_color(pressed_border))
                .cursor_pointer()
        })
}

/// Distance from each end of the slider to the center of the thumb at its limit.
pub const SLIDER_THUMB_INSET: f32 = 5.5;

/// Maps a pointer offset to the slider's thumb-center fraction.
pub fn slider_fraction(offset: f32, width: f32) -> f32 {
    let travel = width - 2. * SLIDER_THUMB_INSET;
    if travel <= 0. {
        0.
    } else {
        ((offset - SLIDER_THUMB_INSET) / travel).clamp(0., 1.)
    }
}

#[cfg(test)]
mod slider_fraction_tests {
    use super::{SLIDER_THUMB_INSET, slider_fraction};

    #[test]
    fn maps_thumb_travel_to_fraction() {
        let width = 100.;
        assert_eq!(slider_fraction(SLIDER_THUMB_INSET, width), 0.);
        assert_eq!(slider_fraction(width / 2., width), 0.5);
        assert_eq!(slider_fraction(width - SLIDER_THUMB_INSET, width), 1.);
        assert_eq!(slider_fraction(20., 2. * SLIDER_THUMB_INSET), 0.);
    }
}

pub fn slider(id: impl Into<ElementId>, position: f32, theme: ThemeKind) -> Stateful<Div> {
    let id = id.into();
    let palette = theme.palette();
    let position = position.clamp(0.0, 1.0);
    let thumb_background = theme
        .color_resource("SliderThumb.Static.Background")
        .unwrap_or(palette.button);
    let thumb_border = theme
        .color_resource("SliderThumb.Static.Border")
        .unwrap_or(palette.border);
    let track_border = theme
        .color_resource("SliderThumb.Track.Border")
        .unwrap_or(palette.border);
    let thumb_hover = theme
        .color_resource("SliderThumb.MouseOver.Background")
        .unwrap_or(palette.hover);
    let thumb_hover_border = theme
        .color_resource("SliderThumb.MouseOver.Border")
        .unwrap_or(palette.border);
    let thumb_pressed = theme
        .color_resource("SliderThumb.Pressed.Background")
        .unwrap_or(palette.pressed);
    let thumb_pressed_border = theme
        .color_resource("SliderThumb.Pressed.Border")
        .unwrap_or(palette.border);
    div()
        .id(id.clone())
        .relative()
        .flex_1()
        .h(px(19.))
        .focusable()
        .tab_stop(true)
        .focus(move |style| {
            style
                .border_1()
                .border_dashed()
                .border_color(palette.foreground)
        })
        .cursor_pointer()
        .child(
            div()
                .id((id.clone(), "track"))
                .absolute()
                .left(px(5.))
                .right(px(5.))
                .top(px(7.5))
                .h(px(4.))
                .bg(palette.track)
                .border_1()
                .border_color(track_border),
        )
        .child(
            div()
                .absolute()
                .left(px(SLIDER_THUMB_INSET))
                .right(px(SLIDER_THUMB_INSET))
                .top(px(0.))
                .bottom(px(0.))
                .child(
                    div()
                        .absolute()
                        .left(gpui::relative(position))
                        .ml(px(-SLIDER_THUMB_INSET))
                        .top(px(0.5))
                        .w(px(11.))
                        .h(px(18.))
                        .bg(thumb_background)
                        .border_1()
                        .border_color(thumb_border)
                        .id((id, "thumb"))
                        .hover(move |style| style.bg(thumb_hover).border_color(thumb_hover_border))
                        .active(move |style| {
                            style.bg(thumb_pressed).border_color(thumb_pressed_border)
                        }),
                ),
        )
}

/// A focusable slider that reports seek updates from the pointer or keyboard.
pub fn seek_slider(
    id: impl Into<ElementId>,
    position: f32,
    step: f32,
    theme: ThemeKind,
    on_seek: impl Fn(&f32, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    interactive_slider(id, position, step, theme, false, move |(fraction, _), window, cx| {
        on_seek(fraction, window, cx);
    })
}

/// Reports draft pointer values and then one commit on release; keyboard changes commit immediately.
pub fn edit_slider(
    id: impl Into<ElementId>,
    position: f32,
    step: f32,
    theme: ThemeKind,
    on_edit: impl Fn(&(f32, bool), &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    interactive_slider(id, position, step, theme, true, on_edit)
}

fn interactive_slider(
    id: impl Into<ElementId>,
    position: f32,
    step: f32,
    theme: ThemeKind,
    commit_on_release: bool,
    on_slide: impl Fn(&(f32, bool), &mut gpui::Window, &mut gpui::App) + 'static,
) -> Stateful<Div> {
    let id = id.into();
    let on_slide = Rc::new(on_slide);

    slider(id.clone(), position, theme)
        .on_key_down({
            let on_slide = on_slide.clone();
            move |event: &gpui::KeyDownEvent, window, cx| {
                let fraction = match event.keystroke.key.as_str() {
                    "left" | "down" => position - step,
                    "right" | "up" => position + step,
                    "home" => 0.0,
                    "end" => 1.0,
                    _ => return,
                }.clamp(0.0, 1.0);
                on_slide(&(fraction, true), window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
        })
        .child(canvas(
            move |bounds, window, cx| {
                let dragging = window.use_keyed_state(id, cx, |_, _| Cell::new(None::<f32>));
                (dragging, window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal))
            },
            move |bounds, (dragging, hitbox), window, _| {
                let dragging_on_down = dragging.clone();
                let seek_on_down = on_slide.clone();
                window.on_mouse_event(move |event: &gpui::MouseDownEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble
                        || event.button != gpui::MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    let fraction = slider_fraction(
                        (event.position.x - bounds.origin.x).into(),
                        bounds.size.width.into(),
                    );
                    dragging_on_down.read(cx).set(Some(fraction));
                    seek_on_down(&(fraction, false), window, cx);
                });

                let dragging_on_move = dragging.clone();
                let seek_on_move = on_slide.clone();
                window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, window, cx| {
                    if phase != gpui::DispatchPhase::Bubble { return; }
                    let state = dragging_on_move.read(cx);
                    let Some(last) = state.get() else { return };
                    if event.pressed_button == Some(gpui::MouseButton::Left) {
                        let fraction = slider_fraction(
                            (event.position.x - bounds.origin.x).into(),
                            bounds.size.width.into(),
                        );
                        state.set(Some(fraction));
                        seek_on_move(&(fraction, false), window, cx);
                    } else {
                        state.set(None);
                        if commit_on_release { seek_on_move(&(last, true), window, cx); }
                    }
                });

                let seek_on_up = on_slide.clone();
                window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Bubble && event.button == gpui::MouseButton::Left
                        && dragging.read(cx).take().is_some() && commit_on_release
                    {
                        let fraction = slider_fraction(
                            (event.position.x - bounds.origin.x).into(), bounds.size.width.into());
                        seek_on_up(&(fraction, true), window, cx);
                    }
                });
            },
        ).absolute().size_full())
}

pub fn toggle(label: impl Into<SharedString>, enabled: bool, theme: ThemeKind) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .text_size(px(11.))
        .child(toggle_track(enabled, theme))
        .child(label.into())
}

/// Toggle control with a stable hit target; the caller owns its checked state.
pub fn toggle_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    theme: ThemeKind,
) -> Stateful<Div> {
    let palette = theme.palette();
    let id = id.into();
    div()
        .id(id.clone())
        .flex()
        .items_center()
        .gap(px(5.))
        .text_size(px(11.))
        .cursor_pointer()
        .focusable()
        .tab_stop(true)
        .child(
            toggle_track(enabled, theme)
                .id((id, "toggle-track"))
                .hover(|style| {
                    style.border_color(if palette.is_dark {
                        rgb(0x8b8b8b)
                    } else {
                        rgb(0x7eb4ea)
                    })
                })
                .active(|style| style.bg(palette.pressed)),
        )
        .child(label.into())
}

fn toggle_track(enabled: bool, theme: ThemeKind) -> Div {
    let palette = theme.palette();
    div()
        .w(px(36.))
        .h(px(20.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .when(enabled, |this| this.justify_end())
        .px(px(2.))
        .rounded_full()
        .bg(if enabled {
            palette.selected
        } else {
            palette.track
        })
        .border_1()
        .border_color(palette.border)
        .child(
            div()
                .size(px(14.))
                .rounded_full()
                .bg(palette.button)
                .border_1()
                .border_color(palette.border),
        )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Unchecked,
    Checked,
    Indeterminate,
}

pub fn check_box(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    theme: ThemeKind,
) -> Stateful<Div> {
    check_box_with_state(
        id,
        label,
        if checked {
            CheckState::Checked
        } else {
            CheckState::Unchecked
        },
        true,
        theme,
    )
}

/// Aero2 option mark with checked, indeterminate, hover, pressed and disabled visuals.
///
/// Attach a GPUI click handler to the returned element and pass the new state back on render.
pub fn check_box_with_state(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    state: CheckState,
    enabled: bool,
    theme: ThemeKind,
) -> Stateful<Div> {
    option_mark(id.into(), label.into(), state, enabled, theme, false)
}

/// An Aero2 radio option. The host owns the mutually exclusive selection.
pub fn radio_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    enabled: bool,
    theme: ThemeKind,
) -> Stateful<Div> {
    let state = if selected {
        CheckState::Checked
    } else {
        CheckState::Unchecked
    };
    option_mark(id.into(), label.into(), state, enabled, theme, true)
}

fn option_mark(
    id: ElementId,
    label: SharedString,
    state: CheckState,
    enabled: bool,
    theme: ThemeKind,
    radio: bool,
) -> Stateful<Div> {
    let palette = theme.palette();
    let resource_group = if radio { "RadioButton" } else { "OptionMark" };
    let resource = |key| theme.color_resource(&format!("{resource_group}.{key}"));
    let static_background = resource("Static.Background").unwrap_or(palette.input);
    let static_border = resource("Static.Border").unwrap_or(palette.border);
    let static_glyph = resource("Static.Glyph").unwrap_or(palette.foreground);
    let hover_background = resource("MouseOver.Background").unwrap_or(palette.hover);
    let hover_border = resource("MouseOver.Border").unwrap_or(palette.border);
    let hover_glyph = resource("MouseOver.Glyph").unwrap_or(palette.foreground);
    let pressed_background = resource("Pressed.Background").unwrap_or(palette.pressed);
    let pressed_border = resource("Pressed.Border").unwrap_or(palette.border);
    let pressed_glyph = resource("Pressed.Glyph").unwrap_or(palette.foreground);
    let disabled_background = resource("Disabled.Background").unwrap_or(palette.input);
    let disabled_border = resource("Disabled.Border").unwrap_or(palette.border);
    let disabled_glyph = resource("Disabled.Glyph").unwrap_or(palette.muted);
    let (background, border, glyph) = if !enabled {
        (disabled_background, disabled_border, disabled_glyph)
    } else {
        (static_background, static_border, static_glyph)
    };

    div()
        .id(id.clone())
        .h(px(20.))
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(px(11.))
        .text_color(if enabled {
            palette.foreground
        } else {
            palette.muted
        })
        .when(enabled, |this| {
            this.cursor_pointer().focusable().tab_stop(true)
        })
        .group("check-box")
        .child(
            div()
                .id((id, "option-mark"))
                .size(px(if radio { 12. } else { 13. }))
                .when(radio, |this| this.rounded_full())
                .flex()
                .items_center()
                .justify_center()
                .bg(background)
                .border_1()
                .border_color(border)
                .text_color(glyph)
                .when(enabled, |this| {
                    this.group_hover("check-box", move |style| {
                        style
                            .bg(hover_background)
                            .border_color(hover_border)
                            .text_color(hover_glyph)
                    })
                    .group_active("check-box", move |style| {
                        style
                            .bg(pressed_background)
                            .border_color(pressed_border)
                            .text_color(pressed_glyph)
                    })
                })
                .when(state == CheckState::Checked, |this| {
                    if radio {
                        this.child(
                            canvas(
                                |_, _, _| (),
                                |bounds, (), window, _| {
                                    window.paint_quad(
                                        gpui::fill(bounds, window.text_style().color)
                                            .corner_radii(px(3.)),
                                    );
                                },
                            )
                            .size(px(6.)),
                        )
                    } else {
                        this.child(glyph_path(10., 9.1, &CHECK_MARK, None))
                    }
                })
                .when(state == CheckState::Indeterminate, |this| {
                    this.child(glyph_path(7., 7., &MIXED_MARK, None))
                }),
        )
        .child(label)
}

/// Clickable DynamicAero2 expander header. The application owns `expanded` state and content.
pub fn expander_header(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    expanded: bool,
    enabled: bool,
    theme: ThemeKind,
) -> Stateful<Div> {
    let palette = theme.palette();
    let id = id.into();
    let static_fill = theme
        .color_resource("Expander.Static.Circle.Fill")
        .unwrap_or(palette.surface);
    let static_stroke = theme
        .color_resource("Expander.Static.Circle.Stroke")
        .unwrap_or(palette.border);
    let static_arrow = theme
        .color_resource("Expander.Static.Arrow.Stroke")
        .unwrap_or(palette.foreground);
    let hover_fill = theme
        .color_resource("Expander.MouseOver.Circle.Fill")
        .unwrap_or(palette.hover);
    let hover_stroke = theme
        .color_resource("Expander.MouseOver.Circle.Stroke")
        .unwrap_or(palette.border);
    let hover_arrow = theme
        .color_resource("Expander.MouseOver.Arrow.Stroke")
        .unwrap_or(palette.foreground);
    let pressed_fill = theme
        .color_resource("Expander.Pressed.Circle.Fill")
        .unwrap_or(palette.pressed);
    let pressed_stroke = theme
        .color_resource("Expander.Pressed.Circle.Stroke")
        .unwrap_or(palette.border);
    let pressed_arrow = theme
        .color_resource("Expander.Pressed.Arrow.Stroke")
        .unwrap_or(palette.foreground);
    let disabled_fill = theme
        .color_resource("Expander.Disabled.Circle.Fill")
        .unwrap_or(palette.surface);
    let disabled_stroke = theme
        .color_resource("Expander.Disabled.Circle.Stroke")
        .unwrap_or(palette.border);
    let disabled_arrow = theme
        .color_resource("Expander.Disabled.Arrow.Stroke")
        .unwrap_or(palette.muted);
    let (fill, stroke, arrow) = if enabled {
        (static_fill, static_stroke, static_arrow)
    } else {
        (disabled_fill, disabled_stroke, disabled_arrow)
    };

    div()
        .id(id.clone())
        .h(px(22.))
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(px(11.))
        .text_color(if enabled {
            palette.foreground
        } else {
            palette.muted
        })
        .when(enabled, |this| {
            this.cursor_pointer().focusable().tab_stop(true)
        })
        .group("expander-header")
        .child(
            div()
                .id((id, "expander-indicator"))
                .size(px(19.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(fill)
                .border_1()
                .border_color(stroke)
                .text_color(arrow)
                .text_size(px(10.))
                .when(enabled, |this| {
                    this.group_hover("expander-header", move |style| {
                        style
                            .bg(hover_fill)
                            .border_color(hover_stroke)
                            .text_color(hover_arrow)
                    })
                    .group_active("expander-header", move |style| {
                        style
                            .bg(pressed_fill)
                            .border_color(pressed_stroke)
                            .text_color(pressed_arrow)
                    })
                })
                .child(glyph_path(
                    9.,
                    5.5,
                    if expanded {
                        &EXPANDER_UP
                    } else {
                        &EXPANDER_DOWN
                    },
                    Some(2.),
                )),
        )
        .child(label.into())
}

/// A static group label. Use `expander_header` for collapsible content.
pub fn section_header(label: impl Into<SharedString>, theme: ThemeKind) -> impl IntoElement {
    div()
        .min_h(px(22.))
        .flex()
        .items_center()
        .text_size(px(13.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.palette().foreground)
        .child(label.into())
}

// Coordinates from the pinned Aero2 templates, translated to each glyph's box.
const COMBO_CHEVRON: [(f32, f32); 6] = [
    (0., 1.782),
    (2.667, 4.448),
    (5.333, 1.782),
    (5.333, 0.),
    (2.667, 2.667),
    (0., 0.),
];
const CHECK_MARK: [(f32, f32); 7] = [
    (9.975, 1.223),
    (4.698, 9.098),
    (4.522, 9.098),
    (0., 5.193),
    (1.277, 3.522),
    (4.255, 6.088),
    (8.333, 0.),
];
const MIXED_MARK: [(f32, f32); 4] = [(0., 0.), (7., 0.), (7., 7.), (0., 7.)];
const EXPANDER_UP: [(f32, f32); 3] = [(1., 4.5), (4.5, 1.), (8., 4.5)];
const EXPANDER_DOWN: [(f32, f32); 3] = [(1., 1.), (4.5, 4.5), (8., 1.)];

fn glyph_path(
    width: f32,
    height: f32,
    points: &'static [(f32, f32)],
    stroke_width: Option<f32>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let mut path = match stroke_width {
                Some(width) => PathBuilder::stroke(px(width)),
                None => PathBuilder::fill(),
            };
            let position = |(x, y)| bounds.origin + point(px(x), px(y));
            path.move_to(position(points[0]));
            for &vertex in &points[1..] {
                path.line_to(position(vertex));
            }
            if stroke_width.is_none() {
                path.close();
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, window.text_style().color);
            }
        },
    )
    .w(px(width))
    .h(px(height))
    .flex_shrink_0()
}
