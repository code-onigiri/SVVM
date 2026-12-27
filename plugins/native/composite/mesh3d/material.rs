use super::*;

#[derive(Default, Clone)]
pub(super) struct Extra {
    pub unit: f32,
    pub plane_aspect: f32,
    pub text_cells: Option<(usize, f32)>,
    pub noise: Option<Arc<[[f32; 4]; 7]>>,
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
    pub glow: Option<Arc<image::RgbaImage>>,
    pub glow_flags: [bool; 2],   // spatial emission, spatial transmission
    pub wire_color: [f32; 4],    // linear rgb, alpha
    pub wire_emission: [f32; 4], // linear rgb, strength
    pub wire_width: f32,         // >0 pixels, <0 non-pixel size, 0 disabled
}

fn srgb_to_linear(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

pub(super) fn linear(v: &Value) -> [f32; 4] {
    let mut c = tint(v);
    for x in &mut c[..3] {
        *x = srgb_to_linear(*x);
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

struct Evaluated {
    metal: f32,
    rough: f32,
    color: [f32; 4],
    extra: Extra,
}

fn evaluate(p: &Value, local: u64, duration: u64) -> Evaluated {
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
            // Upstream default Color.FromRgb(255, 130, 90).
            [
                1.,
                srgb_to_linear(130. / 255.),
                srgb_to_linear(90. / 255.),
                0.,
            ]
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
    // Upstream uses MathF.Max(0, ...) with no upper clamp (the animation max is 20).
    extra.emission[3] = get("EmissiveIntensity", 0.).max(0.);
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
    Evaluated {
        metal,
        rough,
        color,
        extra,
    }
}

pub(super) fn apply(
    renderer: &mut Renderer,
    draws: &mut [Draw],
    entry: &crate::document::YmmpOpaqueEffect,
    local: u64,
    duration: u64,
) -> Result<(), String> {
    let p = &entry.value;
    let Evaluated {
        metal,
        rough,
        color,
        mut extra,
    } = evaluate(p, local, duration);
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
            plane_aspect: d.extra.plane_aspect,
            text_cells: d.extra.text_cells,
            fps: d.extra.fps,
            cull: d.extra.cull,
            no_shadow: d.extra.no_shadow,
            noise: d.extra.noise.clone(),
            additive: d.extra.additive,
            ..extra.clone()
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-5, "{a} != {b}");
    }

    #[test]
    fn presets_match_upstream_values() {
        let e = evaluate(&json!({"Preset": "Glass"}), 0, 1);
        close(e.metal, 0.);
        close(e.rough, 0.05);
        close(e.extra.coat[0], 0.);
        close(e.extra.coat[1], 1.);
        close(e.extra.coat[2], 1.45);
        assert_eq!(e.color, [1.; 4]);

        let e = evaluate(&json!({"Preset": 7, "EmissiveIntensity": 1.0}), 0, 1);
        close(e.metal, 0.);
        close(e.rough, 0.5);
        close(e.extra.coat[0], 0.);
        close(e.extra.coat[1], 0.);
        close(e.extra.emission[3], 2.5);
        assert_eq!(e.color, [1.; 4]);

        let e = evaluate(
            &json!({"Preset": "SubsurfaceSkin", "Subsurface": 0.1}),
            0,
            1,
        );
        close(e.metal, 0.);
        close(e.rough, 0.42);
        close(e.extra.coat[0], 0.12);
        assert_eq!(e.extra.skin, [1., 0.25, 0.12, 0.75]);
        assert_eq!(e.color, [1.; 4]);

        let e = evaluate(
            &json!({"Preset": "ShadowCatcher", "TintColor": "#FF8040"}),
            0,
            1,
        );
        assert!(e.extra.catcher);
        close(e.metal, 0.);
        close(e.rough, 0.9);
        // ShadowCatcher preserves the user tint instead of forcing white.
        close(e.color[0], srgb_to_linear(1.0));
        close(e.color[1], srgb_to_linear(128. / 255.));
        close(e.color[2], srgb_to_linear(64. / 255.));
        close(e.color[3], 1.0);

        let e = evaluate(
            &json!({"Preset": "Velvet", "Sheen": 0.2, "Clearcoat": 0.4}),
            0,
            1,
        );
        close(e.extra.coat[0], 0.);
        close(e.extra.coat[3], 0.85);
        close(e.metal, 0.);
        close(e.rough, 0.78);
    }

    #[test]
    fn custom_params_match_upstream_clamps_and_defaults() {
        let p = json!({
            "Preset": "Custom",
            "Metallic": 2.0,
            "Roughness": 0.0,
            "Clearcoat": 1.5,
            "Transmission": 0.25,
            "Ior": 9.0,
            "Sheen": -1.0,
            "Subsurface": 0.6,
            "EmissiveColor": "#FF0000",
            "EmissiveIntensity": 50.0,
            "Anisotropic": 0.7,
            "AnisotropicRotation": 90.0,
            "NormalStrength": 9.0,
            "UvScale": 0.001,
        });
        let e = evaluate(&p, 0, 1);
        close(e.metal, 1.);
        close(e.rough, 0.04);
        close(e.extra.coat[0], 1.);
        close(e.extra.coat[1], 0.25);
        close(e.extra.coat[2], 2.5);
        close(e.extra.coat[3], 0.);
        close(e.extra.skin[3], 0.6);
        close(e.extra.emission[0], 1.);
        close(e.extra.emission[1], 0.);
        close(e.extra.emission[3], 50.0); // no 20x upper clamp upstream
        close(e.extra.brush[0], 0.7);
        close(e.extra.brush[1], std::f32::consts::FRAC_PI_2);
        close(e.extra.brush[2], 5.0);
        close(e.extra.brush[3], 0.05);
    }

    #[test]
    fn default_subsurface_color_is_exact_upstream_default() {
        let e = evaluate(&json!({"Preset": "Custom"}), 0, 1);
        close(e.extra.skin[0], 1.0);
        close(e.extra.skin[1], 0.22322795);
        close(e.extra.skin[2], 0.10224173);
        close(e.extra.skin[3], 0.0);
        assert!(e.extra.glow.is_none());
        assert_eq!(e.extra.glow_flags, [false; 2]);
        close(e.extra.wire_width, 0.0);
    }
}
