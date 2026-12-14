use super::*;
use crate::{document::ClipEffect, ymmp_effects};
use serde_json::json;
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

fn ffmpeg(args: &[&str], graph: &str) -> Result<(), String> {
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
    Ok(())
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
fn every_standard_effect_renders_and_roundtrips() {
    let mut failures = Vec::new();
    let entries = &*ENTRIES;
    let ids = entries.iter().map(|e| &e.name).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), entries.len(), "ambiguous effect identifiers");

    let fixture = Fixture::png().unwrap();
    let assets = crate::export::TemporaryAssets::create(&fixture.0).unwrap();
    let shader_file = Fixture(fixture.0.with_extension("hlsl"));
    fs::write(&shader_file.0, shader::DEFAULT).unwrap();
    let mut project = Project::sample();
    project.width = 40;
    project.height = 32;
    project.frame_rate_num = 25;
    project.frame_rate_den = 1;
    let mut clip = crate::document::clip(18, "input", 0, 3, ClipKind::Image);

    for entry in entries {
        let variants = match entry.name.as_str() {
            "DisplacementMapEffect" => 4,
            "ChromaKeyEffect2" | "NoiseColorShiftEffect" | "NoiseDisplacementMapEffect" => 3,
            "GradientMapEffect" | "GradientEffect" | "MeshDeformationEffect" | "RotateEffect" | "CameraFovEffect" => 2,
            _ => 1,
        };
        for variant in 0..variants {
            let mut effect = entry.create();
            match entry.name.as_str() {
            "HlslPixelShaderCodeEffect" => effect.text = "float4 main() { float4 color = InputTexture.Sample(InputSampler, uv.xy); return float4(1.0-color.r, color.g, value0, color.a); }".into(),
            "Audio.PitchEffect" => effect.values[1]=125.,
            "Audio.TimeStretchEffect" | "Audio.PlaybackRateEffect" => effect.values[0]=80.,
            "ParticleOutputEffect" => effect.values[2] = 0.3,
            "MotionTrackingEffect" => effect.text = json!({"Rects":[{"Left":0,"Top":1,"Right":10,"Bottom":10},{"Left":3,"Top":2,"Right":14,"Bottom":15}]}).to_string(),
            "MeshDeformationEffect"=>effect.values[1]=3.,
            "RandomDuplicatorEffect"=>{effect.values[0]=3.;effect.values[1]=10.;},
            "DrawLazyEffectEffect" => effect.values.fill(1.),
            "ZoomEffect" => {effect.values[0]=150.;effect.values[3]=1.;},
            "RotateEffect"=>effect.values[2]=30.,
            "DrawPositionEffect"|"ArcBendEffect"|"InOutMoveEffect"|"HightlightsAndShadowsEffect"=>effect.values[0]=10.,
            "NoiseDisplacementMapEffect"|"NoiseColorShiftEffect"|"DisplacementMapEffect"=>effect.values[1]=5.,
            "BackgroundImageEffect"=>effect.values[5]=3.,
            "TextureEffect"=>effect.values[6]=1.,
            _=>{}
        }
            match entry.name.as_str() {
                "ChromaKeyEffect2" => effect.values[0] = (variant + 2) as f32,
                "DisplacementMapEffect" => {
                    effect.values[0] = (variant % 3) as f32;
                    effect.values[6] = (variant == 3) as u8 as f32;
                    if variant == 1 {
                        effect.values[1] = 0.;
                        effect.values[7] = 125.;
                        effect.values[12] = 2.;
                    }
                    if variant == 2 {
                        effect.values[1] = 0.;
                        effect.values[11] = 15.;
                    }
                }
                "NoiseColorShiftEffect" | "NoiseDisplacementMapEffect" => {
                    effect.values[0] = variant as f32;
                    if variant == 1 {
                        effect.values[1] = 125.;
                        effect.values[2] = 100.;
                    }
                }
                "GradientMapEffect" if variant == 1 => {
                    effect.map_stops = stop_text(&[(0.,0xff000000), (0.5,0xff00ff00), (1.,0xffffffff)]);
                    effect.values[1] = 3.;
                }
                "GradientEffect" if variant == 1 => {
                    effect.text =
                        stop_text(&[(0., 0xff000000), (0.3, 0x8800ff00), (0.7, 0xffff0000), (1., 0xffffffff)]);
                }
                "MeshDeformationEffect" if variant == 1 => {
                    effect.mesh_size = Some([3, 3]);
                    effect.values = vec![0.; 19];
                    effect.values[9] = 3.;
                    effect.values[18] = 2.;
                }
                "RotateEffect" => {
                    effect.values[0] = 20.;
                    effect.values[3] = variant as f32;
                }
                "CameraFovEffect" => {
                    effect.values[0] = variant as f32;
                    effect.values[1] = 2.;
                }
                "CameraPositionEffect" => effect.values[0] = 2.,
                "CameraLookAtEffect" => effect.values[3] = 8.,
                _ => {}
            }
            let mut source = ClipEffect::Standard(Box::new(effect.clone()));
            if matches!(entry.spec.id, "FlangerEffect" | "AutoWahEffect" | "PhaserEffect" | "WahWahEffect" | "RobotEffect") {
                source.set_channel(0, [(0,100.),(3,0.)].map(|(frame,value)| crate::document::Keyframe {
                    frame, value, interpolation: crate::document::InterpolationMode::Linear
                }).into());
            }
            let native = serde_json::to_vec(&source).and_then(|bytes| serde_json::from_slice::<ClipEffect>(&bytes));
            if native.as_ref().ok() != Some(&source) {
                failures.push(format!("{} native roundtrip: {:?}", entry.name, native.err()));
            }
            let encoded = ymmp_effects::encode_for_clip(&[source.clone()], "standard test", 0, 3, &[], 25);
            match encoded {
                Ok((audio, video)) => {
                    let item = json!({"AudioEffects": audio, "VideoEffects": video});
                    let namespace = match entry.name.as_str() {
                        "ParticleOutputEffect" => Some("ParticleOutput"),
                        "PageTurnEffect" => Some("PageTurn"),
                        "CameraShakeEffect" => Some("CameraShake"),
                        "GradientMapEffect" => Some("GradientMap.Effect"),
                        _ => None,
                    };
                    if let Some(ns) = namespace {
                        assert_eq!(item["VideoEffects"][0]["$type"], format!(
                            "YukkuriMovieMaker.Plugin.Community.Effect.Video.{ns}.{}, YukkuriMovieMaker.Plugin.Community", entry.name));
                    }
                    match ymmp_effects::decode_for_clip(&item, ClipKind::Video, "standard test", 0, 3, 25, &[]) {
                        Ok(decoded) if decoded.len() == 1 && decoded[0] == source => {}
                        Ok(decoded) => {
                            failures.push(format!("{} YMMP roundtrip changed effect: {decoded:?}", entry.name))
                        }
                        Err(error) => failures.push(format!("{} YMMP decode: {error}", entry.name)),
                    }
                }
                Err(error) => failures.push(format!("{} YMMP encode: {error}", entry.name)),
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
                            Ok(()) => {}
                            Err(error) => failures.push(format!("{} FFmpeg: {error}", entry.name)),
                        }
                    }
                }
            } else {
                if entry.spec.id == "HlslPixelShaderFileEffect" {
                    effect.text = shader_file.0.to_string_lossy().into_owned();
                } else if entry.spec.file && (entry.spec.id != "GradientMapEffect" || variant == 0) {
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
                            Ok(()) => {}
                            Err(error) => failures.push(format!("{} FFmpeg: {error}", entry.name)),
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "standard effect failures:\n{}", failures.join("\n"));
}
