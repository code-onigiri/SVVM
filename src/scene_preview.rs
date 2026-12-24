mod controls;

use crate::{Gallery, Project, audio, export_range, playback_clock, preview_queue, project_for_save};
use gpui::{prelude::*, div, img, px, size, Context, FocusHandle, Timer, WeakEntity, Window, WindowBounds, WindowOptions};
use std::{cell::Cell, rc::Rc, sync::Arc, time::{Instant, Duration}};

#[derive(Clone, Copy)]
enum Action { Play, Stop, Seek(u64), Step(bool), EditPoint(bool), Speed(i8), Zoom(i8), Reload, Repeat, SaveFrame }

struct Preview {
    owner: WeakEntity<Gallery>,
    anchor: Rc<Cell<Option<usize>>>,
    focus: FocusHandle,
    menu_focus: FocusHandle,
    first_action: FocusHandle,
    revision: (u64, u64),
    frame: u64,
    owner_frame: u64,
    end: u64,
    fps: [u32; 2],
    playing: bool,
    speed: u16,
    zoom: Option<f32>,
    pan: gpui::Point<gpui::Pixels>,
    steps: crate::wheel::Steps,
    fit: f32,
    audio: Option<audio::Playback>,
    clock: Option<gpui::Task<()>>,
    audio_task: Option<gpui::Task<()>>,
    queue: preview_queue::PreviewQueue,
    image: Option<Arc<gpui::RenderImage>>,
    error: Option<String>,
    menu_position: Option<gpui::Point<gpui::Pixels>>,
    repeat: bool,
}

pub(super) fn open(view: &mut Gallery, index: usize, cx: &mut Context<Gallery>) {
    let anchor = view.scene_windows.attach(index);
    let owner = cx.weak_entity();
    cx.defer(move |cx| {
        let Some(editor) = owner.upgrade() else { return };
        let options = WindowOptions {
            kind: gpui::WindowKind::Floating,
            window_decorations: Some(gpui::WindowDecorations::Client),
            titlebar: crate::native_titlebar(),
            window_bounds: Some(WindowBounds::centered(size(px(760.), px(486.)), cx)),
            window_min_size: Some(size(px(320.), px(180.))),
            ..Default::default()
        };
        if let Err(error) = cx.open_window(options, move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus);
            cx.new(|cx: &mut Context<Preview>| {
                let speed = editor.read(cx).preview_speed;
                cx.observe(&editor, |this: &mut Preview, _, cx| this.sync(cx)).detach();
                cx.observe_release(&editor, |this: &mut Preview, _, cx| { this.anchor.set(None); cx.notify(); }).detach();
                Preview {
                    owner, anchor, focus, revision: (0, 0), frame: 0, owner_frame: 0, end: 0,
                    fps: [30, 1], playing: false, speed, zoom: None, pan: gpui::Point::default(),
                    steps: Default::default(), fit: 1., audio: None,
                    clock: None, audio_task: None, queue: Default::default(), image: None, error: None,
                    menu_position: None, repeat: false,
                    menu_focus: cx.focus_handle(), first_action: cx.focus_handle().tab_stop(true),
                }
            })
        }) { eprintln!("シーンプレビューを開けません: {error}"); }
    });
}

impl Preview {
    fn sync(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.owner.upgrade() else { return };
        let editor = owner.read(cx);
        let editor_playing = editor.is_playing;
        let Some(index) = self.anchor.get() else { cx.notify(); return };
        let Some(scene) = editor.project.editor_timeline(index, editor.active_scene_index) else { return };
        let revision = (editor.autosave_generation, editor.media_generation);
        let changed = self.revision != revision || !self.queue.has_requested();
        let moved = self.owner_frame != scene.current_frame;
        if !changed && !moved { return; }
        if !self.queue.has_requested() || (moved && !self.playing) { self.frame = scene.current_frame; }
        self.owner_frame = scene.current_frame;
        self.revision = revision;
        if changed {
            self.end = export_range::scene_frames(scene).saturating_sub(1);
            self.fps = [scene.frame_rate_num, scene.frame_rate_den];
            self.frame = self.frame.min(self.end);
            if self.playing { self.restart(cx); }
        }
        if changed || !self.playing { self.request(changed || !editor_playing, cx); }
    }

    fn snapshot(&self, cx: &gpui::App) -> Option<(Project, usize)> {
        let owner = self.owner.upgrade()?;
        let editor = owner.read(cx);
        Some((project_for_save(&editor.project, editor.active_scene_index).into_owned(), self.anchor.get()?))
    }

    fn save_snapshot(&mut self, cx: &mut Context<Self>) {
        let Some((project, scene)) = self.snapshot(cx) else { return };
        let frame = self.frame;
        let prompt = cx.prompt_for_new_path(
            std::path::Path::new("."),
            Some(&format!("frame-{frame}.png")),
        );
        cx.spawn(async move |this, cx| {
            let mut path = match prompt.await {
                Ok(Ok(Some(path))) => path,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |view, cx| { view.error = Some(error.to_string()); cx.notify(); });
                    return;
                }
                _ => return,
            };
            if path.extension().is_none() { path.set_extension("png"); }
            let result = cx.background_executor().spawn(async move {
                crate::scene_render::snapshot(&project, scene, frame, &path, false)
            }).await;
            let _ = this.update(cx, |view, cx| {
                if let Err(error) = result {
                    view.error = Some(error);
                }
                cx.notify();
            });
        }).detach();
    }

    fn request(&mut self, invalidate: bool, cx: &mut Context<Self>) {
        cx.notify();
        if !self.queue.request(invalidate) { return; }
        cx.spawn(async move |this, cx| {
            while let Ok(Some((job, project, scene, frame, playing))) = this.update(cx, |view, cx| {
                let job = view.queue.next()?;
                let (project, scene) = view.snapshot(cx)?;
                Some((job, project, scene, view.frame, view.playing))
            }) {
                let result = cx.background_executor().spawn(async move {
                    preview_queue::render_frame(&project, scene, frame, playing)
                }).await;
                if this.update(cx, |view, cx| {
                    if !view.queue.accepts(job) { return; }
                    match result {
                        Ok(image) => { view.image = Some(image); view.error = None; }
                        Err(error) => { view.image = None; view.error = Some(error); }
                    }
                    cx.notify();
                }).is_err() { break; }
            }
        }).detach();
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        self.clock = None;
        self.audio_task = None;
        self.audio = None;
        if !self.playing { return; }
        let start = self.frame;
        let speed = self.speed;
        let now = Instant::now();
        if let Some(editor) = self.owner.upgrade() {
            let editor = editor.read(cx);
            let volume = editor.preview_volume;
            if !editor.preview_muted && volume > 0 && let Some((project, scene)) = self.snapshot(cx) {
                self.audio_task = Some(cx.spawn(async move |this, cx| {
                    let result = cx.background_executor().spawn(async move {
                        audio::start_scene_playback(&project, scene, start, volume, speed)
                    }).await;
                    let _ = this.update(cx, |view, _| match result {
                        Ok(player) => view.audio = player,
                        Err(error) => eprintln!("Scene preview audio: {error}"),
                    });
                }));
            }
        }
        self.clock = Some(cx.spawn(async move |this, cx| {
            loop {
                Timer::after(Duration::from_millis(16)).await;
                if !this.update(cx, |view, cx| {
                    if let Some(player) = &mut view.audio { player.meter.update(); }
                    let next = playback_clock::frame_at(start, now.elapsed(), view.fps[0], view.fps[1], view.end.saturating_add(1), speed);
                    if next > view.end {
                        if view.repeat {
                            view.frame = 0;
                            view.restart(cx);
                            view.request(false, cx);
                            return false;
                        }
                        view.playing = false;
                        view.audio = None;
                        view.audio_task = None;
                    }
                    if next != view.frame {
                        view.frame = next.min(view.end);
                        view.request(false, cx);
                    }
                    view.playing
                }).unwrap_or(false) { break; }
            }
        }));
    }

    fn run(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Play => {
                self.playing = !self.playing;
                if self.playing && self.frame >= self.end { self.frame = 0; }
            }
            Action::Stop => { self.playing = false; self.frame = 0; }
            Action::Seek(frame) => self.frame = frame.min(self.end),
            Action::Step(forward) => self.frame = self.frame.saturating_add_signed(if forward { 1 } else { -1 }).min(self.end),
            Action::EditPoint(forward) => {
                let Some(owner) = self.owner.upgrade() else { return };
                let editor = owner.read(cx);
                let Some(scene) = self.anchor.get().and_then(|i| editor.project.editor_timeline(i, editor.active_scene_index)) else { return };
                let next = playback_clock::edit_point(scene, self.frame, forward);
                self.frame = if next != self.frame { next.min(self.end) } else if forward { self.end } else { 0 };
            }
            Action::Speed(step) => {
                let rates = playback_clock::PREVIEW_SPEEDS;
                let index = rates.partition_point(|&(speed, _)| speed < self.speed);
                self.speed = if step == 0 { 100 } else { rates[index.saturating_add_signed(step as isize).min(rates.len()-1)].0 };
            }
            Action::Zoom(step) => {
                self.zoom = (step != 0).then(|| (self.zoom.unwrap_or(self.fit) * 1.25f32.powi(step.into())).clamp(self.fit, self.fit.max(8.)));
                if self.zoom.is_none() { self.pan = gpui::Point::default(); }
                cx.notify();
                return;
            }
            Action::Reload => {}
            Action::Repeat => { self.repeat = !self.repeat; cx.notify(); return; }
            Action::SaveFrame => { self.save_snapshot(cx); cx.notify(); return; }
        }
        self.restart(cx);
        self.request(true, cx);
    }
}

impl Render for Preview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((owner, index)) = self.owner.upgrade().zip(self.anchor.get()) else {
            window.remove_window();
            return div();
        };
        crate::track_preview_texture(window, cx, self.image.as_ref());
        if !self.queue.has_requested() { self.sync(cx); }
        let editor = owner.read(cx);
        let palette = editor.theme.palette();
        let scene = editor.project.editor_timeline(index, editor.active_scene_index).unwrap();
        let title = if editor.project.additional_scenes.is_empty() {
            format!("SVVM — {} — プレビュー", editor.project_title())
        } else {
            format!("SVVM — {} — {} — プレビュー", editor.project_title(), editor.project.scene(index).unwrap().title)
        };
        if window.window_title() != title { window.set_window_title(&title); }
        let size = window.viewport_size();
        let (_, _, fit) = crate::preview_canvas(size.width.into(), f32::from(size.height) - 58., scene.width, scene.height, None);
        self.fit = fit;
        let scale = self.zoom.unwrap_or(fit);
        let viewport = gpui::Bounds::new(gpui::point(px(0.), px(24.)), gpui::size(size.width, (size.height - px(58.)).max(px(1.))));
        let dimensions = (scene.width, scene.height);
        let canvas = gpui::size(px(dimensions.0 as f32 * scale), px(dimensions.1 as f32 * scale));
        let pan = crate::clamp_preview_pan(self.pan, crate::preview_pan_limit(canvas, viewport.size));
        div().relative().size_full().flex().flex_col().track_focus(&self.focus).bg(palette.window).text_color(palette.foreground)
            .on_key_down(cx.listener(|view, event: &gpui::KeyDownEvent, window, cx| {
                if view.menu_position.is_some() {
                    match event.keystroke.key.as_str() {
                        "escape" => {
                            view.menu_position = None;
                            window.focus(&view.focus);
                            cx.notify();
                        }
                        "up" | "down" | "tab" => {
                            let previous = window.focused(cx);
                            if event.keystroke.key == "up" || event.keystroke.modifiers.shift {
                                window.focus_prev();
                            } else {
                                window.focus_next();
                            }
                            if !view.menu_focus.contains_focused(window, cx) && let Some(previous) = previous {
                                window.focus(&previous);
                            }
                        }
                        _ => {}
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                } else if let Some(action) = controls::key(event) {
                    view.run(action, cx);
                    cx.stop_propagation();
                }
            }))
            .child(div().flex().items_center().flex_none().h(px(24.)).pl(px(8.)).text_size(px(12.))
                .child(div().flex_1().min_w_0().truncate().child(title)
                    .on_mouse_down(gpui::MouseButton::Left, |event, window, _| {
                        if event.click_count >= 2 { window.zoom_window(); } else { window.start_window_move(); }
                    }))
                .child(crate::titlebar_button(crate::Icon::Minimize, "最小化", "preview-minimize", 28., palette, |_, window, _| window.minimize_window()))
                .child(crate::titlebar_button(crate::Icon::Maximize, "最大化 / 元に戻す", "preview-maximize", 28., palette, |_, window, _| window.zoom_window()))
                .child(crate::titlebar_button(crate::Icon::ClosePane, "閉じる", "preview-close", 32., palette, |_, window, _| window.remove_window())))
            .child(div().flex_1().min_h_0().flex().items_center().justify_center().overflow_hidden().bg(gpui::rgb(0x171717))
                .on_scroll_wheel(cx.listener(move |view, event: &gpui::ScrollWheelEvent, _, cx| {
                    if view.menu_position.is_none()
                        && crate::scroll_preview(event, viewport, dimensions, 8., &mut view.zoom, &mut view.pan) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_mouse_down(gpui::MouseButton::Right, cx.listener(|view, event: &gpui::MouseDownEvent, window, cx| {
                    view.menu_position = Some(event.position);
                    let first = view.first_action.clone();
                    window.on_next_frame(move |window, _| window.focus(&first));
                    cx.notify();
                    cx.stop_propagation();
                }))
                .when_some(self.image.clone(), |d, image| d.child(div().relative().flex_none().left(pan.x).top(pan.y)
                    .child(img(image).flex_none().w(canvas.width).h(canvas.height))))
                .when_some(self.error.clone(), |d, message| d.child(div().text_color(gpui::white()).child(message))))
            .child(controls::bar(self, palette, cx))
            .when_some(self.menu_position, |root, position| root.child(controls::context_menu(self, position, size.height, palette, cx)))
            .child(crate::popup::resize_edges())
    }
}
