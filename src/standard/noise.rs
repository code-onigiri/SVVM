use super::*;
use std::io::Write as _;

pub(super) mod codec;
mod field;

const TYPES: &[&str] = &["Fractal", "Random", "Block", "Perlin", "Cellular", "Voronoi", "Simplex", "Curl", "Marble", "Flow"];
pub(crate) const IDS: [u8; 10] = [0, 3, 100, 101, 102, 103, 104, 105, 106, 107];

pub(super) fn is_noise(id: &str) -> bool {
    matches!(id, "NoiseEffect" | "NoiseColorShiftEffect" | "NoiseDisplacementMapEffect")
}

pub(crate) fn legacy(id: &str, len: usize) -> bool {
    matches!((id, len), ("NoiseEffect", 6) | ("NoiseColorShiftEffect" | "NoiseDisplacementMapEffect", 7 | 9))
}

// Keep existing parameter indices stable for saved animations.
macro_rules! parameters {
    ($($prefix:expr),* $(,)?) => { &[
        $($prefix,)*
        anim("NoiseParameter.Levels", "階調数", 256., 2., 256.),
        anim("NoiseParameter.Octaves", "オクターブ", 5., 0., 32.),
        anim("NoiseParameter.Lacunarity", "周波数倍率", 2., 1., 4.),
        anim("NoiseParameter.Gain", "ゲイン", 0.5, 0., 1.),
        choice("NoiseParameter.FractalMode", "合成方法", 0, &["Normal", "Turbulence", "Ridged"]),
        anim("NoiseParameter.WarpStrength", "歪みの強さ", 0., 0., 100000.).slider(0., 100.),
        anim("NoiseParameter.WarpScale", "歪みの大きさ", 100., 1., 100000.).slider(1., 500.),
        anim("NoiseParameter.X", "位置 X", 0., -100000., 100000.).slider(-500., 500.),
        anim("NoiseParameter.Y", "位置 Y", 0., -100000., 100000.).slider(-500., 500.),
        anim("NoiseParameter.Z", "位置 Z", 0., -100000., 100000.).slider(-500., 500.),
        anim("NoiseParameter.SpeedX", "速度 X", 0., -100000., 100000.).slider(-10., 10.),
        anim("NoiseParameter.SpeedY", "速度 Y", 0., -100000., 100000.).slider(-10., 10.),
        anim("NoiseParameter.SpeedZ", "速度 Z", 0., -100000., 100000.).slider(-10., 10.),
        anim("NoiseParameter.Size", "サイズ", 100., 0., 100000.).slider(0., 500.),
        anim("NoiseParameter.ScaleX", "横倍率", 100., 0., 100000.).slider(0., 500.),
        anim("NoiseParameter.ScaleY", "縦倍率", 100., 0., 100000.).slider(0., 500.),
        anim("NoiseParameter.ScaleZ", "奥行き倍率", 100., 0., 100000.).slider(0., 500.),
        anim("NoiseParameter.Angle", "角度", 0., -100000., 100000.).slider(-360., 360.),
        choice("NoiseParameter.DistanceMode", "距離", 0, &["Euclidean", "Manhattan", "Chebyshev"]),
        choice("NoiseParameter.CellularOutput", "セル出力", 0, &["F1", "F2", "Difference"]),
        choice("NoiseParameter.VoronoiOutput", "ボロノイ出力", 0, &["CellValue", "Edge"]),
        anim("NoiseParameter.StripeInterval", "縞の間隔", 64., 1., 2000.),
        anim("NoiseParameter.StripeWarpAmount", "縞の歪み", 100., 0., 1000.),
        anim("NoiseParameter.FlowAmount", "流れの強さ", 100., 0., 1000.),
    ] };
}
const MAP: &[Param] = parameters![
    choice("Mode", "モード", 0, &["Move", "Scale", "Rotate"]),
    anim("XScale", "X", 0., -100000., 100000.).slider(-500., 500.),
    anim("YScale", "Y", 0., -100000., 100000.).slider(-500., 500.),
    anim("Blur", "ぼかし", 0., 0., 250.),
    choice("NoiseType", "種類", 3, TYPES),
    anim("NoiseParameter.Strength", "ノイズ強さ", 100., 0., 200.),
    anim("NoiseParameter.Threshold", "しきい値", 0., 0., 100.),
    anim("CenterX", "中心X", 0., -100000., 100000.).slider(-500., 500.),
    anim("CenterY", "中心Y", 0., -100000., 100000.).slider(-500., 500.),
];
pub(super) const SPECS: &[Spec] = &[
    spec("NoiseEffect", "ノイズ", "加工", parameters![
        choice("NoiseType", "種類", 0, TYPES),
        anim("NoiseParameter.Strength", "強さ", 100., 0., 200.),
        anim("NoiseParameter.Threshold", "しきい値", 0., 0., 100.),
        flag("IsColor", "カラー", false), flag("IsAlpha", "アルファ", true), flag("IsUniqueSeed", "個別シード値", false),
    ]),
    spec("NoiseDisplacementMapEffect", "ノイズディスプレイスメントマップ", "変形", MAP),
    spec("NoiseColorShiftEffect", "ノイズカラーシフト", "色", MAP),
];

pub(crate) fn moving(data: &Effect, effect: &ClipEffect) -> bool {
    if data.entry.audio() || !is_noise(data.entry.spec.id) { return false; }
    let start = if data.entry.spec.id == "NoiseEffect" { 6 } else { 9 };
    !effect.keys().is_empty() || data.values[start+10..start+13] != [0.; 3]
}

pub(crate) fn visible(data: &Effect, i: usize) -> bool {
    if data.entry.audio() || !is_noise(data.entry.spec.id) { return true; }
    let direct = data.entry.spec.id == "NoiseEffect";
    let kind = data.values[if direct { 0 } else { 4 }] as usize;
    match data.entry.spec.params[i].key {
        "CenterX" | "CenterY" => data.values[0] != 0.,
        "YScale" => data.values[0] != 2.,
        key => applies(kind, key.trim_start_matches("NoiseParameter.")),
    }
}

fn applies(kind: usize, key: &str) -> bool {
    match key {
        "DistanceMode" => matches!(kind, 4 | 5),
        "CellularOutput" => kind == 4,
        "VoronoiOutput" => kind == 5,
        "StripeInterval" | "StripeWarpAmount" => kind == 8,
        "FlowAmount" => kind == 9,
        _ => true,
    }
}

fn texture(v: &Video<'_>, path: &std::path::Path) -> Result<(), String> {
    let direct = v.id() == "NoiseEffect";
    let p = |i: usize| v.n(if direct { i+6 } else { i+9 });
    let kind = v.n(if direct { 0 } else { 4 }) as usize;
    let strength = v.n(if direct { 1 } else { 5 }) / 100.;
    let threshold = v.n(if direct { 2 } else { 6 }) / 100.;
    let levels = p(0).floor()-1.;
    let octaves = p(1) as usize;
    let (lacunarity, gain, mode) = (p(2), p(3), p(4) as usize);
    let (warp, period) = (p(5), p(6));
    let frame = v.preview.unwrap_or(v.clip.start_frame).saturating_sub(v.clip.start_frame) as f32;
    let [ox,oy,oz] = [0,1,2].map(|i| (p(7+i) + p(10+i)*frame) % [123456.789,154321.0987,160213.8549][i]);
    let size = p(13)/100.;
    let [sx,sy,sz] = [14,15,16].map(|i| (if kind == 1 { 100. } else { 1. }) / (p(i)*size).max(0.001));
    let (sin,cos) = (-p(17)).to_radians().sin_cos();
    let (distance, output) = (p(18) as usize, p(if kind == 5 { 20 } else { 19 }) as usize);
    let (interval, stripe, flow) = (p(21), p(22), p(23)/100.);
    let seed = if direct && v.on(5) { (v.seed % 1234) as u32 } else { 0 };
    let color = direct && v.on(3);
    let alpha = direct && v.on(4);
    let shift = v.id() == "NoiseColorShiftEffect";
    let (width,height) = if let Some(shape) = v.clip.geometry_at(v.preview.unwrap_or(v.clip.start_frame)) {
        crate::export::shape_size(v.clip, shape, v.project, v.preview.unwrap_or(v.clip.start_frame))
    } else { (v.width as f32, v.height as f32) };
    let resolution = if v.is_text || v.clip.layer_item.is_some() || v.clip.transition.is_some() { v.scale } else { 1. };
    let (w,h) = ((width*resolution).ceil().max(1.) as usize, (height*resolution).ceil().max(1.) as usize);
    if w*h > 8192*8192 { return Err("ノイズの描画範囲が大きすぎます".into()); }
    let mut file = std::io::BufWriter::new(std::fs::File::create_new(path).map_err(|e| e.to_string())?);
    write!(file,"P7\nWIDTH {w}\nHEIGHT {h}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n").map_err(|e| e.to_string())?;
    let mut row = vec![[0u8;4]; w];
    for j in 0..h {
        let dy = (j as f32 + 0.5)/resolution - height/2. - oy;
        for (i,pixel) in row.iter_mut().enumerate() {
            let dx = (i as f32 + 0.5)/resolution - width/2. - ox;
            let (mut x,mut y) = (dx*cos-dy*sin, dx*sin+dy*cos);
            if warp > 0. {
                let u = x/period;
                let w = y/period;
                x += warp*field::sample(3,u,w,oz*sz,seed,0,0);
                y += warp*field::sample(3,u,w,oz*sz,seed+1,0,0);
            }
            let sample = |s| {
                let (mut u,mut w,mut z) = (x*sx,y*sy,oz*sz);
                if kind == 9 {
                    let a = flow*field::sample(7,u,w,z,s,distance,output);
                    u += a.cos()*flow;
                    w += a.sin()*flow;
                }
                let (mut sum,mut norm,mut amp) = (0.,0.,1.);
                for octave in 0..octaves {
                    let n = field::sample(if kind >= 8 { 3 } else { kind },u,w,z,s+octave as u32,distance,output);
                    sum += amp * match mode { 1 => 2.*n.abs()-1., 2 => 1.-2.*n.abs(), _ => n };
                    norm += amp;
                    amp *= gain;
                    if amp == 0. { break; }
                    u *= lacunarity; w *= lacunarity; z *= lacunarity;
                }
                let mut n = if norm > 0. { sum/norm } else { 0. };
                if kind == 8 { n = ((x+n*stripe)*std::f32::consts::TAU/interval).sin(); }
                let value = ((n*0.5+0.5-threshold)/(1.-threshold).max(0.00001)).clamp(0.,1.);
                let q = (value*levels).round()/levels;
                let baseline = if direct { 1. } else { 0.5 };
                ((baseline+(q-baseline)*strength)*255.).round() as u8
            };
            *pixel = if shift { [sample(0),sample(100),sample(200),255] }
                else if color { [sample(seed+100),sample(seed+200),sample(seed+300),if alpha {sample(seed)} else {255}] }
                else if alpha { [255,255,255,sample(seed)] }
                else { let n=sample(seed); [n,n,n,255] };
        }
        file.write_all(row.as_flattened()).map_err(|e| e.to_string())?;
    }
    file.flush().map_err(|e| e.to_string())
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let direct = v.id() == "NoiseEffect";
    if v.n(if direct { 1 } else { 5 }) == 0. { return false; }
    if !direct && match v.n(0) as u8 {
        1 => v.n(1) == 100. && v.n(2) == 100.,
        2 => !v.on(1),
        _ => !v.on(1) && !v.on(2),
    } { return false; }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = v.assets.join(format!("noise-{id}.pam"));
    if let Err(e) = texture(v, &path) { v.fail(e); return false; }
    let path = crate::export::escape_filter_path(&path);
    let offset = if v.preview.is_some() { 0. } else { v.clip.start_frame as f64 / v.fps };
    write!(out,"format=gbrap,split[nbase{id}][nref{id}];movie=filename='{path}',settb=AVTB,setpts=PTS-STARTPTS+{offset}/TB[ntex{id}];[ntex{id}][nref{id}]scale=rw:rh,format=gbrap,").unwrap();
    if direct {
        write!(out,"null[nmap{id}];[nbase{id}][nmap{id}]blend=all_mode=multiply,").unwrap();
        return false;
    }
    if v.n(3) > 0. { write!(out,"gblur=sigma={}:steps=2,",v.n(3)).unwrap(); }
    let shift = v.id() == "NoiseColorShiftEffect";
    let mode = v.n(0) as u8;
    let (x,y) = if mode == 0 { (v.px(1),v.px(2)) } else { (v.p(1),v.p(2)) };
    let coords = layers::coordinates(mode,&x,&y,&v.px(7),&v.px(8));
    if shift {
        write!(out,"extractplanes=r+g+b[nr{id}][ng{id}][nb{id}];[nbase{id}]extractplanes=r+g+b+a[sr{id}][sg{id}][sb{id}][sa{id}];").unwrap();
    } else {
        write!(out,"extractplanes=r[nr{id}];[nbase{id}]null[sr{id}];").unwrap();
    }
    for c in if shift { "rgb" } else { "r" }.chars() {
        write!(out,"[n{c}{id}]format=gray16le,split[u{c}{id}][v{c}{id}];").unwrap();
        for (axis,coord) in ["u","v"].into_iter().zip(&coords) {
            write!(out,"[{axis}{c}{id}]geq=lum='st(9,(lum(X,Y)-32768)/32768);clip(round({coord}),0,65535)':i=nearest[m{axis}{c}{id}];").unwrap();
        }
        write!(out,"[s{c}{id}][mu{c}{id}][mv{c}{id}]remap=fill=black@0").unwrap();
        if shift { write!(out,"[o{c}{id}];").unwrap(); }
    }
    if shift { write!(out,"[og{id}][ob{id}][or{id}][sa{id}]mergeplanes=0x00102030:gbrap").unwrap(); }
    out.push(',');
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_motion_matches_seek_and_never_changes_unselected_channels() {
        let assets = crate::export::TemporaryAssets::create(&std::env::temp_dir().join("noise-motion.mp4")).unwrap();
        let mut project = Project::sample();
        project.width = 48;
        project.height = 32;
        project.background_argb = 0;
        let mut item = crate::document::clip(1, "noise", 1, 3, ClipKind::Image);
        item.shape = Some(crate::document::Shape { width: 48., height: 32., ..Default::default() });
        let entry = ENTRIES.iter().find(|e| e.name == "NoiseEffect").unwrap();
        let mut data = entry.create();
        let set = |data: &mut Effect, key, value| {
            let i = entry.spec.params.iter().position(|p| p.key == key).unwrap();
            data.values[i] = value;
        };
        set(&mut data, "NoiseType", 8.);
        set(&mut data, "NoiseParameter.StripeInterval", 12.);
        set(&mut data, "NoiseParameter.StripeWarpAmount", 0.);
        set(&mut data, "NoiseParameter.SpeedX", 3.);
        item.effects = vec![ClipEffect::Standard(Box::new(data))];
        project.tracks[0].clips = vec![item];
        project.tracks.truncate(1);
        project.tracks[0].kind = crate::document::TrackKind::Mixed;
        let movie = assets.0.join("motion.mp4");
        crate::export::export_project(&project, &movie, crate::export::ExportSettings {
            video_bitrate_kbps: 1000, audio_bitrate_kbps: 64,
        }).unwrap();
        let read = |path: &std::path::Path, format: &str| {
            let o = std::process::Command::new("ffmpeg").args(["-v","error","-i"]).arg(path)
                .args(["-f","rawvideo","-pix_fmt",format,"pipe:1"]).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            o.stdout
        };
        let frames = read(&movie, "gray");
        assert_eq!(frames.len(), 4*48*32);
        let mut samples = Vec::new();
        for frame in 1..=3 {
            let still = assets.0.join("frame.png");
            crate::export::render_preview_frame_mode(&project, frame, &still, crate::export::StillOptions {
                full_size: true, preserve_alpha: true, usage: crate::export::RenderUsage::Paused,
            }).unwrap();
            let pixels = read(&still, "rgba");
            for i in 0..48*32 {
                let p = &pixels[i*4..i*4+4];
                assert!(p[..3].iter().all(|&n| n > 249), "{p:?}");
                assert!(p[3].abs_diff(frames[frame as usize*48*32+i]) < 12, "{p:?}");
            }
            samples.push(pixels[3]);
        }
        assert!(samples[0].abs_diff(samples[1]) > 60 && samples[1].abs_diff(samples[2]) > 60);
    }
}
