use super::*;

#[derive(Default)]
pub(super) struct Environment(Option<(String, SystemTime, Arc<image::Rgb32FImage>)>);

impl Environment {
    fn load(&mut self, path: &str) -> Result<Arc<image::Rgb32FImage>, String> {
        let file = Path::new(path);
        if !file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("hdr"))
        {
            return Err("Expected Radiance HDR map".into());
        }
        let time = file
            .metadata()
            .and_then(|m| m.modified())
            .map_err(|e| e.to_string())?;
        if let Some((name, t, map)) = &self.0
            && name == path
            && *t == time
        {
            return Ok(map.clone());
        }
        let bytes = assets::read(file)?;
        let mut reader =
            image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Hdr);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(128 << 20);
        reader.limits(limits);
        let map = reader
            .decode()
            .map_err(|e| format!("HDR: {e}"))?
            .into_rgb32f();
        if map.width() == 0 || map.height() == 0 {
            return Err("Empty environment map".into());
        }
        let map = Arc::new(map);
        self.0 = Some((path.into(), time, map.clone()));
        Ok(map)
    }
}

pub(super) struct Lighting {
    pub post: post::Settings,
    pub lights: Vec<[[f32; 4]; 4]>,
    pub environment: Option<Arc<image::Rgb32FImage>>,
    pub rotation: f32,
    pub intensity: f32,
    pub defaults: [f32; 2],
    pub workbench: [f32; 4],
    pub solid_color: [f32; 4],
    pub background: [f32; 4],
}
impl Default for Lighting {
    fn default() -> Self {
        Self {
            lights: Vec::new(),
            environment: None,
            rotation: 0.,
            intensity: 1.,
            defaults: [0.35, 0.],
            workbench: [0.; 4],
            solid_color: [1.; 4],
            background: [0.; 4],
            post: Default::default(),
        }
    }
}

pub(super) fn sample(
    project: &Project,
    frame: u64,
    cache: &mut Environment,
) -> Result<Lighting, String> {
    let mut scene = Lighting::default();
    let mut map = None;
    let mut ibl = 1.;
    let mut caster = None;
    for clip in project
        .tracks
        .iter()
        .filter(|t| t.visible)
        .flat_map(|t| &t.clips)
    {
        if clip.hidden
            || frame < clip.start_frame
            || frame - clip.start_frame >= clip.duration_frames
        {
            continue;
        }
        let Some(shape) = clip.ymmp_opaque.as_ref().and_then(|m| m.shape.as_ref()) else {
            continue;
        };
        let p = &shape.shape_parameter;
        let get = |key, base| {
            primitive::value(p, key, base, frame - clip.start_frame, clip.duration_frames)
        };
        match crate::ymmp::iyahon_type_name(&shape.shape_type2) {
            Some("Lighting.D3DEnvironmentShapePlugin") => {
                scene.post.apply(
                    "D3DEnvironmentShapePlugin",
                    p,
                    frame - clip.start_frame,
                    clip.duration_frames,
                )?;
                if p["OverrideIblAndAmbient"] == true {
                    ibl = get("IblIntensity", 0.65).clamp(0., 5.);
                    scene.defaults[0] = get("AmbientIntensity", ibl).clamp(0., 5.);
                }
                if p["OverrideRenderEngine"] == true {
                    scene.workbench = [0.; 4];
                    scene.background = [0.; 4];
                    if p["RenderEngine"] == 2 || p["RenderEngine"] == "Workbench" {
                        let mode = match p["WorkbenchLighting"].as_str() {
                            Some("Flat") => 2.,
                            Some("MatCap") => 1.,
                            _ => get("WorkbenchLighting", 0.),
                        };
                        let color = match p["WorkbenchColorMode"].as_str() {
                            Some("Single") => 1.,
                            Some("ObjectRandom") => 2.,
                            Some("Normal") => 3.,
                            _ => get("WorkbenchColorMode", 0.),
                        };
                        scene.workbench = [
                            1. + mode,
                            color,
                            get("WorkbenchStudioRotation", 0.).to_radians(),
                            get("WorkbenchXRayAlpha", 1.).clamp(0.05, 1.),
                        ];
                        scene.solid_color = tint(&p["WorkbenchSingleColor"]);
                        scene.defaults[1] = if p["WorkbenchEnableShadow"] != false {
                            get("WorkbenchShadowIntensity", 0.5).clamp(0., 1.)
                        } else {
                            0.
                        };
                        if p["WorkbenchBackgroundMode"] == 1
                            || p["WorkbenchBackgroundMode"] == "SolidColor"
                        {
                            scene.background = tint(&p["WorkbenchBackgroundColor"]);
                        }
                        if p["WorkbenchEnableOutline"] == true {
                            scene.post.apply("D3DOutlineVideoEffect",&serde_json::json!({"Color":p["WorkbenchOutlineColor"],"Thickness":get("WorkbenchOutlineThickness",1.5)}),0,1)?;
                        }
                    }
                }
                if p["OverrideEnvironmentMap"] == true {
                    // Only the source resolved by the importer may be opened, not the opaque YMMP string.
                    map = clip.source.as_deref();
                    if map.is_none()
                        && p["EnvironmentMapPath"]
                            .as_str()
                            .is_some_and(|s| !s.trim().is_empty())
                    {
                        return Err("HDR 環境マップを再リンクしてください".into());
                    }
                    scene.rotation = get("EnvironmentRotation", 0.).to_radians();
                    scene.intensity = get("EnvironmentExposure", 1.).clamp(0., 10.)
                        * get("EnvironmentReflectionIntensity", 1.).clamp(0., 5.);
                }
            }
            Some("Lighting.D3DLightShapePlugin") => {
                if scene.lights.len() == 16 {
                    return Err("3D 光源は同時に16個までです".into());
                }
                let kind = match p["LightType"].as_str() {
                    Some("Point" | "1") => 1,
                    Some("Spot" | "2") => 2,
                    Some("Area" | "3") => 3,
                    _ => p["LightType"].as_u64().filter(|k| *k <= 3).unwrap_or(0),
                };
                if kind == 0 && p["CastShadow"] == true && caster.is_none() {
                    caster = Some((scene.lights.len(), get("ShadowIntensity", 1.).clamp(0., 1.)))
                }
                let at = |prop| clip.value_at(prop, frame);
                let [r, g, b, _] = tint(&p["LightColor"]);
                let (inner, outer) = if kind == 3 {
                    (get("AreaInnerAngle", 55.), get("AreaOuterAngle", 70.))
                } else {
                    (get("SpotInnerAngle", 15.), get("SpotOuterAngle", 30.))
                };
                let outer = outer.clamp(0.01, 90.);
                let mut d = [
                    get("DirectionX", 0.3),
                    get("DirectionY", -0.7),
                    get("DirectionZ", -1.),
                ];
                if d.iter().all(|v| v.abs() < 1e-6) {
                    d = [0., 0., -1.]
                }
                scene.lights.push([
                    [
                        at(T::PositionX),
                        -at(T::PositionY),
                        at(T::PositionZ),
                        kind as f32,
                    ],
                    [d[0], d[1], d[2], get("Range", 5000.).clamp(0., 100000.)],
                    [
                        r,
                        g,
                        b,
                        get("Intensity", 1.).clamp(0., 100.) * at(T::Opacity) / 100.,
                    ],
                    [
                        inner.clamp(0., outer - 0.01).to_radians().cos(),
                        outer.to_radians().cos(),
                        get("AreaWidth", 200.).clamp(0., 10000.),
                        get("AreaHeight", 200.).clamp(0., 10000.),
                    ],
                ]);
            }
            _ => {}
        }
    }
    if let Some((index, strength)) = caster {
        scene.lights.swap(0, index);
        scene.defaults[1] = strength;
    }
    scene.environment = map.map(|s| cache.load(s)).transpose()?;
    scene.intensity *= ibl;
    Ok(scene)
}
