use super::*;
use crate::{clip_template::Template, scene_template};

pub(super) fn register(list: &mut Vec<Value>) {
    add(
        list,
        "svvm_list_files",
        "List non-hidden workspace files and folders. Supply folder to browse a subdirectory.",
        &["folder?"],
    );
    add(
        list,
        "svvm_create",
        "New project with track 1. Defaults: 1920x1080, 30 fps; width and height must be even. Background is #RRGGBB or #AARRGGBB.",
        &[
            "output",
            "title",
            "width?",
            "height?",
            "fps?",
            "fps_den?",
            "background?",
        ],
    );
    add(
        list,
        "svvm_inspect",
        "List scene, track and clip IDs, timings and properties, or inspect .ymmp compatibility.",
        &["project"],
    );
    add(
        list,
        "svvm_get_clip",
        "Read the full native clip including effect stack, animation, styling and media.",
        &["project", "scene?", "clip_id"],
    );
    add(
        list,
        "svvm_import_ymmp",
        "Convert a supported YMM4 project to new SVVM JSON with local media.",
        &["project", "output"],
    );
    add(
        list,
        "svvm_set_ymmp_text",
        "Copy a .ymmp, changing only one TextItem by zero-based scene and item index. Keep input and output beside each other.",
        &["project", "output", "scene?", "index", "text"],
    );
    add(
        list,
        "svvm_extract_scene",
        "Export a standalone scene without nested references as a new project.",
        &["project", "output", "scene?"],
    );
    add(
        list,
        "svvm_save_template",
        "Capture clips by IDs to a new .svvmt template.",
        &["project", "output", "scene?", "ids"],
    );
    add(
        list,
        "svvm_insert_template",
        "Insert a .svvmt template as new tracks at frame.",
        &["project", "output", "scene?", "template", "frame"],
    );
    add(
        list,
        "svvm_apply_template_effects",
        "Append effects from .svvmt to selected clips. Set after=true for transition output side.",
        &["project", "output", "scene?", "template", "ids", "after?"],
    );
    add(
        list,
        "svvm_save_scene_template",
        "Save a scene and its nested scene dependencies to a .svvms template.",
        &["project", "output", "scene?"],
    );
    add(
        list,
        "svvm_insert_scene_template",
        "Insert .svvms and its nested scenes after the selected scene.",
        &["project", "output", "template"],
    );
    add(
        list,
        "svvm_batch",
        "Apply 1–100 project edits in order and save once. steps: [{name:'svvm_add_text',arguments:{track_id:1,frame:0,duration:90,text:'Hi'}}]. Omit project/output in each step. No exports, file generation, nested batches or speech tools.",
        &["project", "output", "steps"],
    );
}

pub(super) fn create(args: &Value) -> Result<Project, String> {
    let (dimensions, fps, background) = video(args)?;
    Ok(crate::empty_timeline(
        text(args, "title").into(),
        dimensions,
        fps,
        background,
        document::DEFAULT_AUDIO_SAMPLE_RATE,
    ))
}

pub(super) fn video(args: &Value) -> Result<([u32; 2], [u32; 2], u32), String> {
    let size = |key: &str, default| {
        u32::try_from(args[key].as_u64().unwrap_or(default)).map_err(|_| format!("Invalid {key}"))
    };
    let dimensions = [size("width", 1920)?, size("height", 1080)?];
    crate::workspace::validate_video_size(dimensions)?;
    let fps = [size("fps", 30)?, size("fps_den", 1)?];
    if fps[1] == 0 || fps[0] < fps[1] || u64::from(fps[0]) > 240 * u64::from(fps[1]) {
        return Err("Frame rate must be 1–240 fps".into());
    }
    let background = ymmp::parse_argb_hex(args["background"].as_str().unwrap_or("#000000"))
        .ok_or("Invalid background color")?;
    Ok((dimensions, fps, background))
}

pub(super) fn call(name: &str, root: &Path, args: &Value, project: &mut Project) -> Result<Value, String> {
    let index = args["scene"].as_u64().unwrap_or(0) as usize;
    let out = || root.join(text(args, "output"));
    let ids = || {
        args["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_u64().unwrap())
            .collect()
    };
    let template = || input(root, text(args, "template"));
    match name {
        "svvm_list_files" => workspace::files(root, args),
        "svvm_inspect" => Ok(inspect(project)),
        "svvm_get_clip" => {
            let clip = scene_mut(project, args)?
                .tracks
                .iter()
                .flat_map(|t| &t.clips)
                .find(|c| c.id == number(args, "clip_id"))
                .ok_or("Clip not found")?;
            serde_json::to_value(clip).map_err(|e| e.to_string())
        }
        "svvm_extract_scene" => {
            *project = std::mem::replace(project, blank()).take_scene(index)?;
            project.selected_timeline_index = 0;
            Ok(json!({}))
        }
        "svvm_save_template" => {
            let captured = Template::capture(scene_mut(project, args)?, &ids())?;
            publish(&out(), |p| captured.save(p))
        }
        "svvm_save_scene_template" => {
            let captured = scene_template::capture(project, 0, index)?;
            publish(&out(), |p| scene_template::save(captured, p))
        }
        "svvm_insert_template" => {
            let scene = scene_mut(project, args)?;
            let tracks = Template::load(&template()?)?.place(scene, number(args, "frame"))?;
            scene.execute(EditCommand::AddTracks { tracks })?;
            Ok(json!({}))
        }
        "svvm_apply_template_effects" => {
            use document::TransitionSide;
            let side = if args["after"] == true {
                TransitionSide::After
            } else {
                TransitionSide::Before
            };
            let scene = scene_mut(project, args)?;
            Template::read(&template()?)?.effects(scene, side)?.paste(
                scene,
                &mut Default::default(),
                &ids(),
                side,
                true,
            )?;
            Ok(json!({}))
        }
        "svvm_insert_scene_template" => {
            let scenes = scene_template::load(&template()?)?;
            crate::restore_active_scene(project);
            let count = crate::insert_scene_template(project, &mut Default::default(), scenes)?;
            let active = project.selected_timeline_index;
            crate::switch_project_scene(project, active, 0);
            Ok(json!({"inserted":count}))
        }
        _ => Err("Unknown project operation".into()),
    }
}
