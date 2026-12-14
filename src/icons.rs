use crate::{ButtonAction, EditorTooltip, Palette, button_click_handler, button_key_handler, controls};
use gpui::{App, AssetSource, Div, Rgba, SharedString, Stateful, Svg, Window, prelude::*, px};
use std::{borrow::Cow, rc::Rc};

pub(crate) struct Assets;

// GPUI caches SVG masks by path and size. Keep them in the executable so the
// standalone release and the development build use exactly the same artwork.
macro_rules! icons {
    ($($name:ident => $body:literal,)+) => {
        #[derive(Clone, Copy)]
        pub(crate) enum Icon { $($name,)+ }

        impl Icon {
            pub(crate) fn view(self, color: Rgba) -> Svg {
                let path = match self { $(Self::$name => concat!("icons/", stringify!($name), ".svg"),)+ };
                gpui::svg().path(path).size(px(16.)).flex_shrink_0().text_color(color)
            }
        }

        impl AssetSource for Assets {
            fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
                let svg = match path {
                    $(concat!("icons/", stringify!($name), ".svg") => concat!(
                        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">"#,
                        $body, "</svg>"),)+
                    _ => return Ok(None),
                };
                Ok(Some(Cow::Borrowed(svg.as_bytes())))
            }

            fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
                Ok([$(concat!("icons/", stringify!($name), ".svg"),)+].into_iter()
                    .filter(|name| name.starts_with(path)).map(SharedString::from).collect())
            }
        }
    };
}

icons! {
    Align => r#"<path d="M7.3 0h1.4v16H7.3zM2 2h12v3H2zm2 5h8v3H4zm-3 5h14v3H1z"/>"#,
    Move => r#"<path d="M8 0l3 3H9v4h4V5l3 3-3 3V9H9v4h2l-3 3-3-3h2V9H3v2L0 8l3-3v2h4V3H5z"/>"#,
    Timer => r#"<g stroke="black" stroke-width="1.5" fill="none"><circle cx="8" cy="9" r="5.7"/><path d="M5.5 1h5M8 1v2m0 2v4l3 1"/></g>"#,
    MoveUp => r#"<path d="M7 15V5L3 9 1.5 7.5 8 1l6.5 6.5L13 9 9 5v10z"/>"#,
    MoveDown => r#"<path d="M7 1v10L3 7 1.5 8.5 8 15l6.5-6.5L13 7l-4 4V1z"/>"#,
    Play => r#"<path d="M4 2.5v11l9-5.5z"/>"#,
    Pause => r#"<path d="M3.5 2.5h3.5v11H3.5zm5.5 0h3.5v11H9z"/>"#,
    Stop => r#"<path d="M3 3h10v10H3z"/>"#,
    Repeat => r#"<path d="M3 5.5A2.5 2.5 0 0 1 5.5 3H11V1l3 3-3 3V5H5.5a.5.5 0 0 0-.5.5V7H3zm10 5A2.5 2.5 0 0 1 10.5 13H5v2l-3-3 3-3v2h5.5a.5.5 0 0 0 .5-.5V9h2z"/>"#,
    ControlPoints => r#"<path fill-rule="evenodd" d="M1 1h5v5H1zm9 9h5v5h-5zM4 8V7h5v5H8V8zM7 2h7v7h-1.5V3.5H7z"/>"#,
    SeekStart => r#"<path fill-rule="evenodd" d="M1 2h2v12H1zM14 2 4 8l10 6z"/>"#,
    SeekEnd => r#"<path fill-rule="evenodd" d="M13 2h2v12h-2zM2 2l10 6-10 6z"/>"#,
    StepBackward => r#"<path fill-rule="evenodd" d="M12 2h2v12h-2zM10 2 1 8l9 6z"/>"#,
    StepForward => r#"<path fill-rule="evenodd" d="M2 2h2v12H2zM6 2l9 6-9 6z"/>"#,
    EditPointBackward => r#"<path fill-rule="evenodd" d="M15 3 8 8l7 5zM8 3 1 8l7 5z"/>"#,
    EditPointForward => r#"<path fill-rule="evenodd" d="M1 3l7 5-7 5zM8 3l7 5-7 5z"/>"#,
    ZoomOut => r#"<circle cx="6.75" cy="6.75" r="4.5" fill="none" stroke="black" stroke-width="1.5"/><path d="M10 9 14.5 13.5 13.5 14.5 9 10zM4.5 6h4.5v1.5H4.5z"/>"#,
    ZoomIn => r#"<circle cx="6.75" cy="6.75" r="4.5" fill="none" stroke="black" stroke-width="1.5"/><path d="M10 9 14.5 13.5 13.5 14.5 9 10zM6 4.5h1.5V6h1.5v1.5H7.5V9H6V7.5H4.5V6H6z"/>"#,
    Fit => r#"<path d="M2 2h4v1.5H3.5V6H2zm8 0h4v4h-1.5V3.5H10zM2 10h1.5v2.5H6V14H2zm10 2.5V10h1.5v4h-4v-1.5z"/>"#,
    Volume => r#"<path d="M2 6h3l4-3v10l-4-3H2zm9.5-.9a4 4 0 0 1 0 5.8l-1-1a2.5 2.5 0 0 0 0-3.8zM12.5 2a7.5 7.5 0 0 1 0 12l-1-1a6 6 0 0 0 0-10z"/>"#,
    Muted => r#"<path d="M2 6h3l4-3v10l-4-3H2zm8.6.3 1.1-1.1 1.4 1.4 1.4-1.4 1.1 1.1-1.4 1.4 1.4 1.4-1.1 1.1-1.4-1.4-1.4 1.4-1.1-1.1L11 8z"/>"#,
    AddVoice => r#"<path fill-rule="evenodd" d="M1 2h14v10H7l-4 3v-3H1zM2.5 3.5v7h11v-7zM4 6h2v2H4zm3 0h2v2H7zm3 0h2v2h-2z"/>"#,
    AddText => r#"<path d="M2 3h12v3h-1V4H9v9h2v1H5v-1h2V4H3v2H2z"/>"#,
    AddVideo => r#"<path d="M2 4h9v8H2zm10 2 3-2v8l-3-2z"/>"#,
    AddAudio => r#"<path fill-rule="evenodd" d="M6 3l8-2v10a2.6 2.1 0 1 1-1.6-2V4L7.6 5.2V12a2.6 2.1 0 1 1-1.6-2z"/>"#,
    AddImage => r#"<path fill-rule="evenodd" d="M2 3h12v10H2zm1 1v6l3-3 2 2 2-3 3 4V4zm8 1.5a1 1 0 1 1 0 2 1 1 0 0 1 0-2"/>"#,
    AddShape => r#"<path fill-rule="evenodd" d="M8 1 15 14H1zm0 3.2L3.4 13h9.2z"/>"#,
    AddPortrait => r#"<path d="M8 1a3 3 0 1 1 0 6 3 3 0 0 1 0-6M2 14a6 6 0 0 1 12 0v1H2z"/>"#,
    AddExpression => r#"<path fill-rule="evenodd" d="M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1m-2 5a1 1 0 1 1 0 2 1 1 0 0 1 0-2m4 0a1 1 0 1 1 0 2 1 1 0 0 1 0-2m-5 4h6a3 3 0 0 1-6 0"/>"#,
    AddFilter => r#"<path fill-rule="evenodd" d="M1 2h14L10 8v5l-4 2V8zm3 1 3.5 4v5.5l1.5-.8V7l3.5-4z"/>"#,
    FrameBuffer => r#"<path fill-rule="evenodd" d="M2 2h12v12H2zm2 2v8h8V4zM5 5h6v6H5z"/>"#,
    GroupControl => r#"<path d="M2 2h5v5H2zm7 0h5v5H9zM2 9h5v5H2zm7 0h5v5H9z"/>"#,
    Transition => r#"<path d="M2 4h5v8H2zm7 0h5v8H9zM7 6l2 2-2 2z"/>"#,
    Scene => r#"<path fill-rule="evenodd" d="M1 3l13-2 .5 3L1.5 6zM1.5 7h13v7h-13zM6 8l4.5 2.5L6 13z"/>"#,
    Guides => r#"<path fill-rule="evenodd" d="M2 1h1.5v14H2zM12.5 1H14v14h-1.5zM7 1h2v3H7zm0 5h2v4H7zm0 6h2v3H7z"/>"#,
    Template => r#"<path fill-rule="evenodd" d="M2 2h12v12H2zm1 1v10h10V3zm1 1h4v3H4zm5 0h3v1H9zm0 2h3v1H9zM4 8h8v1H4zm0 2h8v1H4z"/>"#,
    Undo => r#"<path d="M7 3 2 7l5 4V8c3.5 0 5.5 1 6 5 1-6-1-8-6-8z"/>"#,
    Redo => r#"<path d="m9 3 5 4-5 4V8c-3.5 0-5.5 1-6 5-1-6 1-8 6-8z"/>"#,
    Delete => r#"<path fill-rule="evenodd" d="M5 1h6v2h4v1.5H1V3h4zM3 5.5h10L12 15H4zM6 7v6h1V7zm3 0v6h1V7z"/>"#,
    MoveLeft => r#"<path d="M7 3 2 8l5 5V9h7V7H7z"/>"#,
    MoveRight => r#"<path d="m9 3 5 5-5 5V9H2V7h7z"/>"#,
    Split => r#"<g stroke="black" stroke-width="1.6" fill="none"><circle cx="4" cy="4" r="2.25"/><circle cx="4" cy="12" r="2.25"/><path d="M5.5 5.5 14 14M5.5 10.5 14 2"/></g>"#,
    TrimHead => r#"<path d="M3 2h2v12H3zm3 2h7v8H6zm1 1v6h5V5zM1 7h3v2H1z"/>"#,
    TrimShorter => r#"<path fill-rule="evenodd" d="M1 3h2v10H1zM9 3 4 8l5 5V9h6V7H9z"/>"#,
    TrimLonger => r#"<path fill-rule="evenodd" d="M1 3h2v10H1zM10 3l5 5-5 5V9H5V7h5z"/>"#,
    PanLeft => r#"<path fill-rule="evenodd" d="M1 2h14v2H1zm0 10h14v2H1zM3 8l5-3v2h5v2H8v2z"/>"#,
    PanRight => r#"<path fill-rule="evenodd" d="M1 2h14v2H1zm0 10h14v2H1zM13 8 8 5v2H3v2h5v2z"/>"#,
    SelectLeft => r#"<path fill-rule="evenodd" d="M9 1h1.5v14H9zM1 3h6v4H1zm2 6h4v4H3zM12 4h3v1h-3zm0 6h2v1h-2z"/>"#,
    SelectRight => r#"<path fill-rule="evenodd" d="M5.5 1H7v14H5.5zM9 3h6v4H9zm0 6h4v4H9zM1 4h3v1H1zm1 6h2v1H2z"/>"#,
    SelectAll => r#"<path fill-rule="evenodd" d="M2 2h12v12H2zm1 1v10h10V3zm2 2h6v6H5z"/>"#,
    Slower => r#"<path fill-rule="evenodd" d="M1 8a7 7 0 0 1 14 0h-1.5a5.5 5.5 0 0 0-11 0zM4 5l5 3-1 2zM4 12h8v2H4z"/>"#,
    Faster => r#"<path fill-rule="evenodd" d="M1 8a7 7 0 0 1 14 0h-1.5a5.5 5.5 0 0 0-11 0zM12 5 7 8l1 2zM5 12h2v-2h2v2h2v1.5H9v2H7v-2H5z"/>"#,
    Reload => r#"<path fill-rule="evenodd" d="M14 1v6H8l2.4-2.4a4.5 4.5 0 1 0 2 4.4h2A6.5 6.5 0 1 1 12 3z"/>"#,
    Minimize => r#"<path fill-rule="evenodd" d="M2 11h12v1.5H2z"/>"#,
    Maximize => r#"<path fill-rule="evenodd" d="M2 2h12v12H2zM3.5 4v8.5h9V4z"/>"#,
    Recent => r#"<circle cx="8" cy="8" r="6" stroke="black" stroke-width="1.5" fill="none"/><path d="M7 4h1.5v4l3 1.5-.8 1.4L7 9z"/>"#,
    Zoom => r#"<circle cx="6.5" cy="6.5" r="4.8" stroke="black" stroke-width="1.6" fill="none"/><path d="M9 10.5l1.5-1.5 5 5-1.5 1.5z"/>"#,
    NewFile => r#"<path fill-rule="evenodd" d="M3 1h7l4 4v10H3zm1.5 1.5v11h8v-7H9V2.5zm5.5.6v2h2zM7.25 8h1.5v1.75H10.5v1.5H8.75V13h-1.5v-1.75H5.5v-1.5h1.75z"/>"#,
    OpenFile => r#"<path fill-rule="evenodd" d="M1 3h5l1.5 2H15l-1.5 8H1zm1.5 1.5v7H12l1-5H6.75l-1.5-2z"/>"#,
    Save => r#"<path fill-rule="evenodd" d="M2 1h10l3 3v11H2zm1.5 1.5v11h9V9H4v4H3.5zm2 0v4h5v-4zm0 8h5v1.5h-5z"/>"#,
    SaveAs => r#"<path fill-rule="evenodd" d="M2 1h10l3 3v5h-1.5V4.6l-2.1-2.1H4v11h5V15H2zm3.5 0v4h5v-4zM11 10h1.5v2h2v1.5h-2v2H11v-2H9v-1.5h2z"/>"#,
    Export => r#"<path d="M2 2h6v1.5H3.5v9H12V9h1.5v5H2zm6 0h6v6h-1.5V4.56l-5.97 5.97-1.06-1.06 5.97-5.97H8z"/>"#,
    Copy => r#"<path fill-rule="evenodd" d="M5 1h9v11H5zm1.5 1.5v8h6v-8zM2 4h1.5v9h7V14.5H2z"/>"#,
    Cut => r#"<path d="M5.2 5.8 1.5 2.1l1.06-1.06L6.3 4.8l3.7-3.7a2.25 2.25 0 1 1 1.06 1.06l-3.7 3.7 1.2 1.2-1.06 1.06zM10 9l1.06-1.06 3.44 3.44a2.25 2.25 0 1 1-1.06 1.06zM3 14a2 2 0 1 1 4 0 2 2 0 0 1-4 0m1-11a1 1 0 1 0 2 0 1 1 0 0 0-2 0m6-1a1 1 0 1 0 2 0 1 1 0 0 0-2 0m2.5 11a1 1 0 1 0 2 0 1 1 0 0 0-2 0"/>"#,
    Paste => r#"<path fill-rule="evenodd" d="M5 1h6v2h2v12H3V3h2zm1.5 1.5v1h3v-1zm-2 2v9h7v-9h-1v1h-5v-1z"/>"#,
    Settings => r#"<path fill-rule="evenodd" d="m6.4 1 3.2 0 .5 2a5.5 5.5 0 0 1 1.2.7l1.9-.7 1.6 2.8-1.5 1.3a5.5 5.5 0 0 1 0 1.8l1.5 1.3-1.6 2.8-1.9-.7a5.5 5.5 0 0 1-1.2.7l-.5 2H6.4l-.5-2a5.5 5.5 0 0 1-1.2-.7l-1.9.7-1.6-2.8 1.5-1.3a5.5 5.5 0 0 1 0-1.8L1.2 5.8l1.6-2.8 1.9.7a5.5 5.5 0 0 1 1.2-.7zM8 5.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5"/>"#,
    Keyboard => r#"<path fill-rule="evenodd" d="M1 3h14v10H1zm1.5 1.5v7h11v-7zM3 6h1.5v1H3zm2.5 0H7v1H5.5zM8 6h1.5v1H8zm2.5 0H12v1h-1.5zM3 8h1.5v1H3zm2.5 0H7v1H5.5zm2.5 0h4v1H8zm-5 2h7v1H3z"/>"#,
    Help => r#"<path fill-rule="evenodd" d="M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1m0 1.5a5.5 5.5 0 1 1 0 11 5.5 5.5 0 0 1 0-11"/><path d="M6.3 5.5a1.8 1.8 0 1 1 3.1 1.3c-.9.9-1.4 1.2-1.4 2.7H6.5c0-1.8.5-2.5 1.6-3.5a.7.7 0 1 0-1.2-.5zM6.5 11h1.7v1.7H6.5z"/>"#,
    Info => r#"<path fill-rule="evenodd" d="M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1m0 1.5a5.5 5.5 0 1 1 0 11 5.5 5.5 0 0 1 0-11"/><path d="M7.25 7h1.5v5h-1.5zM7.25 4.5h1.5V6h-1.5z"/>"#,
    Check => r#"<path d="m2 8.5 1.4-1.4 3.1 3.1 6.1-6.1L14 7.4l-7.5 7.5z"/>"#,
    AddTab => r#"<path d="M7 2h2v5h5v2H9v5H7V9H2V7h5z"/>"#,
    ClosePane => r#"<path d="M3 3l10 10M3 13L13 3" stroke="black" stroke-width="2"/>"#,
    DockPane => r#"<path fill-rule="evenodd" d="M1 2h14v12H1zM2.5 3.5v9H10v-9z"/><path d="M3 8l3-3v2h3v2H6v2z"/>"#,
    Visible => r#"<path fill-rule="evenodd" d="M0 8Q8-3 16 8Q8 19 0 8M2 8Q8 0 14 8Q8 16 2 8"/><circle cx="8" cy="8" r="2.8"/>"#,
    Hidden => r#"<path fill="none" stroke="black" stroke-width="1.7" d="M1 6Q8 15 15 6M4 9l-2 3m6-1v3m4-5 2 3"/>"#,
}

pub(crate) fn button(
    icon: Icon, hint: &'static str, id: &'static str, palette: Palette,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let action: Rc<ButtonAction> = Rc::new(on_click);
    let theme = palette.theme();
    controls::button(id, "", theme)
        .w(px(21.)).min_w_0().h(px(20.)).px_0().flex_shrink_0()
        .child(icon.view(palette.foreground))
        .focusable().tab_stop(true)
        .focus(move |style| style.border_dashed().border_color(palette.foreground))
        .tooltip(move |_, app| app.new(|_| EditorTooltip { text: hint.into(), theme }).into())
        .on_click(button_click_handler(action.clone()))
        .on_key_down(button_key_handler(action))
}
