use gpui::{Div, IntoElement, Window, div, prelude::*};

use crate::{ButtonAction, Gallery, Palette, button_click_handler, button_key_handler, controls};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    FrameImages,
    Subtitles,
    Templates,
    Scenes,
    Recoveries,
}

pub(crate) fn can_convert(view: &Gallery) -> bool {
    ["portrait", "recording", "interchange", "speech"].into_iter().any(|id| view.packages.enabled(id))
}

pub(crate) fn can_import_voice(view: &Gallery, ymmp: bool) -> bool {
    !view.dialogue_busy && view.packages.enabled("text") && view.packages.enabled("speech")
        && view.packages.enabled("dialogue") && (!ymmp || view.packages.enabled("interchange"))
}

pub(crate) fn section<E: IntoElement>(
    title: &'static str,
    expanded: bool,
    content: E,
    palette: Palette,
    action: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    let action: std::rc::Rc<ButtonAction> = std::rc::Rc::new(action);
    div().flex().flex_col().flex_shrink_0()
        .child(controls::expander_header(title, title, expanded, true, palette.theme())
            .focus(|style| style.border_1().border_dashed().border_color(palette.foreground))
            .on_click(button_click_handler(action.clone()))
            .on_key_down(button_key_handler(action)))
        .when(expanded, |group| group.child(content))
}

pub(crate) fn toggle(view: &mut Gallery, section: Section) {
    view.file_menu_section = (view.file_menu_section != Some(section)).then_some(section);
}
