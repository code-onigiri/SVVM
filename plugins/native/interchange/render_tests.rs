use crate::document::{Clip, ClipKind, Project, Shape, ShapeKind, Track, TrackKind};
use crate::export::{TemporaryAssets, ExportSettings, render_preview_frame, export_project};
use std::{fs, path::Path, process::Command};

fn test_track(id: u64, kind: TrackKind, clips: Vec<Clip>) -> Track {
    Track {
        id,
        name: format!("track-{id}"),
        kind,
        visible: true,
        muted: false,
        volume: 100.0,
        color_argb: crate::document::DEFAULT_TRACK_COLOR,
        audio: Default::default(),
        clips,
    }
}

fn gray_pixels(path: &Path) -> Vec<u8> {
    let raw = Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
        .args(["-f","rawvideo","-pix_fmt","gray","pipe:1"]).output().unwrap();
    assert!(raw.status.success(), "{}", String::from_utf8_lossy(&raw.stderr));
    raw.stdout
}

#[test]
fn ymmp_image_uses_native_scale_in_preview_and_export_without_changing_legacy_fit() {
    let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-native-image.mp4")).unwrap();
    let source = assets.0.join("red.ppm");
    fs::write(&source, format!("P3\n16 12\n255\n{}", "255 0 0\n".repeat(16 * 12))).unwrap();
    let input = assets.0.join("input.ymmp");
    let json = assets.0.join("project.json");
    fs::write(&input, serde_json::json!({
        "Timeline": {
            "VideoInfo":{"Width":128,"Height":72,"FPS":10},
            "Items":[{
                "$type":"YukkuriMovieMaker.Project.Items.ImageItem, YukkuriMovieMaker",
                "FilePath":"red.ppm", "Length":3, "Zoom":50.0
            }]
        }
    }).to_string()).unwrap();
    let project = crate::ymmp::import(&input, &json).unwrap();
    let copy = assets.0.join("copy.ymmp");
    crate::ymmp_export::write(&project, &copy).unwrap();
    let round_trip = crate::ymmp::import(&copy, &json).unwrap();
    assert_eq!(round_trip.tracks[0].clips[0].scale, 50.0);

    let preview = assets.0.join("native.png");
    let movie = assets.0.join("native.mp4");
    render_preview_frame(&round_trip, 0, &preview, false).unwrap();
    export_project(&round_trip, &movie, ExportSettings { video_bitrate_kbps: 1_000, audio_bitrate_kbps: 32 }).unwrap();

    let mut legacy = serde_json::to_value(&round_trip).unwrap();
    legacy["tracks"][0]["clips"][0].as_object_mut().unwrap().remove("native_image_size");
    let legacy: Project = serde_json::from_value(legacy).unwrap();
    let fitted = assets.0.join("legacy.png");
    render_preview_frame(&legacy, 0, &fitted, false).unwrap();

    for (path, native) in [(preview, true), (movie, true), (fitted, false)] {
        let decoded = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&path)
            .args(["-frames:v", "1", "-threads", "1", "-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .output().unwrap();
        assert!(decoded.status.success(), "{}: {}", path.display(), String::from_utf8_lossy(&decoded.stderr));
        assert_eq!(decoded.stdout.len(), 128 * 72 * 3);
        let red = |x: usize| decoded.stdout[(36 * 128 + x) * 3];
        assert!(red(64) > 200, "{}: missing image at center", path.display());
        assert_eq!(red(54) < 16, native, "{}: wrong image extent", path.display());
    }
}

#[test]
fn spectrum_uses_item_time_and_real_frequency_in_preview_movie_and_ymmp() {
    let assets = TemporaryAssets::create(&std::env::temp_dir().join("svvm-spectrum.mp4")).unwrap();
    let wav = assets.0.canonicalize().unwrap().join("tones.wav");
    assert!(Command::new("ffmpeg").args(["-v","error","-f","lavfi","-i",
        "aevalsrc=if(lt(t\\,0.3)\\,sin(2*PI*440*t)\\,sin(2*PI*4000*t)):s=48000:d=0.7"])
        .arg(&wav).status().unwrap().success());
    let mut project = Project::sample();
    project.width = 128;
    project.height = 64;
    project.frame_rate_num = 10;
    project.frame_rate_den = 1;
    project.background_argb = 0xff000000;
    let mut item = crate::document::clip(1, "spectrum", 2, 7, ClipKind::Image);
    item.source = Some(wav.to_string_lossy().into_owned());
    item.shape = Some(Shape {
        kind: ShapeKind::AudioSpectrum, width: 128., height: 30., color_argb: u32::MAX,
        audio_spectrum_volume: 500., audio_spectrum_content_offset: 0.025, audio_spectrum_absolute: true,
        ..Default::default()
    });
    let keys = |start, end| [(2, start), (8, end)].map(|(frame, value)| svvm_core::animation::Keyframe {
        frame, value, interpolation: svvm_core::animation::InterpolationMode::Linear,
    }).to_vec();
    item.width_keyframes = keys(128., 64.);
    item.height_keyframes = keys(30., 16.);
    project.tracks = vec![test_track(1, TrackKind::Mixed, vec![item])];
    let ymmp = assets.0.join("spectrum.ymmp");
    crate::ymmp_export::write(&project, &ymmp).unwrap();
    let restored = crate::ymmp::import(&ymmp, &assets.0.join("restored.json")).unwrap();
    let clip = &restored.tracks[0].clips[0];
    assert_eq!(clip.shape, project.tracks[0].clips[0].shape);
    assert_eq!(clip.source, project.tracks[0].clips[0].source);
    for frame in 2..=8 {
        assert_eq!(clip.geometry_at(frame), project.tracks[0].clips[0].geometry_at(frame));
    }
    let movie = assets.0.join("spectrum.mp4");
    export_project(&restored, &movie, ExportSettings { video_bitrate_kbps: 1000, audio_bitrate_kbps: 32 }).unwrap();
    let frames = gray_pixels(&movie);
    for (frame, band) in [(4, 13), (8, 23)] {
        let preview = assets.0.join(format!("{frame}.png"));
        render_preview_frame(&restored, frame, &preview, false).unwrap();
        let still = gray_pixels(&preview);
        for pixels in [&frames[frame as usize * 8192..], &still[..]] {
            let width = clip.geometry_at(frame).unwrap().width;
            let bright = |b: usize| {
                let x = (64. + (b as f32 + 0.5 - 16.) * width / 32.).floor() as usize;
                pixels[26*128+x] > 128
            };
            let height = clip.geometry_at(frame).unwrap().height.ceil() as usize;
            assert!(pixels[..(32 - height)*128].iter().all(|&p| p < 128));
            assert!(bright(band) && !bright(36-band), "frame {frame}, expected band {band}");
        }
    }
}
