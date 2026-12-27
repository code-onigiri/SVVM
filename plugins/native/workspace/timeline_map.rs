use super::*;

const COLUMNS: usize = 1024;
const COLORS: [u32; 8] = [0x3889df, 0x25aa82, 0xbd78dc, 0xe49638, 0x299ebc, 0xd16a94, 0x91ad41, 0x767ae1];

#[derive(Default)]
pub(super) struct Index {
    key: Option<(u64, usize)>,
    ordered: Vec<bool>,
    poses: Vec<std::cell::OnceCell<Vec<std::ops::Range<usize>>>>,
    selected: std::cell::Cell<Option<(usize, usize)>>,
    folded: Option<(Option<u64>, bool, Rc<Vec<usize>>)>,
    voices: std::collections::HashMap<u64, Option<(usize, usize)>>,
    pub(super) references: bool,
}

impl Index {
    pub(super) fn update(&mut self, project: &Project, revision: u64, scene: usize) {
        if self.key == Some((revision, scene)) { return; }
        self.key = Some((revision, scene));
        self.ordered.clear();
        self.poses.clear();
        self.poses.resize_with(project.tracks.len(), Default::default);
        self.folded = None;
        self.voices.clear();
        self.references = false;
        for (layer, track) in project.tracks.iter().enumerate() {
            let mut end = 0;
            let mut ordered = true;
            for (index, clip) in track.clips.iter().enumerate() {
                ordered &= end <= clip.start_frame;
                end = clip.start_frame.saturating_add(clip.duration_frames);
                self.references |= clip.scene_ref.is_some();
                if let Some(group) = clip.group_id && clip.voice.is_some() {
                    self.voices.entry(group).and_modify(|entry| *entry = None).or_insert(Some((layer, index)));
                }
            }
            self.ordered.push(ordered);
        }
    }

    // Inspector fields repeatedly ask for the same clip. Check the ID even
    // between an edit and the next render, when positions may already differ.
    pub(super) fn selected<'a>(&self, project: &'a Project, id: u64) -> Option<(u64, &'a Clip)> {
        if let Some((layer, index)) = self.selected.get()
            && let Some(track) = project.tracks.get(layer)
            && let Some(clip) = track.clips.get(index)
            && clip.id == id
        {
            return Some((track.id, clip));
        }
        for (layer, track) in project.tracks.iter().enumerate() {
            if let Some(index) = track.clips.iter().position(|c| c.id == id) {
                self.selected.set(Some((layer, index)));
                return Some((track.id, &track.clips[index]));
            }
        }
        None
    }

    pub(super) fn folded(&mut self, project: &Project, selected: Option<u64>, compact: bool) -> Rc<Vec<usize>> {
        if let Some((id, mode, rows)) = &self.folded && *id == selected && *mode == compact {
            return rows.clone();
        }
        let rows = Rc::new(clip_selection::folded_layers(project, selected, compact));
        self.folded = Some((selected, compact, rows.clone()));
        rows
    }

    pub(super) fn voice<'a>(&self, project: &'a Project, clip: &Clip) -> Option<&'a Clip> {
        let (layer, index) = (*self.voices.get(&clip.group_id?)?)?;
        project.tracks.get(layer)?.clips.get(index).filter(|v| v.group_id == clip.group_id && v.voice.is_some())
    }

    // Imported tracks can overlap or be out of order. Callers still check
    // actual intersection in that case and when dragging across the viewport.
    pub(super) fn window<'a>(&self, layer: usize, clips: &'a [Clip], start: u64, end: u64) -> &'a [Clip] {
        if self.ordered.get(layer) != Some(&true) { return clips; }
        let first = clips.partition_point(|c| c.start_frame.saturating_add(c.duration_frames) <= start);
        let visible = &clips[first..];
        &visible[..visible.partition_point(|c| c.start_frame < end)]
    }

    pub(super) fn runs<'a>(&'a self, layer: usize, clips: &'a [Clip], viewport: Option<(u64, u64)>) -> impl Iterator<Item = &'a [Clip]> {
        let (mut first, last) = if let Some((start, end)) = viewport && self.ordered.get(layer) == Some(&true) {
            (clips.partition_point(|c| c.start_frame.saturating_add(c.duration_frames) <= start),
             clips.partition_point(|c| c.start_frame < end))
        } else {
            (0, clips.len())
        };
        // A mouth sequence is one editable item even when it starts offscreen.
        // Remember only multi-clip runs, and only for layers actually drawn.
        let mut runs = self.poses.get(layer).map_or(&[][..], |cache| cache.get_or_init(|| {
            let mut start = 0;
            let mut runs = Vec::new();
            for chunk in clips.chunk_by(regenerate::matching_poses) {
                if chunk.len() > 1 { runs.push(start..start + chunk.len()); }
                start += chunk.len();
            }
            runs
        }).as_slice());
        runs = &runs[runs.partition_point(|run| run.end <= first)..];
        std::iter::from_fn(move || {
            if first >= last { return None; }
            if let Some((run, rest)) = runs.split_first() && run.start <= first {
                first = run.end;
                runs = rest;
                return Some(&clips[run.clone()]);
            }
            first += 1;
            Some(&clips[first - 1..first])
        })
    }
}

#[test]
fn inspector_follows_a_clip_moved_before_the_next_render() {
    use crate::document::{clip, ClipKind, Track};
    let mut project = crate::empty_timeline("test".into(), [320, 180], [30, 1], 0, 48000);
    let index = Index::default();
    project.tracks[0].clips.push(clip(7, "a", 0, 1, ClipKind::Text));
    assert_eq!(index.selected(&project, 7).unwrap().0, 1);
    let moved = project.tracks[0].clips.pop().unwrap();
    project.tracks[0].clips.push(clip(8, "b", 0, 1, ClipKind::Text));
    project.tracks.push(Track::empty_layer(2));
    project.tracks[1].clips.push(moved);
    assert_eq!(index.selected(&project, 7).unwrap().0, 2);
    project.tracks.pop();
    assert!(index.selected(&project, 7).is_none());
    assert_eq!(index.selected(&project, 8).unwrap().1.name, "b");
}

#[test]
fn viewport_preserves_pose_runs_and_handles_overlapping_edits() {
    use crate::document::{clip, ClipKind};
    let mut p = crate::empty_timeline("timeline".into(), [640, 360], [30, 1], 0, 48000);
    let mut a = clip(2, "Mouth open", 10, 5, ClipKind::Image);
    a.group_id = Some(7);
    a.source = Some("A/open.png".into());
    let b = Clip { id: 3, start_frame: 15, ..a.clone() };
    let c = Clip { id: 4, start_frame: 20, ..a.clone() };
    p.tracks[0].clips = vec![clip(1, "x", 0, 10, ClipKind::Text), a, b, c];
    let mut index = Index::default();
    index.update(&p, 0, 0);
    let clips = &p.tracks[0].clips;
    assert_eq!(index.window(0, clips, 15, 20).iter().map(|c| c.id).collect::<Vec<_>>(), [3]);
    assert_eq!(index.runs(0, clips, Some((15, 20))).next().unwrap().iter().map(|c| c.id).collect::<Vec<_>>(), [2, 3, 4]);
    assert_eq!(index.runs(0, clips, None).map(|run| run.len()).collect::<Vec<_>>(), [1, 3]);
    assert!(index.runs(0, clips, Some((25, 30))).next().is_none());
    p.tracks[0].clips[2].preview_locked = true;
    p.tracks[0].clips[0].duration_frames = 30;
    index.update(&p, 1, 0);
    assert_eq!(index.window(0, &p.tracks[0].clips, 26, 28)[0].id, 1);
    assert_eq!(index.runs(0, &p.tracks[0].clips, None).count(), 4);
}

pub(super) struct Map {
    key: (u64, usize),
    end: u64,
    lanes: usize,
    spans: Rc<Vec<(usize, usize, usize)>>,
}

fn columns(start: u64, stop: u64, end: u64) -> (usize, usize) {
    let scale = COLUMNS as f64 / end.max(1) as f64;
    let left = ((start as f64 * scale) as usize).min(COLUMNS - 1);
    let right = (stop as f64 * scale).ceil() as usize;
    (left, right.clamp(left + 1, COLUMNS))
}

impl Map {
    pub(super) fn navigate(view: &mut Gallery, x: f32, width: f32, end: u64, cx: &mut Context<Gallery>) {
        let center = f64::from(x / width) * end as f64;
        let visible = f64::from(width) / f64::from(view.timeline_zoom);
        view.set_timeline_start((center - visible / 2.).clamp(0., (end as f64 - visible).max(0.)));
        cx.notify();
    }

    pub(super) fn update(cache: &mut Option<Self>, project: &Project, revision: u64, scene: usize) -> u64 {
        let key = (revision, scene);
        if let Some(map) = cache && map.key == key { return map.end; }
        let end = export_range::scene_frames(project);
        let count = project.tracks.iter().rposition(|track| !track.clips.is_empty()).map_or(0, |i| i + 1);
        let lanes = count.clamp(1, COLORS.len());
        // Each start column records its furthest end, even when many layers share a lane.
        let mut rows = vec![[0u16; COLUMNS]; lanes];
        for (index, track) in project.tracks[..count].iter().enumerate() {
            let row = &mut rows[index * lanes / count];
            for clip in &track.clips {
                let (left, right) = columns(clip.start_frame, clip.start_frame.saturating_add(clip.duration_frames), end);
                row[left] = row[left].max(right as u16);
            }
        }
        let mut spans = Vec::new();
        for (lane, row) in rows.iter().enumerate() {
            let mut left = 0;
            while left < COLUMNS {
                let mut right = usize::from(row[left]);
                if right == 0 { left += 1; continue; }
                let mut next = left + 1;
                while next < right {
                    right = right.max(usize::from(row[next]));
                    next += 1;
                }
                spans.push((lane, left, right));
                left = right;
            }
        }
        *cache = Some(Self { key, end, lanes, spans: Rc::new(spans) });
        end
    }

    pub(super) fn draw(&self, frame: u64, width: f32, scale: f32) -> impl IntoElement + use<> {
        let spans = Rc::clone(&self.spans);
        let lanes = self.lanes;
        let extent = (self.end as f64).max(f64::from(width) / f64::from(scale));
        let fraction = (self.end as f64 / extent) as f32;
        let cursor = (frame as f64 / extent).min(1.) as f32;
        gpui::canvas(|_, _, _| (), move |bounds, _, window, _| {
            let width = f32::from(bounds.size.width);
            let column = width * fraction / COLUMNS as f32;
            let height = 13. / lanes as f32;
            let mut paint = |x, y, w, h, color| {
                let origin = gpui::point(bounds.left() + px(x), bounds.top() + px(y));
                window.paint_quad(gpui::fill(gpui::Bounds::new(origin, gpui::size(px(w), px(h))), rgb(color)));
            };
            for &(lane, left, right) in spans.iter() {
                let x = (left as f32 * column).min((width - 1.).max(0.));
                let w = (right as f32 * column - x - 1.).max(1.);
                paint(x, 2. + lane as f32 * height, w, (height - 1.).max(1.), COLORS[lane]);
            }
            paint((cursor * width).min(width - 2.).max(0.), 0., width.min(2.), 17., 0xe94b4b);
        }).absolute().inset_0()
    }
}

#[test]
fn single_frame_clips_stay_visible_at_both_ends_of_long_scenes() {
    assert_eq!(columns(0, 1, u64::MAX), (0, 1));
    assert_eq!(columns(u64::MAX - 1, u64::MAX, u64::MAX), (COLUMNS - 1, COLUMNS));
    assert_eq!(columns(1, 2, 4), (COLUMNS / 4, COLUMNS / 2));
}
