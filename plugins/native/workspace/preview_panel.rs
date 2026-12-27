use super::preview_ui::playback_bar;
use super::*;
impl Gallery {
    pub(super) fn preview_panel(
        &mut self,
        panel: gpui::Stateful<gpui::Div>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (preview_panel_width, preview_height) = self.preview_size();
        let workspace = preview_position::Workspace::visible(self);
        let preview_panel_width = if preview_position::Workspace::graph_open(self) {
            preview_panel_width * (1. - preview_position::Workspace::BOARD_WIDTH)
        } else {
            preview_panel_width
        };
        let preview_height = if workspace { (preview_height - 28.).max(1.) } else { preview_height };
        let (canvas_width, canvas_height, canvas_zoom) = preview_canvas(
            preview_panel_width,
            preview_height,
            self.project.width,
            self.project.height,
            self.preview_zoom,
        );
        let preview_content: gpui::AnyElement = self
            .preview_image
            .as_ref()
            .map(|image| {
                img(image.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain)
                    .into_any_element()
            })
            .unwrap_or_else(|| {
                div()
                    .text_color(rgb(0xe7e7e7))
                    .child(if self.preview_queue.pending() {
                        "Rendering preview…"
                    } else if self.preview_queue.has_requested() {
                        "Preview unavailable"
                    } else {
                        "Preparing preview…"
                    })
                    .into_any_element()
            });
        let pan_limit = preview_pan_limit(
            gpui::size(px(canvas_width), px(canvas_height)),
            gpui::size(px(preview_panel_width), px(preview_height)),
        );
        let pan = clamp_preview_pan(self.preview_pan, pan_limit);
        let can_pan = pan_limit != gpui::Point::default();
        let preview = div()
            .absolute()
            .w(px(canvas_width))
            .h(px(canvas_height))
            .left(px((preview_panel_width - canvas_width) / 2.) + pan.x)
            .top(px((preview_height - canvas_height) / 2.) + pan.y)
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x000000))
            .child(preview_content)
            .when(
                self.preview_guides != guides::Guides::Off
                    && self.preview_image.is_some()
                    && self.packages.enabled("workspace"),
                |canvas| canvas.child(self.preview_guides.overlay()),
            )
            .children(preview_position::Workspace::overlay(self,palette,cx))
            .children(preview_position::handle(
                self,
                [canvas_width, canvas_height],
                canvas_zoom,
                cx,
            ))
            .children(preview_position::viewport(
                self,
                [canvas_width, canvas_height],
                canvas_zoom,
                [preview_panel_width, preview_height],
                pan,
                palette,
                cx,
            ))
            .into_any_element();

        panel
            .when(workspace, |panel|panel.child(preview_position::Workspace::toolbar(self,palette,cx)))
            .child(
                div()
                    .relative()
                    .id("preview-surface")
                    .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                        view.preview_hovered = *hovered;
                        if view.control_points == workspace::ControlPointVisibility::Hover {
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                            view.toggle_menu(
                                EditorMenu::PreviewContext {
                                    position: event.position,
                                },
                                window,
                                cx,
                            );
                            cx.stop_propagation();
                        }),
                    )
                    .when(can_pan, |surface| {
                        surface.on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |view, event: &gpui::MouseDownEvent, _, _| {
                                view.preview_pan = pan;
                                view.preview_pan_drag = Some((event.position, pan_limit));
                            }),
                        )
                    })
                    .h(px(preview_height))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(if palette.is_dark {
                        rgb(0x202020)
                    } else {
                        palette.surface
                    })
                    .child(preview)
                    .children(preview_position::Workspace::canvas(self,palette,cx))
                    .children(preview_position::viewport_toggle(self, palette, cx))
                    .child(preview_zoom_wheel(cx.weak_entity())),
            )
            .child(playback_bar(self, canvas_zoom, palette, cx))
    }
}
