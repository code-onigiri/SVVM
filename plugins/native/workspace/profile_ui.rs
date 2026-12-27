use super::*;
use profiles::Layout;

impl Gallery {
    pub(super) fn inspector_profile(&self) -> &profiles::Profile {
        let index = if self.packages.enabled("workspace") { self.inspector_profile_index } else { 0 };
        &self.inspector_profiles.profiles[index]
    }

    pub(super) fn inspector_layout(&self, property: Property) -> Layout {
        use profiles::Transform::*;
        let profile = self.inspector_profile();
        if profile.rows.is_empty() { return profile.layout; }
        let field = match property {
            Property::PositionX => X,
            Property::PositionY => Y,
            Property::PositionZ => Z,
            Property::Rotation => Rotation,
            Property::Scale => Scale,
            Property::Opacity => Opacity,
            _ => return profile.layout,
        };
        profile.rows.iter().find(|row| row.property == field).map_or(profile.layout, |row| row.layout)
    }

    pub(super) fn inspector_key_controls(&self) -> bool {
        self.packages.enabled("motion") && self.inspector_profile().key_navigation()
    }

    pub(super) fn inspector_key_edit(&self) -> bool {
        self.packages.enabled("motion") && self.inspector_profile().key_edit()
    }

    pub(super) fn inspector_transforms(&self) -> impl Iterator<Item = (&'static str, Property, f32, f32, &'static str)> + '_ {
        use profiles::Transform::*;
        self.inspector_profile().properties().iter().map(|property| match property {
            X => ("X", Property::PositionX, -500., 500., "px"),
            Y => ("Y", Property::PositionY, -500., 500., "px"),
            Z => ("Z", Property::PositionZ, -500., 500., "px"),
            Opacity => ("不透明度", Property::Opacity, 0., 100., "%"),
            Scale => ("拡大率", Property::Scale, 0., 100., "%"),
            Rotation => ("回転角", Property::Rotation, -360., 360., "°"),
        })
    }

    pub(super) fn apply_profile_dock(&mut self) {
        if self.previous_dock.is_none() && self.inspector_profile().dock.is_none() { return; }
        if let Some((dock, preview, inspector)) = self.previous_dock.take() {
            self.dock = dock;
            self.preview_visible = preview;
            self.inspector_visible = inspector;
        }
        if let Some(layout) = &self.inspector_profile().dock {
            let (dock, preview, inspector) = (layout.build(), layout.preview_visible, layout.inspector_visible);
            self.previous_dock = Some((std::mem::replace(&mut self.dock, dock), self.preview_visible, self.inspector_visible));
            self.preview_visible = preview;
            self.inspector_visible = inspector;
        }
        self.detached.fill(None);
        self.open_menu = None;
        self.dialogue_menu_open = false;
    }

    pub(super) fn begin_preset(&mut self, id: &str) {
        self.inspector_profile_index = self.inspector_profiles.index(id);
        self.apply_profile_dock();
    }

    pub(super) fn choose_inspector(&mut self, index: usize) {
        if index >= self.inspector_profiles.profiles.len() { return; }
        if self.editing.is_some() || self.property_drag.is_some() || self.inspector_number_drag.is_some() {
            self.status = "数値の編集を終えてから切り替えてください。";
            return;
        }
        if self.inspector_profile_index == index { return; }
        self.inspector_profile_index = index;
        self.apply_profile_dock();
        save_workspace(self);
    }
}

pub(super) fn action_rows(view: &Gallery, palette: Palette, cx: &Context<Gallery>) -> gpui::Div {
    div().flex().flex_col().children(action_buttons(view, "inspector", palette, cx))
}

pub(super) fn action_buttons(view: &Gallery, surface: &'static str, palette: Palette, cx: &Context<Gallery>) -> Vec<gpui::Stateful<gpui::Div>> {
    let mut rows = Vec::new();
    let profile = view.inspector_profile();
    if profile.actions.is_empty() || view.plugin_busy { return rows; }
    let Some(plugin) = view.plugin_menu.iter().find(|p| p.enabled && p.manifest.inspector.as_ref() == Some(profile)) else { return rows };
    for (index, id) in profile.actions.iter().enumerate() {
        let Some(command) = plugin.manifest.commands.iter().find(|c| c.id == *id) else { continue };
        let owner = profile.id.clone();
        let action = id.clone();
        rows.push(file_button(command.name.clone(), (surface, index), palette,
            cx.listener(move |view, _, window, cx| {
                if view.plugin_busy || view.inspector_profile().id != owner { return; }
                let Some(plugin) = view.plugin_menu.iter().find(|p| p.enabled && p.manifest.plugin.id == owner
                    && p.manifest.inspector.as_ref() == Some(view.inspector_profile())) else { return };
                let Some(command) = plugin.manifest.commands.iter().find(|c| c.id == action) else { return };
                view.plugin_effect_index = None;
                plugin_editor::configure(view, plugin.clone(), command.clone(), window, cx);
            })));
    }
    rows
}

pub(super) fn menu(view: &Gallery, theme: ThemeKind, cx: &Context<Gallery>) -> gpui::Div {
    div().child(controls::menu_group_label("UI・プロパティの表示", theme))
        .children(view.inspector_profiles.profiles.iter().enumerate().map(|(i, profile)| {
            editor_menu_command_element(("inspector-profile", i), profile.label.clone(), None,
                view.inspector_profile_index == i, true, theme, cx, move |view, _, _| view.choose_inspector(i))
        }))
}

// Keys, sliders, clipboard edits and rendering use project coordinates. Only the
// inspector's numeric input/output needs to translate the displayed origin.
fn offset(top_left: bool, property: Property, width: u32, height: u32) -> f32 {
    match (top_left, property) {
        (true, Property::PositionX) => width as f32 * 0.5,
        (true, Property::PositionY) => height as f32 * 0.5,
        _ => 0.,
    }
}

impl Property {
    pub(super) fn origin(self, view: &Gallery) -> f32 {
        offset(view.inspector_profile().top_left, self, view.project.width, view.project.height)
    }
}

pub(super) fn endpoints(view: &Gallery, clip_id: u64, property: Property, name: &'static str, unit: &'static str,
    min: f32, max: f32, keys: &[svvm_core::animation::Keyframe], palette: Palette, cx: &Context<Gallery>,
    buttons: impl IntoElement, layout: Layout) -> gpui::AnyElement {
    let row = |index: usize| {
        let frame = keys[index].frame;
        inspector_row().id((name, index + 1))
            .on_mouse_down(MouseButton::Right, cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                view.toggle_menu(EditorMenu::PropertyContext { position: event.position, clip_id, property, endpoint: Some(frame) }, window, cx);
                cx.stop_propagation();
            }))
    };
    let number = |index: usize| {
        let key = keys[index];
        let target = NumberTarget::Endpoint(property, key.frame);
        let display = key.value + property.origin(view);
        number_input(view, clip_id, target, (name, index + 3), key.value, format!("{display:.1} {unit}"), 1, palette, cx)
    };
    if layout == Layout::Paired {
        return row(0).gap(px(4.)).child(div().w(px(INSPECTOR_LABEL_WIDTH)).text_right().child(name))
            .child(number(0)).child(buttons).child(div().id((name, 6usize)).child(number(1))
                .on_mouse_down(MouseButton::Right, cx.listener({
                    let frame = keys[1].frame;
                    move |view, event: &gpui::MouseDownEvent, window, cx| {
                        view.toggle_menu(EditorMenu::PropertyContext { position: event.position, clip_id, property, endpoint: Some(frame) }, window, cx);
                        cx.stop_propagation();
                    }
                }))).into_any_element();
    }
    let line = |index: usize, label: &'static str| {
        let key = keys[index];
        row(index).child(div().w(px(INSPECTOR_LABEL_WIDTH)).flex_shrink_0().text_right().child(format!("{name} {label}")))
            .child(div().w(px(12.))).child(number(index))
            .child(slider(name, clip_id, ((key.value-min)/(max-min)).clamp(0.,1.), min, max, property, Some(key.frame), palette, cx))
    };
    div().flex().flex_col().flex_none().child(line(0, "開始").child(buttons))
        .child(line(1, "終了").child(div().w(px(60.)).flex_none().text_center().text_color(palette.muted)
            .child(format!("{}–{} f", keys[0].frame, keys[1].frame)))).into_any_element()
}

#[test]
fn profile_origins_and_segment_edges() {
    use svvm_core::animation::segment;
    assert_eq!(offset(true, Property::PositionX, 641, 359), 320.5);
    assert_eq!(offset(true, Property::PositionY, 641, 359), 179.5);
    assert_eq!(offset(true, Property::PositionZ, 641, 359), 0.);
    assert_eq!(offset(false, Property::PositionX, 641, 359), 0.);
    let keys = [10, 20, 30].map(|frame| svvm_core::animation::Keyframe { frame, value: frame as f32, interpolation: InterpolationMode::Linear });
    assert!(segment(&keys[..1], 10).is_none());
    for (frame, start) in [(0,10),(19,10),(20,20),(30,20),(31,20)] {
        assert_eq!(segment(&keys,frame).unwrap()[0].frame, start);
    }
}
