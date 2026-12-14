use super::*;
use serde_json::{Map, Value, json};

const SHAPES: &[&str] = &["Background", "Circle", "Triangle", "Quadrilateral", "Pentagon", "Hexagon", "Star"];
pub(super) const SPECS: &[Spec] = &[
    spec(
        "MaskEffect",
        "マスク",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.).slider(-500., 500.),
            anim("Y", "Y", 0., -100000., 100000.).slider(-500., 500.),
            anim("Opacity", "不透明度", 100., 0., 100.),
            anim("Angle", "角度", 0., -100000., 100000.).slider(-360., 360.),
            choice("ShapeType", "形状", 3, SHAPES),
            anim("Width", "幅", 100., 0., 100000.).slider(0., 1000.),
            anim("Height", "高さ", 100., 0., 100000.).slider(0., 1000.),
            anim("Blur", "ぼかし", 0., 0., 250.),
            flag("InvertMask", "反転", false),
        ],
    )
    .text("MaskData"),
    spec(
        "CropByAngleEffect",
        "斜めクリッピング",
        "加工",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Angle", "角度", 0., -100000., 100000.).slider(-360., 360.),
            anim("Blur", "ぼかし", 0., 0., 250.),
            anim("Width", "幅", 0., -100000., 100000.),
        ],
    ),
    spec(
        "ArcBendEffect",
        "湾曲",
        "変形",
        &[
            anim("BendAngle", "曲げ角度", 0., -100000., 100000.).slider(-360., 360.),
            anim("AxisAngle", "軸の角度", 0., -100000., 100000.).slider(-360., 360.),
            anim("Anchor", "アンカー", 50., 0., 100.),
        ],
    ),
    spec(
        "PolarTransformEffect",
        "極座標変換",
        "変形",
        &[anim("CoreWidth", "中心幅", 0., 0., 2000.), anim("TwistAngle", "渦巻き", 0., -2880., 2880.)],
    ),
    spec(
        "MeshDeformationEffect",
        "メッシュ変形",
        "変形",
        &[
            anim("Smoothness", "滑らかさ", 0., 0., 100.),
            anim("X0", "左上 X", 0., -100000., 100000.).slider(-200., 200.),
            anim("Y0", "左上 Y", 0., -100000., 100000.).slider(-200., 200.),
            anim("X1", "右上 X", 0., -100000., 100000.).slider(-200., 200.),
            anim("Y1", "右上 Y", 0., -100000., 100000.).slider(-200., 200.),
            anim("X2", "左下 X", 0., -100000., 100000.).slider(-200., 200.),
            anim("Y2", "左下 Y", 0., -100000., 100000.).slider(-200., 200.),
            anim("X3", "右下 X", 0., -100000., 100000.).slider(-200., 200.),
            anim("Y3", "右下 Y", 0., -100000., 100000.).slider(-200., 200.),
        ],
    )
    .text("MeshData"),
    spec(
        "TilingEffect",
        "画像ループ",
        "変形",
        &[anim("X", "横回数", 3., 1., 100000.).slider(1., 10.), anim("Y", "縦回数", 3., 1., 100000.).slider(1., 10.)],
    ),
];

fn sample(out: &mut String, x: &str, y: &str) {
    out.push_str("format=gbrap,geq=");
    for (key, c) in [("r", "r"), ("g", "g"), ("b", "b"), ("a", "alpha")] {
        write!(out, "{key}='st(8,{x});st(9,{y});{c}(ld(8),ld(9))*between(ld(8),0,W-1)*between(ld(9),0,H-1)':").unwrap();
    }
    out.push_str("i=nearest,");
}

const MAX_TILING_DIMENSION: usize = 8192;

fn tiling_count(size: u32, count: f32) -> usize {
    count.floor().max(1.).min((MAX_TILING_DIMENSION / size.max(1) as usize).max(1) as f32) as usize
}

fn tiling_size(size: u32, count: usize) -> usize {
    (size as usize).saturating_mul(count)
}

#[cfg(test)]
mod tiling_tests {
    use super::{tiling_count, tiling_size};

    #[test]
    fn tiling_repeats_full_pixels_and_bounds_allocation() {
        let (nx, ny) = (tiling_count(4, 2.9), tiling_count(3, 3.));
        assert_eq!((tiling_size(4, nx), tiling_size(3, ny)), (8, 9));
        assert_eq!(tiling_count(4, 1.9), 1);
        assert_eq!(tiling_count(4, 100_000.), 2048);
    }
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    match v.id() {
        "MaskEffect" | "CropByAngleEffect" => {
            let mask = v.id() == "MaskEffect";
            let angle = format!("({}*PI/180)", v.p(if mask { 3 } else { 2 }));
            let (x, y) = (v.px(0), v.px(1));
            let u = format!("((X-W/2-({x}))*cos({angle})+(Y-H/2-({y}))*sin({angle}))");
            let w = format!("((Y-H/2-({y}))*cos({angle})-(X-W/2-({x}))*sin({angle}))");
            let coverage = if mask {
                let (width, height) = (v.px(5), v.px(6));
                let u = format!("({u}/max(0.001,{width}/2))");
                let w = format!("({w}/max(0.001,{height}/2))");
                let d = match v.n(4) as usize {
                    0 => "0".into(),
                    1 => format!("hypot({u},{w})"),
                    3 => format!("max(abs({u}),abs({w}))"),
                    6 => format!("hypot({u},{w})/(0.75+0.25*cos(5*atan2({u},-{w})))"),
                    i => {
                        let sides = [0, 0, 3, 4, 5, 6][i];
                        format!("hypot({u},{w})*cos(mod(atan2({u},-{w})+2*PI,2*PI/{sides})-PI/{sides})/cos(PI/{sides})")
                    }
                };
                let invert = if v.on(8) { "1-" } else { "" };
                format!(
                    "({invert}clip(0.5+(1-({d}))*min({width},{height})/max(0.001,2*{}),0,1))*({}/100)",
                    v.px(7),
                    v.p(2)
                )
            } else {
                let width = v.px(4);
                format!("clip(0.5+if(eq({width},0),-({w}),abs({width})/2-abs({w}))/max(0.001,{}),0,1)", v.px(3))
            };
            write!(out, "format=gbrap,geq=r='r(X,Y)':g='g(X,Y)':b='b(X,Y)':a='alpha(X,Y)*({coverage})':i=nearest,")
                .unwrap();
        }
        "ArcBendEffect" => {
            if !v.animated(0) && v.n(0) == 0. {
                return false;
            }
            let a = format!("({}*PI/180)", v.p(1));
            let u = format!("((X-W/2)*cos({a})+(Y-H/2)*sin({a}))");
            let bend = format!("(({}*PI/180)*({u}+W*(0.5-({})/100))^2/(2*W))", v.p(0), v.p(2));
            sample(out, &format!("X+{bend}*sin({a})"), &format!("Y-{bend}*cos({a})"));
        }
        "PolarTransformEffect" => {
            let r = format!("((hypot(X-W/2,Y-H/2)-{}/2)/max(1,min(W,H)/2))", v.px(0));
            sample(
                out,
                &format!("W*mod(10.5+atan2(Y-H/2,X-W/2)/(2*PI)+({})*{r}/360,1)", v.p(1)),
                &format!("{r}*(H-1)"),
            );
        }
        "MeshDeformationEffect" => match mesh(out, v) {
            Ok(resized) => return resized,
            Err(e) => v.fail(e),
        },
        "TilingEffect" => {
            let counts = [
                tiling_count(v.width, if v.animated(0) { v.extent(0) } else { v.n(0) }),
                tiling_count(v.height, if v.animated(1) { v.extent(1) } else { v.n(1) }),
            ];
            let (nx, ny) = (counts[0], counts[1]);
            let (width, height) = (tiling_size(v.width, nx), tiling_size(v.height, ny));
            write!(out, "format=rgba,pad=w='min(iw*{nx},{width})':h='min(ih*{ny},{height})':x=(ow-iw)/2:y=(oh-ih)/2:color=black@0,").unwrap();
            let count_x = if v.animated(0) { format!("clip(floor({}),1,{nx})", v.p(0)) } else { nx.to_string() };
            let count_y = if v.animated(1) { format!("clip(floor({}),1,{ny})", v.p(1)) } else { ny.to_string() };
            let x = format!(
                "if(between(X,(W-(W/{nx})*({count_x}))/2,(W+(W/{nx})*({count_x}))/2-1),(W-W/{nx})/2+mod(X-(W-(W/{nx})*({count_x}))/2,W/{nx}),-1)"
            );
            let y = format!(
                "if(between(Y,(H-(H/{ny})*({count_y}))/2,(H+(H/{ny})*({count_y}))/2-1),(H-H/{ny})/2+mod(Y-(H-(H/{ny})*({count_y}))/2,H/{ny}),-1)"
            );
            sample(out, &x, &y);
            return true;
        }
        _ => unreachable!(),
    }
    false
}

fn mesh(out: &mut String, v: &Video) -> Result<bool, String> {
    let [nx, ny] = v.effect.mesh_size.unwrap();
    let mut extent = [0f32; 2];
    let axes: [Vec<String>; 2] = std::array::from_fn(|axis| {
        (0..nx * ny)
            .map(|i| {
                let p = 1 + i * 2 + axis;
                extent[axis] = extent[axis].max(v.extent(p));
                v.px(p)
            })
            .collect()
    });
    // Balanced cell selection avoids the expression parser's recursion limit.
    fn select(items: &[String], offset: usize, reg: usize) -> String {
        if items.len() == 1 {
            return items[0].clone();
        }
        let mid = items.len() / 2;
        format!(
            "if(lt(ld({reg}),{}),{},{})",
            offset + mid,
            select(&items[..mid], offset, reg),
            select(&items[mid..], offset + mid, reg)
        )
    }
    let interpolate = |a: &[String]| {
        let rows: Vec<_> = a
            .chunks_exact(nx)
            .map(|row| {
                select(&row.windows(2).map(|p| format!("lerp({},{},ld(6))", p[0], p[1])).collect::<Vec<_>>(), 0, 4)
            })
            .collect();
        select(&rows.windows(2).map(|p| format!("lerp({},{},ld(7))", p[0], p[1])).collect::<Vec<_>>(), 0, 5)
    };
    if extent == [0., 0.] {
        return Ok(false);
    }
    // Preserve the input domain for the interpolation grid, even when points
    // move beyond its edges. Only pixels inside the output frame are visible.
    let [px, py] = [extent[0].ceil().min(v.width as f32), extent[1].ceil().min(v.height as f32)];
    write!(out, "format=rgba,pad=iw+2*{px}:ih+2*{py}:{px}:{py}:color=black@0,").unwrap();
    let mut init = String::new();
    for (reg, axis, size, count, pad) in [(4, "X", "W", nx, px), (5, "Y", "H", ny, py)] {
        let k = reg + 2;
        write!(init,"st({reg},clip(({axis}-{pad})/max(1,{size}-2*{pad}-1),0,1)*{});st({k},ld({reg})-min({},floor(ld({reg}))));st({k},lerp(ld({k}),ld({k})^2*(3-2*ld({k})),({})/100));",count-1,count-2,v.p(0)).unwrap();
    }
    sample(out, &format!("({init}X-({}))", interpolate(&axes[0])), &format!("Y-({})", interpolate(&axes[1])));
    Ok(true)
}
pub(super) fn decode(id: &str, fields: &mut Map<String, Value>) -> Result<(), String> {
    if id == "MaskEffect" {
        if let Some(ty) = fields.remove("ShapeType2") {
            let name = ty
                .as_str()
                .and_then(|s| s.strip_prefix("YukkuriMovieMaker.Shape."))
                .and_then(|s| s.strip_suffix("ShapePlugin, YukkuriMovieMaker"))
                .ok_or("Unsupported mask shape")?;
            fields.insert("ShapeType".into(), json!(name));
        }
        if let Some(p) = fields.remove("ShapeParameter") {
            let Value::Object(mut shape) = p else { return Err("Expected shape parameters".into()) };
            for key in ["Width", "Height"] {
                if let Some(n) = shape.remove(key) {
                    fields.insert(key.into(), n);
                }
            }
            shape.remove("$type");
            if shape.get("SizeMode").and_then(Value::as_str) == Some("WidthHeight") {
                shape.remove("SizeMode");
            }
            if !shape.is_empty() {
                fields.insert("MaskData".into(), json!(Value::Object(shape).to_string()));
            }
        }
    }
    Ok(())
}

pub(super) fn encode(id: &str, fields: &mut Map<String, Value>) -> Result<(), String> {
    if id == "MaskEffect" {
        let name = fields.remove("ShapeType").unwrap();
        let name = name.as_str().unwrap();
        let kind = if name == "Quadrilateral" { "Rectangle" } else { name };
        fields.insert(
            "ShapeType2".into(),
            json!(format!("YukkuriMovieMaker.Shape.{name}ShapePlugin, YukkuriMovieMaker")),
        );
        let mut shape: Value = fields
            .remove("MaskData")
            .and_then(|v| v.as_str().and_then(|s| serde_json::from_str(s).ok()))
            .unwrap_or_else(|| json!({}));
        let shape = shape.as_object_mut().ok_or("Expected mask shape parameters")?;
        shape.insert(
            "$type".into(),
            json!(format!("YukkuriMovieMaker.Project.Items.{kind}ShapeParameter, YukkuriMovieMaker")),
        );
        shape.entry("SizeMode").or_insert(json!("WidthHeight"));
        for key in ["Width", "Height"] {
            if let Some(value) = fields.remove(key) {
                shape.insert(key.into(), value);
            }
        }
        fields.insert("ShapeParameter".into(), Value::Object(shape.clone()));
    }
    Ok(())
}
