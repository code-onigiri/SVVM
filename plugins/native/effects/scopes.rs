use crate::document::Project;
use image::RgbImage;
use std::io::Cursor;

#[path = "kernel_api.rs"]
mod kernel_api;
use kernel_api::{HEIGHT, Measure, Stats, WIDTH};

pub(crate) fn render(project: &Project, scene: usize, frame: u64) -> Result<(Vec<u8>, String), String> {
    let timeline = project.scene(scene).ok_or("シーンがありません。")?;
    if frame >= crate::export_range::scene_frames(timeline) { return Err("フレームがシーンの範囲外です。".into()); }
    let mut png = Cursor::new(Vec::new());
    let mut summary = String::new();
    crate::scene_render::with_snapshot(project, scene, frame, &std::env::temp_dir().join("scopes.png"), false, |path| {
        let image = image::open(path).map_err(|e| e.to_string())?.into_rgb8();
        let (chart, stats) = measure(&image)?;
        summary = stats;
        chart.write_to(&mut png, image::ImageFormat::Png).map_err(|e| e.to_string())
    })?;
    Ok((png.into_inner(), summary))
}

fn measure(input: &RgbImage) -> Result<(RgbImage, String), String> {
    let image = crate::plugins::native::kernel("effects")?;
    let compute = unsafe { image.symbol::<Measure>()? };
    let mut out = RgbImage::new(WIDTH as u32, HEIGHT as u32);
    // Both images own contiguous RGB8 buffers and remain live throughout the call.
    let Stats { min, max, total, clipped } = unsafe {
        compute(input.as_ptr().cast(), input.width(), input.height(), out.as_mut_ptr().cast())
    };
    let count = f64::from(input.width()) * f64::from(input.height());
    Ok((out, format!("上：輝度波形 / Cb・Cr / RGB分布（対数）　下：R / G / B\n輝度（BT.709） {min}～{max}　平均 {:.1}　黒 {:.2}%　白 {:.2}%",
        total as f64/count, clipped[0] as f64*100./count, clipped[1] as f64*100./count)))
}

#[test]
fn black_white_and_red_land_in_their_own_bins() {
    let source = RgbImage::from_raw(3, 1, vec![0,0,0, 255,255,255, 255,0,0]).unwrap();
    let (chart, summary) = measure(&source).unwrap();
    assert!(summary.contains("平均 103.0") && summary.contains("黒 33.33%"));
    assert_eq!(chart.get_pixel(170,201)[0], 255);
    assert_eq!(chart.get_pixel(170,256)[0], 255);
    assert_eq!(chart.get_pixel(426,511)[1], 255);
    assert_eq!(chart.get_pixel(767,1)[0], 232);
    assert!(chart.get_pixel(767,1)[2] < 100);
}
