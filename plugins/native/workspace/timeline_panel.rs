use super::*;
use super::timeline_ui::timeline_toolbar;
impl Gallery {
    pub(super) fn timeline_panel(&mut self, panel: gpui::Stateful<gpui::Div>, palette: Palette, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let timeline = self.panel_bounds[EditorPane::Timeline as usize];
        self.timeline_index.update(&self.project, self.autosave_generation, self.active_scene_index);
        let inset = self.timeline_inset();
        let timeline_window_x = timeline.x + TIMELINE_WINDOW_X - inset;
        let pixels_per_frame = self.timeline_zoom;
        let timeline_panel_width = timeline.w;
        let timeline_view_width = (timeline_panel_width - TIMELINE_WINDOW_X).max(1.0);
        let marks: Vec<_> = ruler_marks(self.project.frame_rate_num, self.project.frame_rate_den,
            pixels_per_frame, self.timeline_origin_frame, timeline_view_width + inset)
            .map(|(frame, x, index)| (frame, x - inset, index)).collect();
        let show_map = self.packages.enabled("workspace");
        let project_end_frame = if show_map {
            timeline_map::Map::update(&mut self.timeline_map, &self.project, self.autosave_generation, self.active_scene_index)
        } else {
            export_range::scene_frames(&self.project)
        };
        let (max_origin, timeline_thumb_width) = timeline_scrollbar(timeline_view_width, project_end_frame, pixels_per_frame);
        let timeline_thumb_left = if max_origin > 0. {
            (self.timeline_start() / max_origin).min(1.) as f32 * (timeline_view_width - timeline_thumb_width)
        } else { 0. };
        let scroll_timeline = cx.listener(move |this, event: &gpui::DragMoveEvent<ScrollTimeline>, _, cx| {
            let width = f32::from(event.bounds.size.width);
            let x = f32::from(event.event.position.x - event.bounds.left());
            if show_map && width > 0. {
                timeline_map::Map::navigate(this, x, width, project_end_frame, cx);
            } else if width > timeline_thumb_width {
                let fraction = (x - timeline_thumb_width / 2.) / (width - timeline_thumb_width);
                this.set_timeline_start(f64::from(fraction.clamp(0., 1.)) * max_origin);
                cx.notify();
            }
        });
        // A single selected line can have thousands of mouth poses. Match
        // the visible clips by group instead of expanding every pose ID.
        let primary = self.selected_clip;
        let group = selected_clip_in_project(self).and_then(|(_, clip)| clip.group_id);
        let multiple = (!self.extra_clips.is_empty()).then(|| clip_selection::selected(self));
        let selection = move |clip: &Clip| {
            primary == Some(clip.id) || (group.is_some() && group == clip.group_id)
                || multiple.as_ref().is_some_and(|ids| ids.contains(&clip.id))
        };
        let ruler = timeline_ruler(self.project.current_frame, pixels_per_frame, self.timeline_origin_frame,
            timeline_window_x, inset, self.project.frame_rate_num, self.project.frame_rate_den, &marks, palette, cx);
        let guides = match self.project.grid {
            Some(grid) if grid.enabled => {
                let mut marks = grid.spacing(&self.project).marks(self.timeline_origin_frame, pixels_per_frame, timeline_view_width + inset);
                for (x, _) in &mut marks { *x -= inset; }
                marks
            }
            None if self.timeline_guides => marks.iter()
                .filter(|(_, _, i)| i % 10 == 0).map(|&(_, x, _)| (x, false)).collect(),
            _ => Vec::new(),
        };
        let folded = if self.compact_dialogue || self.auto_portrait {
            self.timeline_index.folded(&self.project, self.selected_clip, self.compact_dialogue)
        } else { Rc::default() };
        let timeline_tracks = gpui::uniform_list("timeline-track-scroll", self.project.tracks.len() - folded.len(),
            cx.processor(move |view, range: std::ops::Range<usize>, _, cx| {
                range.map(|row| {
                    let index = physical_layer(&folded, row);
                    let track = &view.project.tracks[index];
                    timeline_track(
                        track, index, view.active_layer == Some(track.id) || view.extra_layers.contains(&track.id),
                        view.layer_height, view, timeline_view_width, &selection, view.clip_drag.as_ref(), view.project.current_frame,
                        palette, pixels_per_frame, view.timeline_origin_frame, timeline_window_x,
                        &guides,
                        view.open_menu.is_none(), &view.item_colors, &view.waveform_cache,
                        (view.waveform_visibility, view.waveform_hover), &view.thumbnail_cache,
                        view.project.frame_rate_den as f64 / view.project.frame_rate_num as f64, cx,
                    )
                }).collect()
            }))
            .track_scroll(self.timeline_scroll.clone())
            .flex_1().min_h(px(0.));
        panel
                    .when(self.always_show_scene_tabs || !self.project.additional_scenes.is_empty()
                        || self.timeline_index.references,
                        |column| column.child(
                        div()
                            .h(px(28.)).flex_shrink_0()
                            .flex()
                            .items_center()
                            .bg(palette.raised)
                            .border_b_1()
                            .border_color(palette.border)
                            .child(div().id("scene-tab-strip").max_w(px((timeline_panel_width - 28.).max(0.))).min_w(px(0.)).h_full()
                                .flex().items_center().overflow_x_scroll()
                                .children(std::iter::once(self.project.title.as_str())
                                    .chain(self.project.additional_scenes.iter().map(|scene| scene.title.as_str()))
                                    .enumerate().map(|(index, title)| {
                                        let activate: Rc<ButtonAction> = Rc::new(cx.listener(move |view, _, _, cx| {
                                            switch_active_scene(view, index, cx);
                                            cx.notify();
                                        }));
                                        controls::tab_item(("timeline-tab", index), title.to_owned(),
                                            index == self.active_scene_index, palette.theme())
                                            .min_h(px(24.)).h(px(24.)).flex_shrink_0().text_size(px(11.))
                                            .on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
                                                if event.click_count() >= 2 {
                                                    field_editor::open(view, index, window, cx);
                                                } else {
                                                    switch_active_scene(view, index, cx);
                                                    cx.notify();
                                                }
                                            }))
                                            .on_mouse_down(MouseButton::Right, cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                                                view.toggle_menu(EditorMenu::Scene { position: event.position, index }, window, cx);
                                                cx.stop_propagation();
                                            }))
                                            .on_key_down(button_key_handler(activate))
                                    })))
                            .child(icons::button(Icon::AddTab, "シーンを追加", "add-scene-tab", palette,
                                cx.listener(|view, _, _, cx| create_scene(view, cx))))
                    ))
                    .child(timeline_toolbar(self, palette, timeline_view_width, project_end_frame, cx))
                    .child(
                        div()
                            .relative().flex_1().min_h(px(0.)).overflow_hidden()
                            .flex()
                            .flex_col()
                            .bg(palette.surface)
                            .border_b_1()
                            .border_color(palette.border)
                            .child(
                                div()
                                    .h(px(27.)).flex_shrink_0()
                                    .flex()
                                    .bg(palette.raised)
                                    .child(
                                        div()
                                            .w(px(TIMELINE_WINDOW_X - 1.))
                                            .flex_shrink_0()
                                            .h_full()
                                            .border_r_1()
                                            .border_color(palette.border),
                                    )
                                    .child(ruler),
                            )
                            .child(
                                timeline_tracks
                                    .on_drag_move(cx.listener(|view, event: &gpui::DragMoveEvent<u64>, _, cx| {
                                        update_clip_drag(view, event.event.position, event.event.modifiers.shift);
                                        cx.notify();
                                    }))
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                                        if this.clip_drag.is_none() {
                                            select_only(this, None);
                                            cx.notify();
                                        }
                                    }))
                                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                                        if f32::from(event.position.x) < timeline_window_x + inset {
                                            this.toggle_menu(EditorMenu::Track { position: event.position, track_id: None }, window, cx);
                                            return;
                                        }
                                        let scale = this.timeline_zoom;
                                        let frame = this.timeline_origin_frame.saturating_add(
                                            ((f32::from(event.position.x) - timeline_window_x) / scale).round() as u64);
                                        select_only(this, None);
                                        set_playhead(this, frame, cx);
                                        this.toggle_menu(EditorMenu::Timeline { position: event.position, track_id: None, cursor_split_frame: None }, window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .relative()
                                    .ml(px(TIMELINE_WINDOW_X))
                                    .h(px(17.))
                                    .flex_shrink_0()
                                    .bg(palette.theme().color_resource("ScrollBar.Static.Background").unwrap_or(palette.track))
                                    .when(show_map, |bar| bar
                                        .children(self.timeline_map.as_ref().map(|map| map.draw(self.project.current_frame, timeline_view_width, pixels_per_frame)))
                                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                            let x = f32::from(event.position.x) - (timeline_window_x + inset);
                                            timeline_map::Map::navigate(this, x, timeline_view_width, project_end_frame, cx);
                                        })))
                                    .child(
                                        div()
                                            .absolute()
                                            .left(px(timeline_thumb_left))
                                            .top(px(2.))
                                            .w(px(timeline_thumb_width))
                                            .h(px(13.))
                                            .id("timeline-scroll-thumb")
                                            .when(show_map, |thumb| thumb.border_1().border_color(palette.foreground)
                                                .bg(gpui::Rgba { a: 0.12, ..palette.foreground })
                                                .hover(|s| s.bg(gpui::Rgba { a: 0.22, ..palette.foreground })))
                                            .when(!show_map, |thumb| thumb
                                                .bg(palette.theme().color_resource("ScrollBar.Static.Thumb").unwrap_or(palette.raised))
                                                .hover(|s| s.bg(palette.theme().color_resource("ScrollBar.MouseOver.Thumb").unwrap_or(palette.hover)))
                                                .active(|s| s.bg(palette.theme().color_resource("ScrollBar.Pressed.Thumb").unwrap_or(palette.pressed)))),
                                    )
                                    .cursor_col_resize()
                                    .id("timeline-horizontal-scrollbar")
                                    .on_drag(ScrollTimeline, |_, _, _, cx| cx.new(|_| DragPreview))
                                    .on_drag_move(scroll_timeline),
                            )
                            .child(timeline_wheel(cx.weak_entity(), timeline_view_width, project_end_frame)),
                    )
            
    }
}
