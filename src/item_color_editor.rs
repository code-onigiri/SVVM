use super::{Gallery, file_button};
use crate::document::{Clip, ClipKind, EditCommand, Project, VoiceProfile};
use dynamic_aero2_for_gpui::{Palette, controls, text_input::{TextInput, TextInputEvent}};
use gpui::{App, Context, DispatchPhase, Entity, FocusHandle, Focusable, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Subscription, Window, div, prelude::*, px, rgba};
use std::cell::Cell;

#[derive(Clone, Copy)]
#[repr(usize)]
enum Kind { Video = 0, Audio = 1, Text = 2, Image = 3, Shape = 4, Scene = 5 }

pub(super) type ItemColors = [Option<u32>; 6];

impl Kind {
    fn for_clip(clip: &Clip) -> Self {
        match clip.kind {
            ClipKind::Video if clip.scene_ref.is_some() => Self::Scene,
            ClipKind::Image if clip.shape.is_some() => Self::Shape,
            ClipKind::Video => Self::Video,
            ClipKind::Audio => Self::Audio,
            ClipKind::Text if clip.timer.is_some() => Self::Shape,
            ClipKind::Text => Self::Text,
            ClipKind::Image => Self::Image,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Video => "動画",
            Self::Audio => "音声",
            Self::Text => "テキスト",
            Self::Image => "画像",
            Self::Shape => "図形",
            Self::Scene => "シーン",
        }
    }
}

pub(super) fn character<'a>(project: &'a Project, clip: &'a Clip) -> Option<&'a str> {
    if let Some(portrait) = &clip.portrait { return Some(&portrait.character); }
    if let Some(voice) = &clip.voice { return Some(&voice.character); }
    let group = clip.group_id?;
    if !crate::regenerate::generated_pose(clip) { return None; }
    let mut voices = project.tracks.iter().flat_map(|t| &t.clips)
        .filter(|c| c.group_id == Some(group)).filter_map(|c| c.voice.as_ref());
    let name = &voices.next()?.character;
    (voices.next().is_none() && !name.is_empty()).then_some(name)
}

pub(super) fn custom_color(project: &Project, colors: &ItemColors, clip: &Clip, name: Option<&str>) -> Option<u32> {
    clip.item_color.or_else(|| {
        let name = name?;
        if let Some(profile) = project.voice_characters.get(name) {
            return profile.defaults()?.color;
        }
        let raw = project.characters.as_ref()?.as_array()?.iter().find(|value| value["Name"] == name)?;
        crate::ymmp::parse_argb(&raw["Color"])
    }).or(colors[Kind::for_clip(clip) as usize])
}

fn character_edit(project: &Project, name: &str, color: Option<u32>) -> Option<EditCommand> {
    let profile = project.voice_characters.get(name)?;
    if profile.defaults().and_then(|d| d.color) == color { return None; }
    let mut characters = project.voice_characters.clone();
    let entry = characters.get_mut(name)?;
    if let VoiceProfile::Style(style) = entry {
        *entry = VoiceProfile::Configured { source: Default::default(), style: *style, tuning: Default::default(), portrait: None, defaults: None };
    }
    if let VoiceProfile::Configured { defaults, .. } = entry {
        let values = defaults.get_or_insert_with(Default::default);
        values.color = color;
        if values.is_empty() { *defaults = None; }
    }
    Some(EditCommand::SetVoiceCharacters { characters })
}

#[derive(Clone, Copy)]
pub(super) enum Slot { First, Last, Stop(usize) }

#[derive(Clone, Copy)]
pub(super) enum Target { Item, Effect(usize, Slot), Transition }

pub(super) struct Edit {
    pub(super) focus: FocusHandle,
    kind: Kind,
    character: Option<String>,
    clip_id: u64,
    target: Target,
    input: Entity<TextInput>,
    _subscription: Subscription,
    picker: Picker,
    invalid: bool,
}

impl Edit {
    pub(super) fn is_composing(&self, cx: &App) -> bool {
        self.input.read(cx).is_composing()
    }
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = super::selected_clip_in_project(view) else { return };
    let color = super::item_color(view, clip);
    open_color(view, Target::Item, color, window, cx);
}

pub(super) fn open_color(view: &mut Gallery, target: Target, color: u32, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some((_, clip)) = super::selected_clip_in_project(view) else { return };
    let input = cx.new(|cx| TextInput::new(format!("#{color:08X}"), view.theme, cx));
    let subscription = cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
        TextInputEvent::Submit => apply(view, false, false, window, cx),
        TextInputEvent::Cancel => cancel(view, window, cx),
    });
    window.focus(&input.read(cx).focus_handle(cx));
    let picker = Picker::new(&input, cx);
    let character = if matches!(target, Target::Item) {
        character(&view.project, clip).filter(|name| view.project.voice_characters.contains_key(*name)).map(str::to_owned)
    } else { None };
    view.item_color_edit = Some(Edit { kind: Kind::for_clip(clip), character, clip_id: clip.id, target, focus: cx.focus_handle(), input, _subscription: subscription, picker, invalid: false });
    cx.notify();
}

pub(super) fn cancel(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    view.item_color_edit = None;
    window.focus(&view.focus_handle);
    cx.notify();
}

fn apply(view: &mut Gallery, reset: bool, by_kind: bool, window: &mut Window, cx: &mut Context<Gallery>) {
    let Some(edit) = &mut view.item_color_edit else { return };
    if edit.is_composing(cx) { return; }
    let color = if reset {
        None
    } else {
        let Some(color) = crate::ymmp::parse_argb_hex(edit.input.read(cx).text().trim()) else {
            edit.invalid = true;
            cx.notify();
            return;
        };
        Some(color)
    };
    if by_kind {
        if let Some(name) = &edit.character {
            if let Some(command) = character_edit(&view.project, name, color) {
                match view.history.execute(&mut view.project, command) {
                    Ok(()) => {
                        view.status = "キャラクターの色を変更しました";
                        super::schedule_autosave(view, cx);
                    }
                    Err(error) => super::report_project_error(view, "キャラクターの色を変更できませんでした", error),
                }
            }
        } else {
            view.item_colors[edit.kind as usize] = color;
            super::save_workspace(view);
        }
        return cancel(view, window, cx);
    }
    let command = view.project.tracks.iter().flat_map(|track| &track.clips)
        .find(|clip| clip.id == edit.clip_id)
        .and_then(|clip| match edit.target {
            Target::Item => (clip.item_color != color).then_some(crate::document::EditCommand::SetClipItemColor { clip_id: clip.id, color }),
            Target::Transition => {
                let crate::document::TransitionStyle::ColorFade { hold, color_argb } = clip.transition_style else { return None };
                let color = color?;
                (color != color_argb).then_some(crate::document::EditCommand::SetClipTransition {
                    clip_id: clip.id, transition: clip.transition?,
                    style: crate::document::TransitionStyle::ColorFade { hold, color_argb: color },
                })
            }
            Target::Effect(index, slot) => {
                let mut effects = clip.effect_stack(view.transition_effect_side).clone();
                let effect = effects.get_mut(index)?;
                match slot {
                    Slot::First => crate::effect_editor::set_color(effect, color?),
                    Slot::Last => if let crate::document::ClipEffect::Standard(data) = effect.base_mut() { data.color2 = color; },
                    Slot::Stop(i) => {
                        let crate::document::ClipEffect::Standard(data) = effect.base_mut() else { return None };
                        let mut stops = crate::standard::gradient_stops(data.stops(), data.color?, data.color2?).ok()?;
                        stops.get_mut(i)?.1 = color?;
                        *data.stops_mut() = crate::standard::stop_text(&stops);
                    }
                }
                Some(clip.effect_command(view.transition_effect_side, effects))
            }
        });
    if let Some(command) = command && view.history.execute(&mut view.project, command).is_ok() {
        view.status = match edit.target {
            Target::Item => "アイテムの色を変更しました",
            Target::Effect(..) => "エフェクトの色を変更しました",
            Target::Transition => "トランジションの色を変更しました",
        };
        super::schedule_autosave(view, cx);
    }
    cancel(view, window, cx);
}

fn preview_color(text: &str) -> u32 {
    crate::ymmp::parse_argb_hex(text.trim()).unwrap_or(0xff000000).rotate_left(8)
}

fn adjust_color(text: &str, channel: usize, delta: i16) -> u32 {
    let color = crate::ymmp::parse_argb_hex(text.trim()).unwrap_or(0xffff_ffff);
    let shift = (3 - channel) * 8;
    let value = ((color >> shift) as i16 & 0xff).saturating_add(delta).clamp(0, 255) as u32;
    (color & !(0xff << shift)) | (value << shift)
}

#[derive(Clone, Copy)]
enum PickerDrag { Sv, Hue, Alpha }

#[derive(Default)]
struct PickerState {
    drag: Cell<Option<PickerDrag>>,
    hue: Cell<f32>,
}

pub(super) struct Picker {
    state: std::rc::Rc<PickerState>,
    input: Entity<TextInput>,
    _observe: Subscription,
}

fn picker_color(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.starts_with('#') { crate::ymmp::parse_argb_hex(text) }
    else { crate::ymmp::parse_argb_hex(&format!("#{text}")) }
}

fn color_hsv(color: u32) -> (f32, f32, f32) {
    let (r, g, b) = (((color >> 16) & 255) as f32 / 255., ((color >> 8) & 255) as f32 / 255., (color & 255) as f32 / 255.);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta == 0. { 0. } else if max == r { ((g - b) / delta).rem_euclid(6.) / 6. }
        else if max == g { ((b - r) / delta + 2.) / 6. } else { ((r - g) / delta + 4.) / 6. };
    (hue, if max == 0. { 0. } else { delta / max }, max)
}

pub(crate) fn hsv_color(hue: f32, saturation: f32, value: f32) -> u32 {
    let h = hue.rem_euclid(1.) * 6.;
    let c = value * saturation;
    let x = c * (1. - (h.rem_euclid(2.) - 1.).abs());
    let (r, g, b) = match h as u8 {
        0 => (c, x, 0.), 1 => (x, c, 0.), 2 => (0., c, x),
        3 => (0., x, c), 4 => (x, 0., c), _ => (c, 0., x),
    };
    let m = value - c;
    ((((r + m) * 255.).round() as u32) << 16)
        | ((((g + m) * 255.).round() as u32) << 8)
        | ((b + m) * 255.).round() as u32
}

impl Picker {
    pub(super) fn new(input: &Entity<TextInput>, cx: &mut Context<Gallery>) -> Self {
        let state = std::rc::Rc::new(PickerState::default());
        let observe = cx.observe(input, |_, _, cx| cx.notify());
        Self { state, input: input.clone(), _observe: observe }
    }

    pub(super) fn panel(&self, alpha: bool, palette: Palette, cx: &App) -> impl IntoElement + use<> {
        let color = picker_color(self.input.read(cx).text()).unwrap_or(0xffff_ffff);
        let state = self.state.clone();
        let (hue, saturation, value) = color_hsv(color);
        if saturation != 0. { state.hue.set(hue); }
        let hue = state.hue.get();
        let rgb = hsv_color(hue, 1., 1.);
        let picker_input = self.input.clone();
        let indicator = |x, y| div().absolute().left(gpui::relative(x)).top(px(y)).ml(px(-4.)).mt(px(-4.))
            .size(px(9.)).rounded_full().border_1().border_color(gpui::rgb(0xffffff)).shadow_sm();
        div().relative().flex_shrink_0().h(px(if alpha { 180. } else { 162. })).w_full().cursor(gpui::CursorStyle::Crosshair)
        .child(div().absolute().left_0().right_0().top_0().h(px(132.))
            .bg(gpui::linear_gradient(90., gpui::linear_color_stop(rgba(0xffffffff), 0.), gpui::linear_color_stop(rgba(rgb << 8 | 255), 1.)))
            .child(div().absolute().inset_0().bg(gpui::linear_gradient(180., gpui::linear_color_stop(rgba(0x00000000), 0.), gpui::linear_color_stop(rgba(0x000000ff), 1.)))))
        .child(indicator(saturation, (1.-value)*132.))
        .child(div().absolute().right(px(4.)).top(px(4.)).size(px(20.)).border_1().border_color(palette.border).bg(rgba(color.rotate_left(8))))
        .child(div().absolute().top(px(138.)).left_0().right_0().h(px(14.)).flex().border_1().border_color(palette.border)
            .children([
                (0xff0000ff, 0xffff00ff), (0xffff00ff, 0x00ff00ff), (0x00ff00ff, 0x00ffffff),
                (0x00ffffff, 0x0000ffff), (0x0000ffff, 0xff00ffff), (0xff00ffff, 0xff0000ff),
            ].into_iter().map(|(start, end)| div().flex_1().bg(gpui::linear_gradient(90.,
                gpui::linear_color_stop(rgba(start), 0.), gpui::linear_color_stop(rgba(end), 1.))))))
        .child(indicator(hue, 145.))
        .when(alpha, |this| this.child(div().absolute().top(px(158.)).left_0().right_0().h(px(14.))
            .bg(gpui::linear_gradient(90., gpui::linear_color_stop(rgba(color << 8), 0.), gpui::linear_color_stop(rgba(color << 8 | 0xff), 1.)))
            .border_1().border_color(palette.border))
            .child(indicator((color >> 24) as f32 / 255., 165.)))
        .child(gpui::canvas(
            |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let down_input = picker_input.clone();
                let down_state = state.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || event.button != MouseButton::Left || !hitbox.is_hovered(window) { return; }
                    let y = f32::from(event.position.y - bounds.origin.y);
                    let mode = if y < 132. { PickerDrag::Sv } else if y < 156. { PickerDrag::Hue } else if alpha { PickerDrag::Alpha } else { return };
                    down_state.drag.set(Some(mode));
                    window.prevent_default();
                    set_picker_color(&down_state, &down_input, mode, event.position, bounds, alpha, cx);
                    cx.stop_propagation();
                });
                let move_input = picker_input;
                let move_state = state.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture { return; }
                    let Some(mode) = move_state.drag.get() else { return };
                    if event.pressed_button != Some(MouseButton::Left) { move_state.drag.set(None); return; }
                    set_picker_color(&move_state, &move_input, mode, event.position, bounds, alpha, cx);
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left { state.drag.set(None); }
                });
            },
        ).absolute().inset_0())
    }
}

fn set_picker_color(
    state: &PickerState, input: &Entity<TextInput>, mode: PickerDrag,
    position: gpui::Point<gpui::Pixels>, bounds: gpui::Bounds<gpui::Pixels>, alpha: bool, cx: &mut gpui::App,
) {
    let x = (f32::from(position.x - bounds.origin.x) / f32::from(bounds.size.width)).clamp(0., 1.);
    let y = f32::from(position.y - bounds.origin.y);
    input.update(cx, |input, cx| {
        let old = picker_color(input.text()).unwrap_or(0xffff_ffff);
        let (_, mut saturation, mut value) = color_hsv(old);
        let mut opacity = old >> 24;
        match mode {
            PickerDrag::Sv => { saturation = x; value = (1. - y / 132.).clamp(0., 1.); }
            PickerDrag::Hue => state.hue.set(x),
            PickerDrag::Alpha if alpha => opacity = (x * 255.).round() as u32,
            PickerDrag::Alpha => return,
        }
        let color = (opacity << 24) | hsv_color(state.hue.get(), saturation, value);
        input.set_text(if alpha { format!("#{color:08X}") } else { format!("#{:06X}", color & 0x00ff_ffff) }, cx);
    });
}


pub(super) fn dialog(edit: &Edit, palette: Palette, cx: &mut Context<Gallery>) -> impl IntoElement {
    let item = matches!(edit.target, Target::Item);
    let title = match edit.target {
        Target::Item => format!("アイテムの色 — {}", edit.character.as_deref().unwrap_or(edit.kind.label())),
        Target::Effect(..) => "エフェクトの色".to_owned(),
        Target::Transition => "トランジションの色".to_owned(),
    };
    let colors = [0xff000000_u32, 0xff808080, 0xffffffff, 0xffff0000, 0xffff8000, 0xffffff00, 0xff00ff00, 0xff00ffff, 0xff0000ff, 0xffff00ff];
    div().absolute().inset_0().occlude().bg(rgba(0x00000050)).flex().items_center().justify_center().p(px(12.))
        .child(crate::popup::movable(
            div().id("item-color-editor").track_focus(&edit.focus).tab_index(-1).tab_stop(false).tab_group()
                .w(px(360.)).max_w_full().max_h_full().flex().flex_col().border_1().border_color(palette.border).bg(palette.surface).shadow_sm()
                .child(controls::pane_header(title, palette.theme()).cursor(gpui::CursorStyle::OpenHand))
                .child(div().id("item-color-fields").flex().flex_col().min_h_0().overflow_y_scroll().gap(px(8.)).p(px(12.)).text_size(px(12.))
                    .when(item, |form| form.child(if edit.character.is_some() {
                        "同じ話者のボイス・立ち絵・表情で色を共有します。個別の色がある場合はそちらを優先します。"
                    } else { "個別の色を優先し、未指定なら種類の色を使います。" }))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w_0().child(edit.input.clone()))
                        .child(div().w(px(42.)).h(px(24.)).border_1().border_color(palette.border)
                            .bg(rgba(preview_color(edit.input.read(cx).text())))))
                    .child(edit.picker.panel(true, palette, cx))
                    .children(["A", "R", "G", "B"].into_iter().enumerate().map(|(channel, label)| {
                        let input = edit.input.clone();
                        let down = input.clone();
                        let wheel = input.clone();
                        let component = picker_color(input.read(cx).text()).map(|color| color.to_be_bytes()[channel]);
                        div().flex().items_center().gap(px(4.))
                            .on_scroll_wheel(crate::wheel::control(cx, ("color-channel", channel), move |_, steps, _, cx| {
                                wheel.update(cx, |input, cx| {
                                    if input.is_composing() || input.context_menu_open() || picker_color(input.text()).is_none() { return; }
                                    let color = adjust_color(input.text(), channel, steps.clamp(-255, 255) as i16);
                                    input.set_text(format!("#{color:08X}"), cx);
                                });
                                cx.notify();
                            }))
                            .child(div().w(px(14.)).child(label))
                            .child(div().w(px(28.)).child(component.map_or_else(String::new, |v| v.to_string())))
                            .child(div().id(("color-channel-down", channel)).px(px(5.)).cursor_pointer().child("−")
                                .on_click(cx.listener(move |_, _, _, cx| down.update(cx, |input, cx| {
                                    input.set_text(format!("#{:08X}", adjust_color(input.text(), channel, -1)), cx);
                                }))))
                            .child(div().id(("color-channel-up", channel)).px(px(5.)).cursor_pointer().child("+")
                                .on_click(cx.listener(move |_, _, _, cx| input.update(cx, |input, cx| {
                                    input.set_text(format!("#{:08X}", adjust_color(input.text(), channel, 1)), cx);
                                }))))
                    }))
                    .child(div().flex().gap(px(5.)).children(colors.into_iter().enumerate().map(|(index, color)| {
                        let input = edit.input.clone();
                        let value = format!("#{color:08X}");
                        div().id(("color-palette", index)).w(px(22.)).h(px(22.)).border_1().border_color(palette.border)
                            .bg(rgba(color.rotate_left(8))).cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| input.update(cx, |input, cx| input.set_text(value.clone(), cx))))
                    })))
                    .when(edit.invalid, |form| form.child("色は #RRGGBB または #AARRGGBB で指定してください。"))
                    .when(item, |form| form.child(div().flex().justify_end().gap(px(6.))
                        .child(file_button(if edit.character.is_some() { "話者の色を解除" } else { "種類の色をリセット" }, "reset-type-color", palette, cx.listener(|view, _, window, cx| apply(view, true, true, window, cx))))
                        .child(file_button(if edit.character.is_some() { "話者の色に設定" } else { "種類の色に設定" }, "apply-type-color", palette, cx.listener(|view, _, window, cx| apply(view, false, true, window, cx))))))
                    .child(div().flex().justify_end().gap(px(6.))
                        .when(item, |row| row.child(file_button("個別の色を解除", "reset-item-color", palette, cx.listener(|view, _, window, cx| apply(view, true, false, window, cx)))))
                        .child(file_button("キャンセル", "cancel-item-color", palette, cx.listener(|view, _, window, cx| cancel(view, window, cx))))
                        .child(file_button(if !item { "適用" } else { "個別に適用" }, "apply-item-color", palette, cx.listener(|view, _, window, cx| apply(view, false, false, window, cx)))))
                )
        ))
}
#[cfg(test)]
mod tests {
    use super::{adjust_color, color_hsv, hsv_color, preview_color};

    #[test]
    fn portrait_and_expression_share_speaker_color_but_keep_item_overrides() {
        use super::{character, character_edit, custom_color};
        use crate::document::{clip, ClipKind, History, PortraitClip, PortraitRole, Project, VoiceProfile};
        let mut project = Project::sample();
        project.voice_characters.insert("A".into(), VoiceProfile::Style(7));
        let mut portrait = clip(10, "A", 0, 20, ClipKind::Image);
        portrait.portrait = Some(PortraitClip { character: "A".into(), role: PortraitRole::Base, hide_when_no_speech: false });
        let palette = [Some(0xff111111); 6];
        let color = |p: &Project, c: &super::Clip| custom_color(p, &palette, c, character(p, c));
        let mut history = History::default();
        let edit = character_edit(&project, "A", Some(0x80123456)).unwrap();
        history.execute(&mut project, edit).unwrap();
        assert_eq!(color(&project, &portrait), Some(0x80123456));
        portrait.portrait.as_mut().unwrap().role = PortraitRole::Expression;
        assert_eq!(color(&project, &portrait), Some(0x80123456));
        portrait.item_color = Some(0xffbebebe);
        assert_eq!(color(&project, &portrait), portrait.item_color);
        portrait.item_color = None;
        let reset = character_edit(&project, "A", None).unwrap();
        history.execute(&mut project, reset).unwrap();
        assert_eq!(color(&project, &portrait), Some(0xff111111));
        history.undo(&mut project).unwrap();
        assert_eq!(color(&project, &portrait), Some(0x80123456));
        history.undo(&mut project).unwrap();
        assert_eq!(project.voice_characters["A"], VoiceProfile::Style(7));
    }

    #[test]
    fn hsv_picker_round_trips_primary_and_grayscale_colors() {
        for color in [0x00ff_0000, 0x0000_ff00, 0x0000_00ff, 0x0080_8080, 0x0000_0000, 0x00ff_ffff] {
            let (h, s, v) = color_hsv(color);
            assert_eq!(hsv_color(h, s, v), color);
        }
    }

    #[test]
    fn color_preview_preserves_alpha_and_falls_back_for_invalid_input() {
        assert_eq!(preview_color("#80402010"), 0x40201080);
        assert_eq!(preview_color("bad"), 0x000000ff);
    }
    #[test]
    fn channel_adjustment_clamps_each_argb_component() {
        assert_eq!(adjust_color("#00FFFFFF", 0, -1), 0x00ff_ffff);
        assert_eq!(adjust_color("#FFFFFFFF", 1, 1), 0xffff_ffff);
        assert_eq!(adjust_color("#01020304", 3, -1), 0x0102_0303);
    }
}
