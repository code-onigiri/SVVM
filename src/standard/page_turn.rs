use super::*;

const ORIGINS: &[&str] = &[
    "BottomRight",
    "BottomLeft",
    "TopLeft",
    "TopRight",
    "Right",
    "Left",
    "Top",
    "Bottom",
];

pub(super) const SPECS: &[Spec] = &[spec(
    "PageTurnEffect",
    "ページめくり",
    "変形",
    &[
        anim("Progress", "めくり度合い", 50., 0., 100.),
        choice("Origin", "めくり始めの位置", 0, ORIGINS),
        anim("Radius", "丸みの半径", 200., 1., 4000.).slider(10., 500.),
        anim("Shadow", "影の濃さ", 50., 0., 100.),
        anim("BackLightness", "裏面の明るさ", 60., 0., 100.),
    ],
)];

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    // YMM4's custom shader is approximated with inverse sampling and geq.
    let (nx, ny, extent) = match v.n(1) as usize {
        0 => (-1., -1., "hypot(W,H)"),
        1 => (1., -1., "hypot(W,H)"),
        2 => (1., 1., "hypot(W,H)"),
        3 => (-1., 1., "hypot(W,H)"),
        4 => (-1., 0., "W"),
        5 => (1., 0., "W"),
        6 => (0., 1., "H"),
        _ => (0., -1., "H"),
    };
    // Pad symmetrically so the item's anchor does not move. Use constant
    // margins: animated radius and progress cannot be evaluated by pad.
    let margin = |axis: f64, size: u32| {
        if axis == 0. {
            0
        } else {
            (size as f32 * v.scale * 0.5).ceil() as u32 + 2
        }
    };
    let (mx, my) = (margin(nx, v.width), margin(ny, v.height));
    let (w, h) = (format!("(W-{})", 2 * mx), format!("(H-{})", 2 * my));
    let extent = extent.replace('W', &w).replace('H', &h);
    let (nx, ny) = if mx != 0 && my != 0 {
        (
            format!("({nx}*{w}/{extent})"),
            format!("({ny}*{h}/{extent})"),
        )
    } else {
        (nx.to_string(), ny.to_string())
    };
    let progress = v.p(0);
    let radius = v.px(2);
    write!(
        out,
        "format=gbrap,pad=iw+{}:ih+{}:{mx}:{my}:color=black@0,",
        2 * mx,
        2 * my
    )
    .unwrap();
    let setup = format!(
        "st(0,{nx});st(1,{ny});st(2,max(1,{radius}));\
         st(3,(X+0.5-W/2)*ld(0)+(Y+0.5-H/2)*ld(1)+({extent})/2);\
         st(4,({progress})/100*(({extent})+2*ld(2))-ld(2));\
         st(5,ld(3)-ld(4));\
         st(6,ld(2)*asin(clip(1-ld(5)/ld(2),0,1)));\
         st(7,ld(4)+ld(2)-ld(6)-ld(3));\
         st(8,ld(4)+ld(2)-PI*ld(2)+ld(6)-ld(3)-max(0,ld(5)-ld(2)));"
    );
    let sx = "X+ld(8)*ld(0)";
    let sy = "Y+ld(8)*ld(1)";
    let back = format!("between({sx},{mx}-0.5,W-{mx}-0.5)*between({sy},{my}-0.5,H-{my}-0.5)");
    let shade = format!("(1-({}/100)*clip(1-ld(5)/ld(2),0,1))", v.p(3));
    let light = format!("({}/100)", v.p(4));
    out.push_str("format=gbrap,geq=");
    for (key, channel) in [("r", "r"), ("g", "g"), ("b", "b"), ("a", "alpha")] {
        let front =
            format!("if(lt(ld(5),ld(2)),{channel}(X+ld(7)*ld(0),Y+ld(7)*ld(1)),{channel}(X,Y))");
        let rear = format!("{channel}({sx},{sy})");
        let sample = if key == "a" {
            format!("if({back},{rear},{front})")
        } else {
            format!("if({back},{rear}*(1-{light})+255*{light},{front})*{shade}")
        };
        write!(out, "{key}='{setup}if(lt(ld(5),0),0,{sample})':").unwrap();
    }
    out.push_str("i=nearest,");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_turn_preserves_initial_pixels_and_clears_the_sheet() {
        let project = Project::sample();
        let clip = crate::document::clip(1, "test", 0, 1, ClipKind::Image);
        let mut effect = ENTRIES
            .iter()
            .find(|entry| entry.spec.id == "PageTurnEffect")
            .unwrap()
            .create();
        for (progress, origin) in [(0., 0.), (50., 0.), (100., 0.), (25., 5.), (60., 5.)] {
            effect.values[..3].copy_from_slice(&[progress, origin, 2.]);
            effect.values[4] = if origin == 5. { 0. } else { 60. };
            let source = ClipEffect::Standard(Box::new(effect.clone()));
            let video = Video {
                assets: std::path::Path::new("."),
                effect: &effect,
                source: &source,
                project: &project,
                clip: &clip,
                preview: Some(0),
                scale: 1.,
                fps: 30.,
                duration: 1. / 30.,
                width: 100,
                height: 32,
                seed: 0,
                is_text: false,
                error: RefCell::new(None),
            };
            let mut filters = String::new();
            render(&mut filters, &video);
            filters.push_str("format=rgba");
            let result = std::process::Command::new("ffmpeg")
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "nullsrc=s=100x32,format=gbrap,geq=r=X:g=Y:b=10:a=255:i=nearest",
                    "-vf",
                    &filters,
                    "-frames:v",
                    "1",
                    "-f",
                    "rawvideo",
                    "-",
                ])
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let visible = result.stdout.chunks_exact(4).filter(|p| p[3] > 0).count();
            let pixel = |x: usize| {
                let offset = (result.stdout.len() / 8 + 52 + x) * 4;
                &result.stdout[offset..offset + 4]
            };
            match progress as u32 {
                0 => {
                    assert_eq!(visible, 3200);
                    assert_eq!(pixel(3), &[3, 16, 10, 255]);
                }
                25 => {
                    assert!(pixel(32)[0] > pixel(42)[0]);
                    assert_eq!(pixel(60)[0], 60);
                }
                50 => assert!(
                    result
                        .stdout
                        .chunks_exact(4)
                        .any(|p| p[0] > 120 && p[3] > 0)
                ),
                60 => assert_eq!(pixel(108)[3], 255),
                _ => assert!(
                    result
                        .stdout
                        .chunks_exact(4)
                        .skip(18 * 204)
                        .take(32 * 204)
                        .enumerate()
                        .all(|(i, p)| !(52..152).contains(&(i % 204)) || p[3] == 0)
                ),
            }
        }
    }
}
