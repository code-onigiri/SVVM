use super::*;

#[test]
fn moving_region_renders_into_a_fixed_transparent_canvas() {
    let dir = std::env::temp_dir().join(format!("svvm-flag-{}",std::process::id()));
    fixture(&dir).unwrap();
    let mut raw = skeleton(&dir.join("flag.json")).unwrap();
    let atlas = atlas::load(&dir.join("flag.atlas")).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let m = model::Model::load(&raw,&atlas,"wave","default").unwrap();
    let mut canvas = m.canvas().unwrap();
    let sample = |img: &Pixmap,x:u32,y:u32| img.pixels()[(y*img.width()+x) as usize];
    canvas.draw(&m,0);
    let h = canvas.image.height();
    assert_eq!(sample(&canvas.image,0,0).alpha(),0);
    assert_eq!(sample(&canvas.image,8,h-20).red(),240);
    assert_eq!(sample(&canvas.image,8,h-6).alpha(),192);
    canvas.draw(&m,15);
    assert_eq!(sample(&canvas.image,8,h-20).alpha(),0);
    assert_eq!(sample(&canvas.image,36,10).red(),240);
    assert_eq!(sample(&canvas.image,48,10).alpha(),192);
    raw["animations"]["wave"]["slots"] = serde_json::json!({"flag":{"attachment":[{"time":0.5,"name":null}]}});
    let m = model::Model::load(&raw,&atlas,"wave","default").unwrap();
    canvas.draw(&m,15);
    assert!(canvas.image.data().iter().all(|&v| v == 0));
    raw["skins"][0]["attachments"]["flag"]["banner"]["type"] = "mesh".into();
    assert!(model::Model::load(&raw,&atlas,"wave","default").err().unwrap().contains("mesh"));
}

#[test]
fn legacy_rotated_trimmed_region_and_stepped_keys() {
    let dir = std::env::temp_dir().join(format!("svvm-trim-{}",std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut page = Pixmap::new(1,2).unwrap();
    page.pixels_mut()[0] = tiny_skia::ColorU8::from_rgba(0,0,255,255).premultiply();
    page.pixels_mut()[1] = tiny_skia::ColorU8::from_rgba(255,0,0,255).premultiply();
    page.save_png(dir.join("page.png")).unwrap();
    let path = dir.join("tiny.atlas");
    fs::write(&path,"page.png\nsize: 1,2\n\nbar\n  rotate: true\n  xy: 0,0\n  size: 2,1\n  orig: 6,3\n  offset: 1,2\n").unwrap();
    let atlas = atlas::load(&path).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let raw = serde_json::json!({"bones":[{"name":"root"}],"slots":[{"name":"s","bone":"root","attachment":"bar"}],
        "skins":{"default":{"s":{"bar":{}}}},"animations":{"step":{"bones":{"root":{"translate":[{"curve":"stepped"},{"time":0.5,"x":10},{"time":1,"x":10}]}}}}});
    let model = model::Model::load(&raw,&atlas,"step","default").unwrap();
    let mut canvas = model.canvas().unwrap();
    canvas.draw(&model,14);
    let x = canvas.image.pixels().iter().position(|p| p.red() == 255).unwrap();
    assert_eq!(canvas.image.pixels()[x+1].blue(),255);
    canvas.draw(&model,15);
    assert_eq!(canvas.image.pixels()[x].alpha(),0);
    assert_eq!(canvas.image.pixels()[x+10].red(),255);
}
