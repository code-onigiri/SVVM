use super::*;

pub(super) const SPECS: &[Spec] = &[
    spec(
        "CameraFovEffect",
        "視野角",
        "変形",
        &[
            choice("Mode", "モード", 0, &["Perspective", "FixedCamera"]),
            anim("Fov", "視野角", 56.7380926, 0., 179.9),
        ],
    ),
    spec(
        "CameraShakeEffect",
        "手ぶれカメラ",
        "変形",
        &[
            anim("X", "X", 10., 0., 100000.).slider(0., 500.),
            anim("Y", "Y", 10., 0., 100000.).slider(0., 500.),
            anim("Z", "Z", 10., 0., 100000.).slider(0., 500.),
            anim("Yaw", "水平回転", 5., 0., 100000.).slider(0., 360.),
            anim("Pitch", "垂直回転", 5., 0., 100000.).slider(0., 360.),
            anim("Roll", "傾き", 5., 0., 100000.).slider(0., 360.),
            anim("Span", "間隔", 0.5, 0., 100000.).slider(0., 0.25),
        ],
    ),
    spec(
        "CameraPositionEffect",
        "カメラ位置",
        "変形",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Z", "Z", 0., -100000., 100000.),
            anim("RotationX", "回転X", 0., -100000., 100000.),
            anim("RotationY", "回転Y", 0., -100000., 100000.),
            anim("RotationZ", "回転Z", 0., -100000., 100000.),
            choice(
                "FovMode",
                "視野角変更",
                0,
                &["None", "Perspective", "FixedCamera"],
            ),
            anim("Fov", "視野角", 56.7380926, 0., 179.9),
        ],
    ),
    spec(
        "CameraLookAtEffect",
        "注目カメラ",
        "変形",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Z", "Z", 0., -100000., 100000.),
            anim("LookAtX", "注目X", 0., -100000., 100000.),
            anim("LookAtY", "注目Y", 0., -100000., 100000.),
            anim("LookAtZ", "注目Z", 1000., -100000., 100000.),
            anim("RotationZ", "回転Z", 0., -100000., 100000.),
            choice(
                "FovMode",
                "視野角変更",
                0,
                &["None", "Perspective", "FixedCamera"],
            ),
            anim("Fov", "視野角", 56.7380926, 0., 179.9),
        ],
    ),
    spec(
        "CameraWraparoundEffect",
        "カメラ周回",
        "変形",
        &[
            anim("X", "X", 0., -100000., 100000.),
            anim("Y", "Y", 0., -100000., 100000.),
            anim("Z", "Z", 0., -100000., 100000.),
            anim("Radius", "半径", 1000., -100000., 100000.),
            anim("RotationY", "水平回転", 0., -100000., 100000.),
            anim("RotationX", "垂直回転", 0., -100000., 100000.),
            anim("RotationZ", "回転Z", 0., -100000., 100000.),
            choice(
                "FovMode",
                "視野角変更",
                0,
                &["None", "Perspective", "FixedCamera"],
            ),
            anim("Fov", "視野角", 56.7380926, 0., 179.9),
        ],
    ),
    spec(
        "BillboardEffect",
        "ビルボード",
        "変形",
        &[choice(
            "Mode",
            "モード",
            1,
            &["None", "Spherical", "Cylindrical"],
        )],
    ),
    spec(
        "MotionTrackingEffect",
        "モーショントラッキング",
        "変形",
        &[
            scalar("Smooth", "平滑化", 0., 0., 100.),
            flag("IsReverce", "反転", false),
            flag("IsReverseZoom", "ズーム反転", false),
            flag("IsFixedSize", "サイズ固定", false),
            scalar("ControlPointVisibleSeconds", "制御点表示秒数", 1., 0., 60.),
            flag("IsOnlyCurrentFrameRectLine", "現在フレームのみ表示", true),
        ],
    )
    .text("Path"),
    spec(
        "DrawLazyEffectEffect",
        "遅延",
        "加工",
        &[
            flag("IsXYZ", "XYZ", false),
            flag("IsOpacity", "不透明度", false),
            flag("IsZoom", "拡大率", false),
            flag("IsRotation", "回転", false),
            flag("IsInvert", "反転", false),
            flag("IsCamera", "カメラ", false),
        ],
    ),
];

const SPECIAL: &[&str] = &[
    "CameraFovEffect",
    "CameraShakeEffect",
    "CameraPositionEffect",
    "CameraLookAtEffect",
    "CameraWraparoundEffect",
    "BillboardEffect",
    "MotionTrackingEffect",
];

type Context<'a> = Video<'a>;
fn special(id: &str) -> bool {
    SPECIAL.contains(&id)
}
fn standard(source: &ClipEffect) -> Option<&Effect> {
    match source.base() {
        ClipEffect::Standard(effect) => Some(effect),
        _ => None,
    }
}
fn context<'a>(parent: &Context<'a>, source: &'a ClipEffect, effect: &'a Effect) -> Context<'a> {
    Context {
        effect,
        source,
        project: parent.project,
        assets: parent.assets,
        clip: parent.clip,
        preview: parent.preview,
        scale: parent.scale,
        fps: parent.fps,
        duration: parent.duration,
        width: parent.width,
        height: parent.height,
        seed: parent.seed,
        is_text: parent.is_text,
        error: std::cell::RefCell::new(None),
    }
}
// Compose the image origin and its two unit axes before projecting. The
// raster dimensions are not known until FFmpeg evaluates the filter graph.
#[derive(Clone, Copy)]
struct Camera {
    origin: [f64; 3],
    right: [f64; 3],
    down: [f64; 3],
    distance: f64,
    zoom: f64,
    billboard: u8,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            origin: [0.; 3],
            right: [1., 0., 0.],
            down: [0., 1., 0.],
            distance: 1000.,
            zoom: 1.,
            billboard: 0,
        }
    }
}

impl Camera {
    fn fov(&mut self, height: u32, degrees: f64, fixed: bool) {
        let distance = height as f64 / (2. * (degrees.max(0.1).to_radians() / 2.).tan());
        self.distance = if fixed {
            1000.
        } else if degrees < 0.1 {
            f64::INFINITY
        } else {
            distance
        };
        self.zoom = if fixed { distance / 1000. } else { 1. };
    }

    fn transform(&mut self, shift: [f64; 3], pivot: f64, [yaw, pitch, roll]: [f64; 3]) {
        let (sy, cy) = yaw.to_radians().sin_cos();
        let (sx, cx) = pitch.to_radians().sin_cos();
        let (sz, cz) = roll.to_radians().sin_cos();
        let rotate = |[x, y, z]: [f64; 3]| {
            let (x, z) = (cy * x + sy * z, cy * z - sy * x);
            let (y, z) = (cx * y - sx * z, cx * z + sx * y);
            [cz * x - sz * y, sz * x + cz * y, z]
        };
        self.origin = rotate(std::array::from_fn(|i| self.origin[i] + shift[i]));
        self.origin[2] += pivot;
        self.right = rotate(self.right);
        self.down = rotate(self.down);
    }

    fn apply(&mut self, ctx: &Context<'_>) {
        let n = |i| f64::from(ctx.n(i));
        let id = ctx.id();
        match id {
            "CameraFovEffect" => return self.fov(ctx.height, n(1), ctx.on(0)),
            "BillboardEffect" => {
                self.billboard = n(0) as u8;
                return;
            }
            "CameraPositionEffect" if ctx.on(6) => self.fov(ctx.height, n(7), n(6) == 2.),
            "CameraLookAtEffect" | "CameraWraparoundEffect" if ctx.on(7) => {
                self.fov(ctx.height, n(8), n(7) == 2.)
            }
            _ => {}
        }
        let eye = if self.distance.is_finite() {
            self.distance
        } else {
            1000.
        };
        match id {
            "CameraShakeEffect" => {
                let [x, y, z, yaw, pitch, roll] = std::array::from_fn(|i| shake_value(ctx, i));
                self.transform([x, y, z - eye], eye, [yaw, pitch, roll]);
            }
            "CameraPositionEffect" => {
                self.transform([-n(0), -n(1), n(2) - eye], eye, [n(4), n(3), n(5)])
            }
            "CameraWraparoundEffect" => {
                self.transform([-n(0), -n(1), -n(2)], eye - n(3), [-n(4), -n(5), n(6)])
            }
            "CameraLookAtEffect" => {
                let (x, y, z) = (n(0) - n(3), n(1) - n(4), n(5) - n(2));
                let yaw = -x.atan2(z).to_degrees();
                let pitch = y.atan2(x.hypot(z)).to_degrees();
                self.transform([-n(0), -n(1), n(2) - eye], eye, [yaw, pitch, n(6)]);
            }
            _ => unreachable!(),
        }
    }

    fn emit(mut self, out: &mut String, ctx: &Context<'_>) -> bool {
        if self.billboard == 1 {
            self.right = [1., 0., 0.];
            self.down = [0., 1., 0.];
        } else if self.billboard == 2 {
            let [a, b, c] = self.right;
            let [d, e, f] = self.down;
            let normal = [b * f - c * e, c * d - a * f, a * e - b * d];
            if normal[0].hypot(normal[2]) > 0.001 {
                let (s, c) = normal[0].atan2(normal[2]).sin_cos();
                self.right = std::array::from_fn(|i| self.right[i] * c + normal[i] * s);
            }
        }
        if self.origin == [0.; 3]
            && self.right == [1., 0., 0.]
            && self.down == [0., 1., 0.]
            && self.zoom == 1.
        {
            return false;
        }
        let corners = std::array::from_fn(|i| {
            let sx = if i & 1 == 0 { -0.5 } else { 0.5 };
            let sy = if i < 2 { -0.5 } else { 0.5 };
            let coord = |axis: usize| {
                format!(
                    "({}+(W-1)*({})+(H-1)*({}))",
                    self.origin[axis] * f64::from(ctx.scale),
                    sx * self.right[axis],
                    sy * self.down[axis]
                )
            };
            let inv = 1. / (self.distance * f64::from(ctx.scale));
            let factor = format!("({}/max(0.0001,1-{}*{inv}))", self.zoom, coord(2));
            (
                format!("((W-1)/2+{}*{factor})", coord(0)),
                format!("((H-1)/2+{}*{factor})", coord(1)),
            )
        });
        emit_quad(out, &corners, [ctx.width, ctx.height]);
        true
    }
}
fn perspective_time(ctx: &Context<'_>, expression: &str) -> String {
    let frame_time = format!("((in-1+{})/{})", ctx.clip.start_frame, ctx.fps);
    ctx.time(expression, &frame_time)
}
fn shake_value(ctx: &Context<'_>, parameter: usize) -> f64 {
    if !ctx.animated(parameter) && ctx.n(parameter) == 0. {
        return 0.;
    }
    let frame = ctx.preview.unwrap_or(ctx.clip.start_frame);
    let frame = frame.saturating_sub(ctx.clip.start_frame) as f64;
    let span = f64::from(ctx.n(6));
    let seed = ctx.seed.wrapping_add(parameter as u64 * 0x9e37_79b9) as u32;
    let noise = |index: f64| {
        let n = ((index + f64::from(seed)) * 12.9898).sin() * 43758.5453;
        n - n.floor()
    };
    let sample = if span == 0. {
        noise(frame)
    } else {
        let t = frame / ctx.fps / span;
        let [a, b, c, d] = [-1., 0., 1., 2.].map(|i| noise(t.floor() + i));
        let u = t.fract();
        b + 0.5
            * u
            * ((c - a) + u * ((2. * a - 5. * b + 4. * c - d) + u * (-a + 3. * b - 3. * c + d)))
    };
    (sample - 0.5) * f64::from(ctx.n(parameter))
}
fn emit_quad(out: &mut String, corners: &[(String, String); 4], canvas: [u32; 2]) {
    // Pad cannot evaluate frame counters. Use a stable, viewport-bounded margin for moving quads.
    let margin = |axis: usize, size: &str| {
        let limit = canvas[axis].div_ceil(2);
        let mut extent = "0".to_string();
        for point in corners {
            let coordinate = if axis == 0 { &point.0 } else { &point.1 };
            if coordinate.contains("in-1+") {
                return (limit + 2).to_string();
            }
            let coordinate = coordinate.replace('W', "iw").replace('H', "ih");
            extent = format!("max({extent},abs(({coordinate})-({size}-1)/2))");
        }
        format!("ceil(clip(({extent})-({size}-1)/2,0,{limit}))+2")
    };
    let mx = margin(0, "iw");
    let my = margin(1, "ih");
    write!(out,
        "format=gbrap,pad=w='iw+2*({mx})':h='ih+2*({my})':x=(ow-iw)/2:y=(oh-ih)/2:color=black@0,perspective=x0='{}':y0='{}':x1='{}':y1='{}':x2='{}':y2='{}':x3='{}':y3='{}':sense=destination:eval=frame,format=rgba,",
        corners[0].0, corners[0].1, corners[1].0, corners[1].1, corners[2].0, corners[2].1, corners[3].0, corners[3].1
    ).unwrap();
}

fn json_number(value: &serde_json::Value, key: &str) -> Option<f64> {
    value
        .get(key)
        .or_else(|| value.get(key.to_ascii_lowercase()))?
        .as_f64()
}
fn tracking_expr(values: &[f64], frame: &str) -> String {
    fn branch(out: &mut String, values: &[f64], start: usize) {
        if values.len() == 1 {
            write!(out, "{}", values[0]).unwrap();
            return;
        }
        let mid = values.len() / 2;
        write!(out, "if(lt(ld(9),{}),", start + mid).unwrap();
        branch(out, &values[..mid], start);
        out.push(',');
        branch(out, &values[mid..], start + mid);
        out.push(')');
    }
    if let Ok(i) = frame.parse::<usize>() {
        return values[i.min(values.len() - 1)].to_string();
    }
    let mut expr = format!("(st(9,{frame});");
    branch(&mut expr, values, 0);
    expr.push(')');
    expr
}
fn tracking(out: &mut String, ctx: &Context<'_>) -> Result<(), String> {
    if ctx.text().is_empty() {
        return Ok(());
    }
    let path: serde_json::Value =
        serde_json::from_str(ctx.text()).map_err(|e| format!("invalid Path data: {e}"))?;
    let rects = path
        .get("Rects")
        .or_else(|| path.get("rects"))
        .and_then(serde_json::Value::as_array)
        .ok_or("Path.Rects is missing")?;
    if rects.is_empty() {
        return Ok(());
    }
    let mut left = Vec::with_capacity(rects.len());
    let mut top = Vec::with_capacity(rects.len());
    let mut right = Vec::with_capacity(rects.len());
    let mut bottom = Vec::with_capacity(rects.len());
    for rect in rects {
        left.push(json_number(rect, "Left").ok_or("Path rect Left is missing")?);
        top.push(json_number(rect, "Top").ok_or("Path rect Top is missing")?);
        right.push(json_number(rect, "Right").ok_or("Path rect Right is missing")?);
        bottom.push(json_number(rect, "Bottom").ok_or("Path rect Bottom is missing")?);
    }
    let smooth = ctx.n(0).round() as usize;
    let smoothed = |values: &[f64]| -> Vec<f64> {
        let mut prefix = Vec::with_capacity(values.len() + 1);
        prefix.push(0.);
        for value in values {
            prefix.push(prefix.last().unwrap() + value);
        }
        (0..values.len())
            .map(|i| {
                let start = i.saturating_sub(smooth);
                let end = (i + smooth + 1).min(values.len());
                (prefix[end] - prefix[start]) / (end - start) as f64
            })
            .collect()
    };
    let first_center_x = (right[0] + left[0]) / 2.;
    let first_center_y = (bottom[0] + top[0]) / 2.;
    let first_w = right[0] - left[0];
    let first_h = bottom[0] - top[0];
    let last = rects.len() - 1;
    let last_left = left[last];
    let last_top = top[last];
    let last_right = right[last];
    let last_bottom = bottom[last];
    let (left, top, right, bottom) = (
        smoothed(&left),
        smoothed(&top),
        smoothed(&right),
        smoothed(&bottom),
    );
    let centers_x: Vec<_> = left.iter().zip(&right).map(|(l, r)| (l + r) / 2.).collect();
    let centers_y: Vec<_> = top.iter().zip(&bottom).map(|(t, b)| (t + b) / 2.).collect();
    let reverse = if ctx.on(1) { -1. } else { 1. };
    let mut zoom = vec![1.; rects.len()];
    if !ctx.on(3) && first_w > 0. && first_h > 0. {
        for i in 0..zoom.len() {
            zoom[i] = ((right[i] - left[i]) / first_w).max((bottom[i] - top[i]) / first_h);
        }
    }
    if ctx.on(2) {
        for factor in &mut zoom {
            if *factor != 0. {
                *factor = 1. / *factor;
            }
        }
    }
    let mut dx: Vec<_> = centers_x
        .iter()
        .map(|x| (x - first_center_x) * reverse * ctx.scale as f64)
        .collect();
    let mut dy: Vec<_> = centers_y
        .iter()
        .map(|y| (y - first_center_y) * reverse * ctx.scale as f64)
        .collect();
    dx.push(((last_left + last_right) / 2. - first_center_x) * reverse * ctx.scale as f64);
    dy.push(((last_top + last_bottom) / 2. - first_center_y) * reverse * ctx.scale as f64);
    zoom.push(if !ctx.on(3) && first_w > 0. && first_h > 0. {
        ((last_right - last_left) / first_w).max((last_bottom - last_top) / first_h)
    } else {
        1.
    });
    if ctx.on(2) {
        let last = zoom.last_mut().unwrap();
        if *last != 0. {
            *last = 1. / *last;
        }
    }
    if dx.iter().all(|x| *x == 0.) && dy.iter().all(|y| *y == 0.) && zoom.iter().all(|z| *z == 1.) {
        return Ok(());
    }
    let frame = perspective_time(ctx, &ctx.frame());
    let dx = tracking_expr(&dx, &frame);
    let dy = tracking_expr(&dy, &frame);
    let zoom = tracking_expr(&zoom, &frame);
    let corners = std::array::from_fn(|i| {
        let px = if i == 0 || i == 2 { "0" } else { "W-1" };
        let py = if i == 0 || i == 1 { "0" } else { "H-1" };
        (
            format!("((W-1)/2+(({px})-(W-1)/2)*({zoom})+({dx}))"),
            format!("((H-1)/2+(({py})-(H-1)/2)*({zoom})+({dy}))"),
        )
    });
    emit_quad(out, &corners, [ctx.width, ctx.height]);
    Ok(())
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    let Some(item_index) = v
        .clip
        .effects
        .iter()
        .position(|source| std::ptr::eq(source.base(), v.source.base()))
    else {
        return false;
    };
    let separators: Vec<_> = v
        .clip
        .effects
        .iter()
        .enumerate()
        .filter_map(|(i, source)| {
            let source = source.active()?;
            let effect = standard(source)?;
            (effect.entry.spec.id == "DrawLazyEffectEffect"
                && effect.values.get(5).copied().unwrap_or_default() != 0.)
                .then_some(i)
        })
        .collect();
    let start = separators
        .iter()
        .copied()
        .filter(|&i| i < item_index)
        .last();
    let end = separators.iter().copied().find(|&i| i > item_index);
    let entries: Vec<_> = v
        .clip
        .effects
        .iter()
        .enumerate()
        .filter(|(i, _)| start.is_none_or(|start| *i > start) && end.is_none_or(|end| *i < end))
        .filter_map(|(index, source)| {
            let source = source.active()?;
            standard(source)
                .filter(|e| special(e.entry.spec.id))
                .map(|effect| (index, source, effect))
        })
        .collect();
    let Some(current_index) = entries
        .iter()
        .position(|(_, source, _)| std::ptr::eq(source.base(), v.source.base()))
    else {
        return false;
    };
    if current_index + 1 < entries.len() {
        return false;
    }

    let mut camera = Camera::default();
    for (index, source, effect) in entries {
        let mut ctx = context(v, source, effect);
        ctx.seed = v.clip.id.wrapping_mul(65537).wrapping_add(index as u64);
        if ctx.id() == "MotionTrackingEffect" {
            if let Err(message) = tracking(out, &ctx) {
                v.fail(message);
                return false;
            }
        } else {
            camera.apply(&ctx);
        }
    }
    camera.emit(out, v)
}

pub(super) fn decode(
    id: &str,
    fields: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    if id == "MotionTrackingEffect" {
        if let Some(path) = fields.remove("Path") {
            fields.insert(
                "Path".into(),
                serde_json::Value::String(serde_json::to_string(&path).map_err(|e| e.to_string())?),
            );
        }
    }
    Ok(())
}

pub(super) fn encode(
    id: &str,
    fields: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    if id == "MotionTrackingEffect" {
        if let Some(path) = fields.remove("Path") {
            let json = path
                .as_str()
                .ok_or("MotionTrackingEffect.Path must be JSON text")?;
            if json.is_empty() {
                return Ok(());
            }
            let path = serde_json::from_str(json)
                .map_err(|e| format!("invalid MotionTrackingEffect.Path: {e}"))?;
            if crate::ymmp_export::contains_typed_object(&path) {
                return Err("Unexpected typed object in tracking path".into());
            }
            fields.insert("Path".into(), path);
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shake_uses_deterministic_centered_cubic_samples() {
        let project = Project::sample();
        let clip = crate::document::clip(18, "shake", 0, 3, ClipKind::Image);
        let effect = ENTRIES
            .iter()
            .find(|entry| entry.spec.id == "CameraShakeEffect")
            .unwrap()
            .create();
        assert_eq!(
            effect
                .entry
                .spec
                .params
                .iter()
                .map(|param| param.key)
                .collect::<Vec<_>>(),
            ["X", "Y", "Z", "Yaw", "Pitch", "Roll", "Span"]
        );
        assert_eq!(effect.values, [10., 10., 10., 5., 5., 5., 0.5]);
        let source = ClipEffect::Standard(Box::new(effect.clone()));
        let mut ctx = Video {
            assets: std::path::Path::new(""),
            effect: &effect,
            source: &source,
            project: &project,
            clip: &clip,
            preview: None,
            scale: 1.,
            fps: 25.,
            duration: 3. / 25.,
            width: project.width,
            height: project.height,
            seed: 42,
            is_text: false,
            error: RefCell::new(None),
        };
        ctx.preview = Some(0);
        let first = shake_value(&ctx, 0);
        assert!(first.abs() <= 5.);
        assert_eq!(first, shake_value(&ctx, 0));
        ctx.seed += 1;
        assert_ne!(first, shake_value(&ctx, 0));
        ctx.preview = Some(1);
        let next = shake_value(&ctx, 0);
        ctx.preview = Some(0);
        assert_ne!(next, shake_value(&ctx, 0));
    }

    #[test]
    fn camera_rotation_uses_current_eye_and_final_projection_uses_last_fov() {
        let mut camera = Camera::default();
        camera.transform([0., 0., -1000.], 1000., [30., 0., 0.]);
        camera.fov(1000, 90., true);
        assert!((camera.origin[0] + 500.).abs() < 1e-6);
        assert!((camera.zoom - 0.5).abs() < 1e-6);
        camera.fov(1000, 90., false);
        assert_eq!(camera.zoom, 1.);
        assert!((camera.distance - 500.).abs() < 1e-6);
    }
}
