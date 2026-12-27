use std::{
    env,
    error::Error,
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::Path,
    process::ExitCode,
    str::FromStr,
};
use svvm_core::document::{
    ClipKind, EditCommand, History, Project, TransformProperty, clip, empty_timeline,
    project_for_save, restore_active_scene,
};

const USAGE: &str = "Usage:
  svvm-core new OUT TITLE WIDTH HEIGHT FPS
  svvm-core validate IN
  svvm-core inspect IN
  svvm-core caption IN OUT TRACK_ID CLIP_ID START DURATION TEXT
  svvm-core keyframe IN OUT CLIP_ID PROPERTY FRAME VALUE
  svvm-core sample IN CLIP_ID FRAME

IN and OUT are project JSON files. OUT must not exist. New projects start with track 1.
Edits and samples use the selected scene and absolute timeline frames.
PROPERTY: x, y, z, scale, rotation, opacity. Inspect and sample print JSON.";

const PROPERTIES: [(&str, TransformProperty); 6] = [
    ("x", TransformProperty::PositionX),
    ("y", TransformProperty::PositionY),
    ("z", TransformProperty::PositionZ),
    ("scale", TransformProperty::Scale),
    ("rotation", TransformProperty::Rotation),
    ("opacity", TransformProperty::Opacity),
];

type Result<T, E = Box<dyn Error>> = std::result::Result<T, E>;

fn text(arg: &OsStr) -> Result<&str> {
    arg.to_str().ok_or_else(|| "Expected UTF-8 text".into())
}

fn number<T: FromStr>(arg: &OsStr) -> Result<T> {
    let value = text(arg)?;
    value.parse().map_err(|_| format!("Invalid number: {value}").into())
}

fn save(project: &Project, output: &OsStr) -> Result<()> {
    let path = Path::new(output);
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case(OsStr::new("ymmp"))) {
        return Err("Use a JSON output path, not .ymmp".into());
    }
    let canonical = project_for_save(project, project.selected_timeline_index);
    canonical.validate()?;
    // Project::save replaces its destination; this CLI only creates new files.
    let file = File::create_new(path).map_err(|e| format!("Cannot create {}: {e}", path.display()))?;
    let mut writer = BufWriter::new(file);
    let result = serde_json::to_writer_pretty(&mut writer, &*canonical)
        .map_err(io::Error::other)
        .and_then(|_| writer.flush());
    if result.is_err() {
        drop(writer);
        let _ = fs::remove_file(path);
    }
    result.map_err(Into::into)
}

fn run(args: &[OsString], mut out: impl Write) -> Result<()> {
    let Some((command, args)) = args.split_first() else { return Err(USAGE.into()) };
    match (text(command)?, args) {
        ("--help" | "-h", []) => writeln!(out, "{USAGE}")?,
        ("new", [output, title, width, height, fps]) => {
            let project = empty_timeline(
                text(title)?.into(), [number(width)?, number(height)?], [number(fps)?, 1],
                0xff00_0000, 48_000,
            );
            save(&project, output)?;
        }
        ("validate", [input]) => {
            Project::load(Path::new(input))?;
            writeln!(out, "OK")?;
        }
        ("inspect", [input]) => {
            let project = Project::load(Path::new(input))?;
            serde_json::to_writer_pretty(&mut out, &project)?;
            writeln!(out)?;
        }
        ("caption", [input, output, track, id, start, duration, caption]) => {
            let mut project = Project::load(Path::new(input))?;
            restore_active_scene(&mut project);
            let track_id: u64 = number(track)?;
            let target = project.tracks.iter().find(|t| t.id == track_id)
                .ok_or_else(|| format!("Track {track_id} not found"))?;
            if !target.kind.accepts(ClipKind::Text) {
                return Err(format!("Track {track_id} does not accept captions").into());
            }
            let caption = text(caption)?;
            if caption.trim().is_empty() {
                return Err("Caption must not be blank".into());
            }
            let clip = clip(number(id)?, caption, number(start)?, number(duration)?, ClipKind::Text);
            History::default().execute(&mut project, EditCommand::AddClip { track_id, clip })?;
            save(&project, output)?;
        }
        ("keyframe", [input, output, id, property, frame, value]) => {
            let mut project = Project::load(Path::new(input))?;
            restore_active_scene(&mut project);
            let name = text(property)?;
            let (_, property) = PROPERTIES.into_iter().find(|(key, _)| name.eq_ignore_ascii_case(key))
                .ok_or_else(|| format!("Unknown property: {name}\n{USAGE}"))?;
            History::default().execute(&mut project, EditCommand::SetKeyframe {
                clip_id: number(id)?, property, frame: number(frame)?, value: Some(number(value)?),
            })?;
            save(&project, output)?;
        }
        ("sample", [input, id, frame]) => {
            let mut project = Project::load(Path::new(input))?;
            restore_active_scene(&mut project);
            let clip_id: u64 = number(id)?;
            let frame: u64 = number(frame)?;
            let item = project.tracks.iter().flat_map(|t| &t.clips).find(|c| c.id == clip_id)
                .ok_or_else(|| format!("Clip {clip_id} not found"))?;
            let mut sample = serde_json::json!({"clip_id": clip_id, "frame": frame});
            for (name, property) in PROPERTIES {
                sample[name] = item.value_at(property, frame).into();
            }
            writeln!(out, "{sample}")?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(&env::args_os().skip(1).collect::<Vec<_>>(), io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("svvm-core: {error}");
            ExitCode::FAILURE
        }
    }
}

#[test]
fn author_and_sample_without_overwriting_input() -> Result<()> {
    let dir = env::temp_dir().join(format!("svvm-core-{}", std::process::id()));
    fs::create_dir(&dir)?;
    #[cfg(all(unix, not(target_os = "macos")))]
    let name = <OsString as std::os::unix::ffi::OsStringExt>::from_vec(b"new-\xff.json".to_vec());
    // APFS rejects invalid UTF-8 filenames.
    #[cfg(any(not(unix), target_os = "macos"))]
    let name = "新規プロジェクト.json";
    let a = dir.join(name).into_os_string();
    let b = dir.join("caption.json").into_os_string();
    let c = dir.join("animated.json").into_os_string();
    run(&["new".into(), a.clone(), "Demo".into(), "640".into(), "480".into(), "30".into()], io::sink())?;
    run(&["caption".into(), a, b.clone(), "1".into(), "7".into(), "10".into(), "30".into(), "字幕".into()], io::sink())?;
    let key = |output| ["keyframe".into(), b.clone(), output, "7".into(), "z".into(), "20".into(), "-50".into()];
    assert!(run(&key(b.clone()), io::sink()).is_err());
    run(&key(c.clone()), io::sink())?;
    for (path, expected) in [(b, 0.0), (c, -50.0)] {
        let mut out = Vec::new();
        run(&["sample".into(), path, "7".into(), "20".into()], &mut out)?;
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&out)?["z"], expected);
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}
