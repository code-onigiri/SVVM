use super::*;
use svvm_core::standard::grading;
use std::{
    fs,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

struct Fixture(std::path::PathBuf);
impl Fixture {
    fn png() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!(
            "svvm-standard-{}-{}.png",
            std::process::id(),
            NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
        ));
        let output = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-threads",
                "1",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=40x32",
                "-frames:v",
                "1",
                "-threads:v",
                "1",
                "-n",
            ])
            .arg(&path)
            .output()
            .map_err(|e| format!("could not start ffmpeg: {e}"))?;
        if !output.status.success() {
            return Err(format!("ffmpeg PNG fixture: {}", stderr(&output)));
        }
        Ok(Self(path))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn stderr(output: &Output) -> String {
    let message = String::from_utf8_lossy(&output.stderr);
    let mut end = message.len().min(1600);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message[..end].trim().to_owned()
}

fn ffmpeg(args: &[&str], graph: &str) -> Result<Vec<u8>, String> {
    use std::io::Write as _;
    let mut child = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-filter_complex_threads", "1"])
        .args(args)
        .args(["-/filter_complex", "/dev/stdin"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .args(["-map", if graph.contains("[v]") { "[v]" } else { "[a]" }])
        .args(["-frames:v", "2", "-t", "0.12"])
        .args(["-f", if graph.contains("[v]") { "rawvideo" } else { "s16le" }, "-"])
        .spawn()
        .map_err(|e| format!("could not start ffmpeg: {e}"))?;
    child.stdin.take().unwrap().write_all(graph.as_bytes()).map_err(|e| e.to_string())?;
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(stderr(&output));
    }
    if output.stdout.is_empty() {
        return Err(format!("ffmpeg produced empty output; {}", stderr(&output)));
    }
    Ok(output.stdout)
}

fn swap_cube(dir: &std::path::Path) -> String {
    let path = dir.join("it's [赤],blue.cube");
    fs::write(&path, "LUT_3D_SIZE 2\n0 0 0\n0 0 1\n0 1 0\n0 1 1\n1 0 0\n1 0 1\n1 1 0\n1 1 1\n").unwrap();
    path.into_os_string().into_string().unwrap()
}

#[test]
fn lut3d_mixes_rgb_preserves_alpha_and_rejects_invalid_tables() {
    let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("lut.png")).unwrap();
    let project = Project::sample();
    let clip = crate::document::clip(1, "lut", 0, 3, ClipKind::Image);
    let mut effect = ENTRIES.iter().find(|e| e.name == grading::ID).unwrap().create();
    effect.text = swap_cube(&assets.0);
    let render = |effect: &Effect| {
        let source = ClipEffect::Standard(Box::new(effect.clone()));
        let mut graph = String::from("[0:v]format=rgba,");
        video(&mut graph, &mut Draw::default(), &source, effect, &project, &clip, None, 1., 0, &assets.0)?;
        graph.push_str("format=rgba[v]");
        ffmpeg(&["-f", "lavfi", "-i", "color=0x2040c080:s=4x4:r=25,format=rgba", "-pix_fmt", "rgba"], &graph)
    };
    for (strength, interpolation, rgb) in [
        (0., 2., [32, 64, 192]),
        (25., 1., [72, 64, 152]),
        (100., 2., [192, 64, 32]),
        (100., 0., [255, 0, 0]),
    ] {
        effect.values = vec![strength, interpolation];
        let pixels = render(&effect).unwrap();
        for pixel in pixels.chunks_exact(4) {
            assert_eq!(pixel[3], 128);
            assert!(pixel.iter().zip(rgb).all(|(&a, b)| a.abs_diff(b) <= 1), "{strength}%: {pixel:?}");
        }
    }
    fs::write(&effect.text, "LUT_1D_SIZE 2\n0 0 0\n1 1 1\n").unwrap();
    assert!(render(&effect).unwrap_err().contains("LUT_3D_SIZE"));
    fs::write(&effect.text, "LUT_3D_SIZE 2\n0 0 0\n").unwrap();
    assert!(render(&effect).is_err());
}

#[test]
fn tiled_media_repeats_across_the_canvas() {
    let fixture = Fixture::png().unwrap();
    let assets = crate::export::TemporaryAssets::create(&fixture.0).unwrap();
    let path = assets.0.join("it's [赤],素材.png");
    fs::rename(&fixture.0, &path).unwrap();
    let mut project = Project::sample();
    project.width = 80;
    project.height = 64;
    project.background_argb = 0xff000000;
    project.tracks.truncate(1);
    for name in ["TextureEffect", "BackgroundImageEffect"] {
        let mut clip = crate::document::clip(1, "texture", 0, 1, ClipKind::Image);
        clip.shape = Some(crate::document::Shape { width: 80., height: 64., ..Default::default() });
        let mut effect = ENTRIES.iter().find(|entry| entry.name == name).unwrap().create();
        effect.text = path.to_string_lossy().into_owned();
        effect.values[0] = -216.;
        if name == "TextureEffect" {
            effect.values[2] = 12.;
            effect.values[3] = 35.;
        } else {
            clip.shape.as_mut().unwrap().width = 8.;
            clip.shape.as_mut().unwrap().height = 8.;
            effect.values[3] = 12.;
            effect.values[5..9].fill(28.);
        }
        clip.effects = vec![ClipEffect::Standard(Box::new(effect))];
        project.tracks[0].clips = vec![clip];
        let output = assets.0.join("still.png");
        crate::export::render_preview_frame(&project, 0, &output, false).unwrap();
        let pixels = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&output)
            .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]).output().unwrap();
        assert!(pixels.status.success());
        for i in [12*80+18, 50*80+60] {
            let rgb = &pixels.stdout[i*3..i*3+3];
            assert!(rgb[0] > 230 && rgb[1] < 20 && rgb[2] < 20, "{name} {rgb:?}");
        }
    }
}

#[test]
fn texture_video_wraps_reverse_offset_and_freeze() {
    let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("texture.mp4")).unwrap();
    let path = assets.0.join("texture.mkv");
    assert!(Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",
        "nullsrc=s=16x16:r=4:d=1,geq=lum='32+N*56':cb=128:cr=128", "-c:v","ffv1"]).arg(&path).status().unwrap().success());
    let mut project = Project::sample();
    project.width = 32;
    project.height = 32;
    project.frame_rate_num = 4;
    project.tracks.truncate(1);
    for (rate, offset, expected) in [(-100., 0., [0,3,2,1,0]), (100., -0.25, [3,0,1,2,3]), (0., 1.5, [2;5])] {
        let mut clip = crate::document::clip(1, "pattern", 1, 5, ClipKind::Image);
        clip.shape = Some(crate::document::Shape { width: 32., height: 32., ..Default::default() });
        let mut effect = ENTRIES.iter().find(|entry| entry.name == "TextureEffect").unwrap().create();
        effect.text = path.to_string_lossy().into_owned();
        effect.values[4] = rate;
        effect.values[5] = offset;
        clip.effects = vec![ClipEffect::Standard(Box::new(effect))];
        project.tracks[0].clips = vec![clip];
        let movie = assets.0.join(format!("test{rate}.mp4"));
        crate::export::export_project(&project, &movie, crate::export::ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 64 }).unwrap();
        let pixels = Command::new("ffmpeg").args(["-v","error","-i"]).arg(movie)
            .args(["-f","rawvideo","-pix_fmt","gray","pipe:1"]).output().unwrap();
        assert_eq!(pixels.stdout.len(), 6*1024);
        for (i, frame) in expected.into_iter().enumerate() {
            let value = pixels.stdout[(i+1)*1024+16*32+16];
            assert!(value.abs_diff(19+65*frame) < 8, "{rate}% frame {i}: {value}");
        }
    }
}

#[test]
fn every_standard_effect_renders_and_roundtrips_natively() {
    let mut failures = Vec::new();
    let entries = &*ENTRIES;
    let ids = entries.iter().map(|e| &e.name).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), entries.len(), "ambiguous effect identifiers");

    let fixture = Fixture::png().unwrap();
    let assets = crate::export::TemporaryAssets::create(&fixture.0).unwrap();
    let shader_file = Fixture(fixture.0.with_extension("hlsl"));
    fs::write(&shader_file.0, shader::DEFAULT).unwrap();
    let cube = swap_cube(&assets.0);
    let mut project = Project::sample();
    project.width = 40;
    project.height = 32;
    project.frame_rate_num = 25;
    project.frame_rate_den = 1;
    let mut clip = crate::document::clip(18, "input", 0, 3, ClipKind::Image);

    fixtures::for_each_variant(&cube, |mut effect, source, variant| {
        let entry = effect.entry;
        let native = serde_json::to_vec(&source).and_then(|bytes| serde_json::from_slice::<ClipEffect>(&bytes));
        if native.as_ref().ok() != Some(&source) {
            failures.push(format!("{} native roundtrip: {:?}", entry.name, native.err()));
        }
        if entry.audio() {
            let mut filters = String::new();
            match audio(&mut filters, &source, &effect, &project, 0, 0.12, 0., true, 0) {
                Err(error) => failures.push(format!("{} render: {error}", entry.name)),
                Ok(()) => {
                    let graph = format!("[0:a]anull{filters}[a]");
                    match ffmpeg(
                        &["-f", "lavfi", "-i", "aevalsrc=0.2*sin(2*PI*440*t)|0.1*cos(2*PI*220*t):s=48000:d=0.12"],
                        &graph,
                    ) {
                        Ok(_) => {}
                        Err(error) => failures.push(format!("{} FFmpeg: {error}", entry.name)),
                    }
                }
            }
        } else {
            if entry.spec.id == "HlslPixelShaderFileEffect" {
                effect.text = shader_file.0.to_string_lossy().into_owned();
            } else if entry.spec.file && entry.spec.id != grading::ID && (entry.spec.id != "GradientMapEffect" || variant == 0) {
                effect.text = fixture.0.to_string_lossy().into_owned();
            }
            let mut filters = String::new();
            clip.effects = vec![source];
            let mut draw = Draw::default();
            match video(&mut filters, &mut draw, &clip.effects[0], &effect, &project, &clip, None, 1., 0, &assets.0) {
                Err(error) => failures.push(format!("{} render: {error}", entry.name)),
                Ok(_) => {
                    draw.rotate(&mut filters);
                    let (x, y) = draw.place("0".into(), "0".into(), 1., "t");
                    let graph = format!(
                        "[0:v]format=rgba,split[canvas][item];[item]{filters}format=rgba[processed];[canvas][processed]overlay=x='{x}':y='{y}':format=rgb[v]"
                    );
                    match ffmpeg(
                        &["-f", "lavfi", "-i", "testsrc2=size=40x32:rate=25:duration=0.12", "-pix_fmt", "rgba"],
                        &graph,
                    ) {
                        Ok(_) => {}
                        Err(error) => failures.push(format!("{} FFmpeg: {error}", entry.name)),
                    }
                }
            }
        }
    });
    assert!(failures.is_empty(), "standard effect failures:\n{}", failures.join("\n"));
}
