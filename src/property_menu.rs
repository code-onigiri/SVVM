use super::*;

fn apply(view: &mut Gallery, edit: EditCommand, cx: &mut Context<Gallery>) {
    match view.history.execute(&mut view.project, edit) {
        Ok(()) => {
            schedule_autosave(view, cx);
            restart_playback_from_cursor(view, cx);
        }
        Err(error) => report_project_error(view, "プロパティを変更できませんでした", error),
    }
    cx.notify();
}

pub(super) fn toggle_keyframe(view: &mut Gallery, clip_id: u64, property: Property, cx: &mut Context<Gallery>) {
    if view.selected_clip != Some(clip_id) || !view.packages.enabled("motion") { return; }
    let frame = view.project.current_frame;
    let model = property.model_property();
    let value = view.project.keyframe_value(clip_id, model, frame).is_none().then(|| property.value(view));
    apply(view, EditCommand::SetKeyframe { clip_id, property: model, frame, value }, cx);
}

fn paste_value(clip: &Clip, property: Property, text: &str, origin: f32) -> Option<f32> {
    input_number(text).map(|v| v - origin).filter(|v| clip.property_range(property.model_property()).contains(v) && property.clamp(*v) == *v)
}
fn keyframe_neighbors(keys: &[svvm_core::animation::Keyframe], frame: u64) -> (Option<u64>, bool, Option<u64>) {
    let index = keys.partition_point(|key| key.frame < frame);
    let keyed = keys.get(index).is_some_and(|key| key.frame == frame);
    let previous = keys[..index].last().map(|key| key.frame);
    let next = keys.get(index + usize::from(keyed)).map(|key| key.frame);
    (previous, keyed, next)
}

pub(super) fn menu(view: &Gallery, clip_id: u64, property: Property, endpoint: Option<u64>, palette: Palette, cx: &Context<Gallery>) -> gpui::Div {
    let theme = palette.theme();
    let menu = controls::menu_popup(theme).w(px(222.));
    let Some((_, clip)) = selected_clip_in_project(view).filter(|(_, clip)| clip.id == clip_id) else { return menu };
    let target = endpoint.map_or(NumberTarget::Transform(property), |key| NumberTarget::Endpoint(property, key));
    let frame = target.frame(view.project.current_frame);
    let model = property.model_property();
    let Some(value) = target.current_value(view, clip, frame) else { return menu };
    let origin = property.origin(view);
    let motion = view.packages.enabled("motion");
    let editable = motion || (endpoint.is_none() && clip.keyframes(model).is_empty());
    let default = property.initial_value();
    let paste = cx.read_from_clipboard().and_then(|item| item.text()).and_then(|s| paste_value(clip, property, &s, origin));
    let set = |label, new: Option<f32>, icon| {
        let enabled = editable && new.is_some_and(|v| value != v || property.needs_group_change(view, v, frame));
        editor_menu_command(label, None, false, enabled, theme, cx, move |view, _, cx| {
            if let Some(v) = new && view.selected_clip == Some(clip_id) {
                apply(view, property.command(view, v, frame), cx);
            }
        }).menu_icon(icon, theme, enabled)
    };
    let menu = menu.child(editor_menu_command("数値を編集…", None, false, editable, theme, cx, move |view, window, cx| {
            begin_number_edit(view, clip_id, target, value, window, cx);
        }).track_focus(&view.edit_pane_focus).menu_icon(Icon::Keyboard, theme, editable))
        .child(editor_menu_command("値をコピー", None, false, true, theme, cx, move |_, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string((value + origin).to_string()));
        }).menu_icon(Icon::Copy, theme, true))
        .child(set("値を貼り付け", paste, Icon::Paste))
        .child(set("初期値に戻す", Some(default), Icon::Reload));
    if !motion { return menu; }
    let (previous, keyed, next) = keyframe_neighbors(clip.keyframes(model), frame);
    menu.child(controls::menu_separator(theme))
        .child(editor_menu_command("前のキーフレームへ", None, false, previous.is_some(), theme, cx, move |view, window, cx| {
            if view.selected_clip == Some(clip_id) && let Some(frame) = previous {
                set_playhead(view, frame, cx);
                reveal_playhead(view, window);
            }
        }).menu_icon(Icon::SeekStart, theme, previous.is_some()))
        .child(editor_menu_command("次のキーフレームへ", None, false, next.is_some(), theme, cx, move |view, window, cx| {
            if view.selected_clip == Some(clip_id) && let Some(frame) = next {
                set_playhead(view, frame, cx);
                reveal_playhead(view, window);
            }
        }).menu_icon(Icon::SeekEnd, theme, next.is_some()))
        .child(controls::menu_separator(theme))
        .child(editor_menu_command(if keyed { "キーフレームを削除" } else { "キーフレームを追加" }, None, false, true, theme, cx,
            move |view, _, cx| {
                if endpoint.is_some() && view.selected_clip == Some(clip_id) {
                    apply(view, EditCommand::SetKeyframe { clip_id, property: model, frame, value: None }, cx);
                } else {
                    toggle_keyframe(view, clip_id, property, cx);
                }
            })
            .menu_icon(if keyed { Icon::Delete } else { Icon::AddTab }, theme, true))
        .child(editor_menu_command("アニメーション・補間…", None, false, true, theme, cx, move |view, window, cx| {
            let frame = selected_clip_in_project(view)
                .and_then(|(_, clip)| svvm_core::animation::segment(clip.keyframes(model), view.project.current_frame))
                .map_or(frame, |keys| keys[0].frame);
            view.toggle_menu(EditorMenu::Interpolation { position: window.mouse_position(), clip_id, property, frame }, window, cx);
        }).menu_icon(Icon::ControlPoints, theme, true))
}

#[test]
fn keyframe_navigation_only_targets_strictly_adjacent_keys() {
    let keys = [(5, 1.), (10, 2.), (20, 3.)].map(|(frame, value)| svvm_core::animation::Keyframe {
        frame, value, interpolation: Default::default(),
    });
    assert_eq!(keyframe_neighbors(&keys, 0), (None, false, Some(5)));
    assert_eq!(keyframe_neighbors(&keys, 10), (Some(5), true, Some(20)));
    assert_eq!(keyframe_neighbors(&keys, 11), (Some(10), false, Some(20)));
    assert_eq!(keyframe_neighbors(&keys, 20), (Some(10), true, None));
    assert_eq!(keyframe_neighbors(&[], 10), (None, false, None));
}

#[test]
fn pasted_values_respect_geometry_and_numeric_domain() {
    let mut clip = document::clip(1, "arrow", 0, 60, ClipKind::Image);
    clip.shape = Some(document::Shape { kind: document::ShapeKind::Arrow, ..Default::default() });
    assert_eq!(paste_value(&clip, Property::Dent, "３０", 0.), Some(30.));
    assert_eq!(paste_value(&clip, Property::Dent, "31", 0.), None);
    assert_eq!(paste_value(&clip, Property::Opacity, "NaN", 0.), None);
    assert_eq!(paste_value(&clip, Property::PositionX, "−１２．５", 0.), Some(-12.5));
    assert_eq!(paste_value(&clip, Property::PositionX, "１２．５", 320.), Some(-307.5));
}
