use super::*;

#[derive(Default, Clone)]
pub(super) struct Extra {
    pub unit: f32,
    pub fps: f32,
    pub emission: [f32; 4],
    pub coat: [f32; 4],  // clearcoat, transmission, IOR, sheen
    pub skin: [f32; 4],  // linear color, subsurface weight
    pub brush: [f32; 4], // anisotropy, radians, normal strength, UV scale
    pub catcher: bool,
    pub cull: bool,
    pub no_shadow: bool,
    pub additive: bool,
    pub maps: [Option<Arc<image::RgbaImage>>; 2],
}

fn linear(v: &Value) -> [f32; 4] {
    let mut c = tint(v);
    for x in &mut c[..3] {
        *x = if *x <= 0.04045 {
            *x / 12.92
        } else {
            ((*x + 0.055) / 1.055).powf(2.4)
        }
    }
    c
}

fn preset(p: &Value, local: u64, duration: u64) -> u32 {
    const NAMES: [&str; 13] = [
        "Custom",
        "Plastic",
        "Metal",
        "Chrome",
        "Gold",
        "Matte",
        "CarPaint",
        "Emissive",
        "Glass",
        "ShadowCatcher",
        "SubsurfaceSkin",
        "Velvet",
        "BrushedAnisoMetal",
    ];
    if let Some(s) = p["Preset"].as_str()
        && let Some(i) = NAMES.iter().position(|n| n.eq_ignore_ascii_case(s))
    {
        return i as u32;
    }
    primitive::value(p, "Preset", 0., local, duration).round() as u32
}

pub(super) fn apply(
    renderer: &mut Renderer,
    draws: &mut [Draw],
    entry: &crate::document::YmmpOpaqueEffect,
    local: u64,
    duration: u64,
) -> Result<(), String> {
    let p = &entry.value;
    let get = |key, base| primitive::value(p, key, base, local, duration);
    let weight = |key| get(key, 0.).clamp(0., 1.);
    let mut color = linear(&p["TintColor"]);
    let mut extra = Extra {
        emission: linear(&p["EmissiveColor"]),
        coat: [
            weight("Clearcoat"),
            weight("Transmission"),
            get("Ior", 1.45).clamp(1., 2.5),
            weight("Sheen"),
        ],
        skin: if p["SubsurfaceColor"].is_null() {
            [1., 0.223, 0.102, 0.]
        } else {
            linear(&p["SubsurfaceColor"])
        },
        brush: [
            weight("Anisotropic"),
            get("AnisotropicRotation", 0.).to_radians(),
            get("NormalStrength", 1.).clamp(0., 5.),
            get("UvScale", 1.).clamp(0.05, 100.),
        ],
        catcher: p["ShadowCatcher"] == true,
        ..Default::default()
    };
    extra.emission[3] = get("EmissiveIntensity", 0.).clamp(0., 20.);
    extra.skin[3] = weight("Subsurface");
    let id = preset(p, local, duration);
    if (1..=12).contains(&id) && id != 9 {
        color = [1.; 4]
    }
    let (metal, rough, coat) = match id {
        1 => (0., 0.28, 0.15),
        2 => {
            color = [0.92, 0.94, 0.96, 1.];
            (0.95, 0.28, 0.)
        }
        3 => (1., 0.06, 0.),
        4 => {
            color = [1., 0.78, 0.34, 1.];
            (1., 0.18, 0.)
        }
        5 => (0., 0.88, 0.),
        6 => (0.45, 0.32, 1.),
        7 => {
            extra.emission[3] = extra.emission[3].max(2.5);
            extra.coat[1] = 0.;
            (0., 0.5, 0.)
        }
        8 => {
            extra.coat[1] = 1.;
            extra.coat[2] = 1.45;
            (0., 0.05, 0.)
        }
        9 => {
            extra.catcher = true;
            (0., 0.9, extra.coat[0])
        }
        10 => {
            extra.skin = [1., 0.25, 0.12, 0.75];
            (0., 0.42, 0.12)
        }
        11 => {
            extra.coat[3] = 0.85;
            (0., 0.78, 0.)
        }
        12 => {
            color = [0.90, 0.92, 0.95, 1.];
            extra.brush[0] = 0.85;
            (1., 0.25, 0.)
        }
        _ => (
            weight("Metallic"),
            get("Roughness", 0.35).clamp(0.04, 1.),
            extra.coat[0],
        ),
    };
    extra.coat[0] = coat;
    for (i, key) in ["NormalMapPath", "RoughnessMapPath"]
        .into_iter()
        .enumerate()
    {
        if !p[key].as_str().is_some_and(|s| !s.trim().is_empty()) {
            continue;
        }
        let path = entry
            .sources
            .get(p[key].as_str().unwrap())
            .ok_or_else(|| format!("{key}: テクスチャを再リンクしてください"))?;
        extra.maps[i] = Some(
            renderer
                .image(path, true)?
                .ok_or("Missing material texture")?,
        );
    }
    for d in draws {
        d.material[0] = metal;
        d.material[1] = rough;
        if extra.catcher {
            d.material[3] = 1.
        }
        for (c, t) in d.params[3].iter_mut().zip(color) {
            *c *= t
        }
        d.extra = Extra {
            unit: d.extra.unit,
            fps: d.extra.fps,
            cull: d.extra.cull,
            no_shadow: d.extra.no_shadow,
            additive: d.extra.additive,
            ..extra.clone()
        };
    }
    Ok(())
}
