//! Original Rust adapter for region-based Spine JSON. No Spine runtime or sample
//! assets are linked, copied or redistributed. Model rights remain with authors.
mod atlas;
mod model;

use crate::Gallery;
use gpui::{Context, Window, PathPromptOptions, PromptLevel};
use serde_json::Value;
use std::{collections::HashMap, fs, io::{Read, Write}, path::Path, process::{Command, Stdio}};
use tiny_skia::Pixmap;
const FPS: u32 = 30;

fn read_bytes(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() { return Err("not a regular file".into()); }
    let mut buf = Vec::new();
    file.take(limit+1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if buf.len() as u64 > limit { return Err(format!("file too large: {}",path.display())); }
    Ok(buf)
}
fn read_text(path: &Path) -> Result<String,String> {
    String::from_utf8(read_bytes(path,16 << 20)?).map_err(|e| e.to_string())
}
fn skeleton(path: &Path) -> Result<Value, String> {
    serde_json::from_str(read_text(path)?.trim_start_matches('\u{feff}')).map_err(|e| format!("{}: {e}", path.display()))
}
fn choices(raw: &Value) -> Result<[Vec<String>;2],String> {
    let animations: Vec<_> = raw["animations"].as_object().ok_or("no animations")?.keys().cloned().collect();
    if animations.is_empty() { return Err("no animations".into()); }
    let mut skins: Vec<_> = model::skins(raw)?.into_keys().map(str::to_owned).collect();
    skins.sort_by(|a,b| (a != "default",a).cmp(&(b != "default",b)));
    Ok([animations, skins])
}

fn render(raw: &Value, atlas_path: &Path, animation: &str, skin: &str, output: &Path) -> Result<(),String> {
    if !output.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mov")) { return Err("output must be a new .mov file".into()); }
    let atlas = atlas::load(atlas_path)?;
    let model = model::Model::load(raw,&atlas,animation,skin)?;
    let mut canvas = model.canvas()?;
    let size = format!("{}x{}",canvas.image.width(),canvas.image.height());
    let file = fs::File::create_new(output).map_err(|e| format!("{}: {e}",output.display()))?;
    let result = (|| {
        // File-backed stdout keeps FFmpeg away from user-controlled filenames.
        let mut child = Command::new("ffmpeg").args(["-nostdin","-v","error","-f","rawvideo","-pixel_format","rgba","-video_size",&size,
            "-framerate",&FPS.to_string(),"-i","pipe:0","-an","-c:v","qtrle","-pix_fmt","argb","-f","mov","-movflags","frag_keyframe+empty_moov","pipe:1"])
            .stdin(Stdio::piped()).stdout(file).spawn().map_err(|e| format!("FFmpeg: {e}"))?;
        let mut input = child.stdin.take().unwrap();
        let written = (0..model.frames).try_for_each(|frame| {
            canvas.draw(&model,frame);
            // tiny-skia uses premultiplied RGBA; qtrle expects straight alpha.
            for pixel in canvas.image.data_mut().chunks_exact_mut(4) {
                let a = pixel[3] as u32;
                if a != 0 && a != 255 {
                    for c in &mut pixel[..3] { *c = ((*c as u32*255+a/2)/a).min(255) as u8; }
                }
            }
            input.write_all(canvas.image.data())
        });
        drop(input);
        let status = child.wait().map_err(|e| e.to_string())?;
        if !status.success() { return Err(format!("FFmpeg failed: {status}")); }
        written.map_err(|e| e.to_string())
    })();
    if result.is_err() { let _ = fs::remove_file(output); }
    result
}

pub(super) fn open(view: &mut Gallery, window: &mut Window, cx: &mut Context<Gallery>) {
    let picker = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false,
        prompt: Some("Spine JSON を選択（同名の .atlas が必要）".into()) });
    let (tx,rx) = async_channel::bounded(1);
    crate::media_import::import_paths(view,None,None,async move { rx.recv().await.unwrap_or_else(|_| Ok(Vec::new())) },cx);
    cx.spawn_in(window, async move |this,cx| {
        let Ok(Ok(Some(mut paths))) = picker.await else { return };
        let Some(path) = paths.pop() else { return };
        let atlas = path.with_extension("atlas");
        let name = path.with_extension("mov");
        let parsed = cx.background_executor().spawn(async move {
            let raw = skeleton(&path)?;
            choices(&raw).map(|choices| (raw,choices))
        }).await;
        let (raw,lists) = match parsed {
            Ok(data) => data,
            Err(e) => { let _ = tx.send(Err(e)).await; return; }
        };
        let mut selected = Vec::new();
        for (label,list) in ["アニメーション","スキン"].into_iter().zip(lists) {
            let mut start = 0;
            loop {
                let end = (start+5).min(list.len());
                let mut buttons: Vec<_> = list[start..end].iter().map(String::as_str).collect();
                if list.len() > 5 { buttons.push("次の候補"); }
                buttons.push("キャンセル");
                let Ok(prompt) = this.update_in(cx,|_,window,cx| window.prompt(PromptLevel::Info,
                    &format!("Spine: {label}を選択"),Some("FFmpeg で透過 MOV を保存し、タイムラインに追加します。"),&buttons,cx)) else { return };
                let Ok(index) = prompt.await else { return };
                if index < end-start { selected.push(list[start+index].clone()); break; }
                if index == end-start && list.len() > 5 { start = end % list.len(); } else { return; }
            }
        }
        let Ok(save) = this.update_in(cx,|_,_,cx| cx.prompt_for_new_path(name.parent().unwrap_or(Path::new(".")), name.file_name().and_then(|n| n.to_str()))) else { return };
        let Ok(Ok(Some(output))) = save.await else { return };
        let result = cx.background_executor().spawn(async move {
            render(&raw,&atlas,&selected[0],&selected[1],&output).map(|_| vec![output])
        }).await;
        let _ = tx.send(result).await;
    }).detach();
}

pub(crate) fn cli(args: &[std::ffi::OsString]) -> Result<(),String> {
    match args {
        [flag,dir] if flag == "--spine-fixture" => fixture(Path::new(dir)),
        [flag,input,atlas,animation,output,rest @ ..] if flag == "--spine-render" && rest.len() <= 1 => {
            let raw = skeleton(Path::new(input))?;
            let skin = match rest.first() {
                Some(s) => s.to_str().ok_or("invalid skin name")?.to_owned(),
                None => choices(&raw)?[1][0].clone(),
            };
            render(&raw,Path::new(atlas),animation.to_str().ok_or("invalid animation name")?,&skin,Path::new(output))
        }
        _ => Err("--spine-render MODEL.json ATLAS ANIMATION NEW.mov [SKIN] | --spine-fixture NEW_DIR".into()),
    }
}

fn fixture(dir: &Path) -> Result<(),String> {
    let json = serde_json::json!({
        "skeleton":{"spine":"4.2.0"},
        "bones":[{"name":"root"},{"name":"arm","parent":"root","x":8}],
        "slots":[{"name":"flag","bone":"arm","attachment":"banner"}],
        "skins":[{"name":"default","attachments":{"flag":{"banner":{"path":"stripe","width":48,"height":24,"x":24}}}}],
        "animations":{"wave":{"bones":{"root":{"translate":[{"x":0},{"time":1,"x":80}]},
            "arm":{"rotate":[{"value":0},{"time":0.5,"value":90},{"time":1,"value":0}]}}}}
    });
    let mut png = Pixmap::new(48,24).unwrap();
    for (i,p) in png.pixels_mut().iter_mut().enumerate() {
        *p = if i < 48*12 { tiny_skia::ColorU8::from_rgba(240,64,32,255) } else { tiny_skia::ColorU8::from_rgba(20,96,220,192) }.premultiply();
    }
    let bytes = png.encode_png().map_err(|e| e.to_string())?;
    fs::create_dir(dir).map_err(|e| e.to_string())?;
    let result = fs::write(dir.join("flag.png"),bytes)
        .and_then(|_| fs::write(dir.join("flag.atlas"),"flag.png\nsize: 48,24\nfilter: Linear,Linear\nstripe\nbounds: 0,0,48,24\n"))
        .and_then(|_| fs::write(dir.join("flag.json"),json.to_string()));
    if result.is_err() {
        for file in ["flag.png","flag.atlas","flag.json"] { let _ = fs::remove_file(dir.join(file)); }
        let _ = fs::remove_dir(dir);
    }
    result.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
