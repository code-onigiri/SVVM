use super::*;
use crate::{clip_template::Template, document::Project};
use std::fmt::Write;

pub(super) struct Preset {
    pub(super) path: PathBuf,
    keywords: String,
    details: String,
    thumbnail: Option<Arc<gpui::Image>>,
    peaks: Arc<[u8]>,
    effects: bool,
    insertable: bool,
}

impl Preset {
    fn load(path: PathBuf) -> Result<Self, String> {
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("svvms")) {
            let project = crate::scene_template::load(&path)?;
            return Ok(Self::describe(path, &project, true, true));
        }
        match Template::load(&path) {
            Ok(template) => Ok(Self::describe(path, template.project(), false, true)),
            Err(error) => {
                // An effect stack can still be applied when the original footage is offline.
                let template = Template::read(&path)?;
                let preset = Self::describe(path, template.project(), false, false);
                if preset.effects { Ok(preset) } else { Err(error) }
            }
        }
    }

    fn describe(path: PathBuf, project: &Project, scene: bool, insertable: bool) -> Self {
        let kind = if scene { "シーン" } else { "クリップ" };
        let mut keywords = format!("プリセット テンプレート {kind}");
        let mut count = 0;
        let mut effects = false;
        let mut linked = false;
        for timeline in std::iter::once(project).chain(&project.additional_scenes) {
            let _ = write!(keywords, " {}", timeline.title);
            for clip in timeline.tracks.iter().flat_map(|track| &track.clips) {
                count += 1;
                let _ = write!(keywords, " {} {}", kind_label(clip.kind), clip.name);
                if let Some(source) = &clip.source {
                    if matches!(clip.kind, ClipKind::Text) {
                        let _ = write!(keywords, " {source}");
                    } else {
                        linked = true;
                    }
                }
                if let Some(style) = &clip.text_style {
                    let _ = write!(keywords, " 文字 配色 {} #{:06x} #{:06x}", style.font_family, style.fill, style.outline);
                }
                if let Some(portrait) = &clip.portrait {
                    let _ = write!(keywords, " 立ち絵 {}", portrait.character);
                    if clip.is_expression() { keywords.push_str(" 表情"); }
                }
                for effect in clip.all_effects() {
                    effects = true;
                    let _ = write!(keywords, " 効果列 {}", crate::effect_editor::label(effect));
                }
            }
        }
        if count > 1 { keywords.push_str(" 複数クリップ"); }
        let note = if !insertable { "素材不明・効果のみ" } else if linked { "素材は元ファイル参照" } else { "設定は独立" };
        let thumbnail = insertable.then(|| preview(project)).flatten();
        let peaks = if insertable && thumbnail.is_none() {
            project.tracks.iter().flat_map(|track| &track.clips)
                .find(|clip| matches!(clip.kind, ClipKind::Audio) && clip.source.is_some())
                .and_then(|clip| clip.source.as_deref())
                .and_then(|path| waveform::peaks(Path::new(path), WAVEFORM_COLUMNS).ok())
                .map(waveform_heights)
                .unwrap_or_default()
        } else { Arc::default() };
        Self {
            path,
            keywords: keywords.to_lowercase(),
            details: format!("{kind} · {count}点 · {note}"),
            thumbnail,
            peaks,
            effects: effects && !scene,
            insertable,
        }
    }

    pub(super) fn matches(&self, query: &str) -> bool {
        query.split_whitespace().all(|word| self.keywords.contains(word) || matches_search(&self.path, word))
    }

    pub(super) fn row(&self, favorite: bool, palette: Palette, cx: &Context<Gallery>) -> impl IntoElement + use<> {
        let button = |label: &'static str, effects_only: bool| {
            let path = self.path.clone();
            crate::file_button(label, gpui::SharedString::from(format!("preset:{effects_only}:{}", path.display())), palette,
                cx.listener(move |view, _, _, cx| crate::template_actions::insert_path(view, path.clone(), effects_only, cx)))
        };
        let title = self.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let image = match &self.thumbnail {
            Some(image) => img(image.clone()).size_full().object_fit(gpui::ObjectFit::Contain).into_any_element(),
            None if !self.peaks.is_empty() => waveform_preview(&self.peaks, palette).into_any_element(),
            None => div().text_size(px(10.)).child("プレビューなし").into_any_element(),
        };
        div().flex().items_center().flex_shrink_0().gap(px(6.)).p(px(5.)).border_1().border_color(palette.border)
            .child(favorite_button(&self.path, favorite, palette, cx))
            .child(div().w(px(78.)).h(px(44.)).flex_shrink_0().bg(palette.border).child(image))
            .child(div().min_w(px(0.)).flex_1().flex().flex_col()
                .child(div().truncate().text_size(px(11.)).child(title))
                .child(div().text_size(px(10.)).text_color(palette.muted).child(self.details.clone()))
                .child(div().flex().flex_wrap().gap(px(3.))
                    .when(self.insertable, |row| row.child(button("コピー挿入", false)))
                    .when(self.effects, |row| row.child(button("効果のみ追加", true)))))
    }
}

fn preview(project: &Project) -> Option<Arc<gpui::Image>> {
    let clip = project.tracks.iter().filter(|track| track.visible).flat_map(|track| &track.clips)
        .filter(|clip| !clip.hidden && !matches!(clip.kind, ClipKind::Audio))
        .min_by_key(|clip| clip.start_frame)?;
    let frame = clip.start_frame + clip.duration_frames / 2;
    let temp = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("preset.png")).ok()?;
    let output = temp.0.join("frame.png");
    crate::scene_render::preview(project, 0, frame, &output, false).ok()?;
    let png = thumbnail::read(&output, 0.).ok()?;
    Some(Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)))
}

pub(super) fn load_paths(paths: Vec<PathBuf>, session: gpui::EntityId, cx: &mut Context<Gallery>) {
    cx.spawn(async move |this, cx| {
        for path in paths {
            let result = cx.background_executor().spawn(async move { Preset::load(path) }).await;
            if !this.update(cx, |view, cx| {
                let Some(edit) = view.media_bin.as_mut().filter(|edit| edit.search.entity_id() == session) else { return false };
                match result {
                    Ok(preset) => {
                        if !edit.presets.iter().any(|other| other.path == preset.path) {
                            let index = edit.presets.len();
                            edit.presets.push(preset);
                            if edit.filtered.is_some() {
                                edit.refilter();
                            } else {
                                edit.list.splice(index..index, 1);
                            }
                        }
                    }
                    Err(error) => crate::report_project_error(view, "プリセットを読み込めません", error),
                }
                cx.notify();
                true
            }).unwrap_or(false) { break; }
        }
    }).detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{ClipEffect, TextStyle};

    #[test]
    fn plugin_template_path_loads_as_regular_insertable_preset() {
        let mut project = Project::sample();
        project.tracks.truncate(1);
        project.tracks[0].clips.truncate(1);
        let clip = &mut project.tracks[0].clips[0];
        clip.source = None;
        clip.shape = Some(Default::default());
        let dir = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("pack-shape.svvmt")).unwrap();
        let path = dir.0.join("pack-shape.svvmt");
        project.save(&path).unwrap();
        let preset = Preset::load(path).unwrap();
        assert!(preset.insertable);
        assert!(!preset.effects);
        assert!(preset.matches("テンプレート クリップ"));
    }

    #[test]
    fn saved_template_search_combines_filename_text_palette_and_effects() {
        let mut project = Project::sample();
        let clip = &mut project.tracks[3].clips[0];
        clip.text_style = Some(TextStyle { fill: 0x123abc, ..Default::default() });
        clip.effects.push(ClipEffect::Grayscale);
        let temp = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("shelf.svvmt")).unwrap();
        let path = temp.0.join("Intro.svvmt");
        Template::capture(&project, &[400, 401].into()).unwrap().save(&path).unwrap();
        let preset = Preset::load(path).unwrap();
        assert!(preset.matches("intro こんにちは 配色 #123abc 白黒 複数クリップ"));
        assert!(!preset.matches("intro 反転"));
        assert!(preset.effects && preset.insertable);
        assert!(preset.thumbnail.is_some());
    }
}
