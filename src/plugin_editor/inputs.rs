use super::*;
use crate::document::{Clip, ClipKind};

pub(super) struct Bindings {
    project: String,
    scene: usize,
    clips: Vec<(u64, &'static str, String)>,
    slots: Vec<Option<u64>>,
    picking: Option<usize>,
}

fn kind(clip: &Clip) -> Option<&'static str> {
    clip.source.as_deref().filter(|source| !source.is_empty())?;
    match clip.kind {
        ClipKind::Image => Some("image"),
        ClipKind::Video => Some("video"),
        _ => None,
    }
}

fn accepts(slot: &str, media: &str) -> bool {
    slot == "texture" || slot == media
}

impl Bindings {
    pub(super) fn new(view: &Gallery, command: &Command, existing: Option<&Value>) -> Option<Self> {
        if command.inputs.is_empty() { return None; }
        let clips = view.project.tracks.iter().flat_map(|track| &track.clips).filter_map(|clip| {
            Some((clip.id, kind(clip)?, format!("#{} · {}f · {}", clip.id, clip.start_frame, clip.source.as_deref()?)))
        }).collect();
        let mut selected = crate::clip_selection::selected(view);
        if let Some(primary) = view.selected_clip { selected.remove(&primary); }
        let mut ids = view.selected_clip.into_iter().chain(selected);
        let slots = command.inputs.iter().enumerate().map(|(index, slot)| {
            if index != 0 && let Some(params) = existing {
                params["inputs"][&slot.id].as_u64()
            } else {
                ids.next()
            }
        }).collect();
        Some(Self { project: view.project_key.clone(), scene: view.active_scene_index, clips, slots, picking: None })
    }

    pub(super) fn selected(&self) -> Vec<u64> {
        self.slots.iter().flatten().copied().collect()
    }

    pub(super) fn attach(&self, command: &Command, params: &mut Value) {
        if self.slots.len() > 1 {
            params["inputs"] = Value::Object(command.inputs.iter().zip(&self.slots).skip(1)
                .map(|(slot, id)| (slot.id.clone(), Value::from(*id))).collect());
        }
    }

    fn check(&self, command: &Command, view: &Gallery, live: bool) -> Result<(), String> {
        if self.project != view.project_key || self.scene != view.active_scene_index {
            return Err("シーンが変更されました。入力を設定し直してください。".into());
        }
        for (i, (slot, id)) in command.inputs.iter().zip(&self.slots).enumerate() {
            let id = id.ok_or_else(|| format!("{} の素材を選択してください。", slot.name))?;
            if live && i == 0 && Some(id) != view.selected_clip {
                return Err("非破壊で適用するには入力1のクリップをタイムラインで選択してください。".into());
            }
            if self.slots[..i].contains(&Some(id)) {
                return Err(format!("{}: 同じクリップを複数の入力に指定できません。", slot.name));
            }
            let media = view.project.tracks.iter().flat_map(|track| &track.clips)
                .find(|clip| clip.id == id).and_then(kind);
            if !media.is_some_and(|media| accepts(&slot.kind, media)) {
                return Err(format!("{}: #{} は使用できません。{} の素材を選択してください。", slot.name, id, slot.kind));
            }
        }
        Ok(())
    }

    pub(super) fn panel(&self, command: &Command, focus: &FocusHandle, palette: Palette, cx: &mut Context<Gallery>) -> gpui::Div {
        let mut panel = div().flex().flex_col().gap(px(4.));
        for (index, (slot, id)) in command.inputs.iter().zip(&self.slots).enumerate() {
            let target = focus.clone();
            let label = self.clips.iter().find(|(clip, _, _)| Some(*clip) == *id)
                .map(|(_, _, label)| label.clone()).unwrap_or_else(|| id.map_or_else(|| "未選択".into(), |id| format!("#{id} が見つかりません")));
            panel = panel.child(div().flex().items_center().gap(px(6.))
                .child(bind_dialog_action(controls::button(("plugin-input", index), format!("{} · {}", slot.name, slot.kind), palette.theme()), palette,
                    cx.listener(move |view, _, _, cx| {
                        if let Some(bindings) = target_edit(view, &target).and_then(|e| e.inputs.as_mut()) {
                            bindings.picking = (bindings.picking != Some(index)).then_some(index);
                            cx.notify();
                        }
                    })))
                .child(div().flex_1().min_w_0().child(label)));
            if self.picking != Some(index) { continue; }
            let mut choices = div().id(("plugin-input-choices", index)).max_h(px(160.)).overflow_y_scroll();
            let mut found = false;
            for (i, (id, media, label)) in self.clips.iter().enumerate() {
                if !accepts(&slot.kind, media) { continue; }
                found = true;
                let target = focus.clone();
                let id = *id;
                choices = choices.child(div().child(bind_dialog_action(
                    controls::button(("plugin-input-choice", i), label.clone(), palette.theme()), palette,
                    cx.listener(move |view, _, _, cx| {
                        if let Some(edit) = target_edit(view, &target) && let Some(bindings) = &mut edit.inputs {
                            bindings.slots[index] = Some(id);
                            bindings.picking = None;
                            edit.error = None;
                            crate::clear_plugin_preview(view, cx);
                            cx.notify();
                        }
                    }))));
            }
            panel = panel.child(choices.when(!found, |list| list.child("対応する素材がありません。")));
        }
        panel
    }
}

pub(super) fn validate(view: &mut Gallery, focus: &FocusHandle, live: bool, cx: &mut Context<Gallery>) -> bool {
    let edit = view.plugin_edit.iter().chain(view.plugin_panels.open.iter().map(|panel| &panel.edit))
        .find(|edit| edit.focus == *focus);
    if let Some(Edit { page: Page::Configure { command, .. }, inputs: Some(bindings), .. }) = edit
        && let Err(error) = bindings.check(command, view, live)
    {
        if let Some(edit) = target_edit(view, focus) { edit.error = Some(error); }
        cx.notify();
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn live_inputs_skip_primary_but_material_launch_keeps_slot_order() {
        let command: Command = serde_json::from_value(json!({"id":"mix","name":"mix","kind":"shader","entry":"mix.wgsl",
            "inputs":[{"id":"base","name":"base","kind":"texture"},{"id":"matte","name":"matte","kind":"image"}]})).unwrap();
        let bindings = Bindings { project: String::new(), scene: 0, clips: vec![], slots: vec![Some(9), Some(2)], picking: None };
        let mut params = json!({"gain":0.5});
        bindings.attach(&command, &mut params);
        assert_eq!(params, json!({"gain":0.5,"inputs":{"matte":2}}));
        assert_eq!(bindings.selected(), vec![9, 2]);
        assert!(!accepts("image", "video"));
        assert!(accepts("texture", "video"));
    }
}
