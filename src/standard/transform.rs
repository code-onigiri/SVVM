use super::*;

const HORIZONTAL: &[&str] = &["Origin", "Left", "Center", "Right", "Custom"];
const VERTICAL: &[&str] = &["Origin", "Top", "Center", "Bottom", "Custom"];
const AUTO_ZOOM_MODE: &[&str] = &["UpDown", "UpOnly", "DownOnly"];
const AUTO_ZOOM_TARGET: &[&str] = &["WidthHeight", "WidthOnly", "HeightOnly"];

pub(super) const SPECS: &[Spec] = &[
    spec(
        "DrawPositionEffect",
        "座標",
        "変形",
        &[
            anim("X", "X", 0., -100_000., 100_000.).slider(-500., 500.),
            anim("Y", "Y", 0., -100_000., 100_000.).slider(-500., 500.),
            anim("Z", "Z", 0., -100_000., 100_000.).slider(-500., 500.),
        ],
    ),
    spec(
        "ZoomEffect",
        "拡大縮小",
        "変形",
        &[
            anim("Zoom", "拡大率", 100., 0., 100_000.).slider(0., 100.),
            anim("ZoomX", "横方向", 100., 0., 100_000.).slider(0., 100.),
            anim("ZoomY", "縦方向", 100., 0., 100_000.).slider(0., 100.),
            flag("IsNearestNeighbor", "補間なし", false),
        ],
    ),
    spec(
        "RotateEffect",
        "回転",
        "変形",
        &[
            anim("X", "X", 0., -100_000., 100_000.).slider(-360., 360.),
            anim("Y", "Y", 0., -100_000., 100_000.).slider(-360., 360.),
            anim("Z", "Z", 0., -100_000., 100_000.).slider(-360., 360.),
            flag("Is3D", "3D", false),
        ],
    ),
    spec(
        "PolarDrawPositionEffect",
        "描画位置（極座標）",
        "変形",
        &[
            anim("Radius", "半径", 0., -100_000., 100_000.).slider(-500., 500.),
            anim("Angle", "角度", 0., -100_000., 100_000.).slider(-360., 360.),
            anim("Angle2", "角度2", 0., -100_000., 100_000.).slider(-360., 360.),
            flag("IsSyncRotation", "回転と同期", true),
        ],
    ),
    spec(
        "CenterPointEffect",
        "中心位置",
        "変形",
        &[
            choice("Horizontal", "横位置", 0, HORIZONTAL),
            choice("Vertical", "縦位置", 0, VERTICAL),
            anim("X", "X", 0., -100_000., 100_000.).slider(-500., 500.),
            anim("Y", "Y", 0., -100_000., 100_000.).slider(-500., 500.),
            flag("IsKeepPosition", "位置を維持", false),
        ],
    ),
    spec(
        "AutomaticZoomEffect",
        "画面内に収まるように拡大縮小",
        "変形",
        &[
            choice("AutomaticZoomMode", "拡大縮小", 2, AUTO_ZOOM_MODE),
            choice("AutomaticZoomTarget", "対象", 0, AUTO_ZOOM_TARGET),
            anim("AutomaticZoomMarginTop", "上下余白", 0., -100_000., 100_000.).slider(-100., 100.),
            anim("AutomaticZoomMarginLeft", "左右余白", 0., -100_000., 100_000.).slider(-100., 100.),
            flag("IgnoreRotation", "回転を無視", false),
        ],
    ),
    spec(
        "XYToPolarTransformEffect",
        "極座標変換（描画位置）",
        "変形",
        &[
            anim("XRange", "X範囲", 500., 0., 100_000.).slider(0., 500.),
            anim("ZRange", "Z範囲", 500., 0., 100_000.).slider(0., 500.),
            flag("IsClockwise", "時計回り", true),
            flag("IsSyncRotation", "回転と同期", true),
        ],
    ),
];

// YMM translates the local image by -pivot but adds +pivot to Draw only
// when KeepPosition is enabled. Draw is applied *after* rotation and zoom.
#[derive(Default)]
pub(crate) struct Draw {
    position: [String; 2],
    extent: [f32; 2],
    angles: [String; 3],
    distance: f32,
}

impl Draw {
    pub(crate) fn has_position(&self) -> bool {
        self.position.iter().any(|v| !v.is_empty())
    }
    pub(super) fn translate(&mut self, xy: [String; 2], bounds: [f32; 2]) {
        for (i, value) in xy.into_iter().enumerate() {
            if bounds[i] != 0. {
                write!(self.position[i], "+({value})").unwrap();
                self.extent[i] += bounds[i];
            }
        }
    }
    pub(crate) fn place(&self, mut x: String, mut y: String, scale: f32, time: &str) -> (String, String) {
        for (out, offset) in [&mut x, &mut y].into_iter().zip(&self.position) {
            if !offset.is_empty() {
                write!(out, "+(0{})*{scale}", offset.replace('T', time)).unwrap();
            }
        }
        (x, y)
    }
    pub(super) fn bake_position(&mut self, out: &mut String, v: &Video) -> bool {
        if self.extent == [0., 0.] {
            return false;
        }
        let [x, y] = std::mem::take(&mut self.extent);
        let [dx, dy] = std::mem::take(&mut self.position).map(|offset| format!("(0{offset})*{}", v.scale));
        oscillate::append_move(out, &dx, &dy, x, y, v)
    }
    pub(super) fn enter(&mut self, v: &Video) {
        let direction = v.n(0) as usize;
        let axis = usize::from(direction < 2);
        let length = [v.width, v.height][axis] as f32;
        let distance = if direction % 2 == 0 { -length } else { length };
        write!(self.position[axis], "+({distance}*({}))", entrance::factor(v)).unwrap();
        self.extent[axis] += length * v.scale;
    }
    pub(super) fn center(&mut self, out: &mut String, v: &Video) -> Result<bool, String> {
        let modes = [v.n(0) as usize, v.n(1) as usize];
        let keep = v.on(4);
        let mut size = [v.width as f32, v.height as f32];
        let mut fit = 1.;
        if modes.iter().any(|m| matches!(m, 1 | 3)) {
            if let Some(shape) = v.clip.geometry_at(v.preview.unwrap_or(v.clip.start_frame)) {
                if v.clip.line_path.is_some() || shape.kind == crate::document::ShapeKind::ConcentrationLine {
                    size = crate::export::shape_size(v.clip, shape, v.project, v.preview.unwrap_or(v.clip.start_frame)).into();
                } else if shape.kind != crate::document::ShapeKind::Background {
                    size = [shape.width, shape.height];
                }
            } else if matches!(v.clip.kind, ClipKind::Image | ClipKind::Video)
                && let Some(path) = &v.clip.source
            {
                let (w, h) = crate::probe_import_media(std::path::Path::new(path))?
                    .2
                    .ok_or("中心位置: 素材の寸法を取得できません")?;
                size = [w as f32, h as f32];
                if !v.clip.native_image_size {
                    fit = (v.width as f32 / size[0]).min(v.height as f32 / size[1]);
                }
            }
        }
        let mut bounds = [0.; 2];
        let pivot: [String; 2] = std::array::from_fn(|i| match modes[i] {
            1 | 3 => {
                let sign = if modes[i] == 1 { -0.5 } else { 0.5 };
                let property = [crate::document::TransformProperty::ShapeWidth, crate::document::TransformProperty::ShapeHeight][i];
                let keys = v.clip.keyframes(property);
                if v.preview.is_none() && keys.len() > 1 {
                    bounds[i] = crate::export::channel_extent(keys, 8192.) * v.scale / 2.;
                    format!("clip({},0,8192)*{sign}", clip_transform(v, property))
                } else {
                    bounds[i] = size[i] * v.scale / 2.;
                    (size[i] * sign).to_string()
                }
            }
            4 => {
                bounds[i] = v.extent(i + 2);
                v.p(i + 2)
            }
            _ => "0".into(),
        });
        if bounds == [0., 0.] {
            return Ok(false);
        }
        if keep {
            self.translate(std::array::from_fn(|i| format!("({})*{fit}", pivot[i])), bounds);
        }
        let [x, y] = pivot.map(|p| format!("-({p})*{}", v.scale));
        Ok(oscillate::append_move(out, &x, &y, bounds[0], bounds[1], v))
    }
    pub(super) fn rotation(&mut self, out: &mut String, v: &Video) -> bool {
        let first = match v.id() {
            "RepeatRotateEffect" => 4,
            "RandomRotateEffect" => 1,
            _ => 0,
        };
        let deferred = v.on(first + 3);
        let mut local = Self::default();
        let target = if deferred { self } else { &mut local };
        target.distance = 1000. * v.scale;
        for i in 0..3 {
            if !nonzero(v, &[first + i]) {
                continue;
            }
            let value = v.p(first + i);
            let angle = match v.id() {
                "RepeatRotateEffect" => oscillate::repeat_value(v, &value, v.on(3), false),
                "RandomRotateEffect" => format!("({value})*({}-0.5)", oscillate::rand_value(v, i)),
                "InOutRotateEffect" => format!("({value})*({})", entrance::factor(v)),
                _ => value,
            };
            let time = if i == 2 { "t".to_owned() } else { format!("((in+{})/{})", v.clip.start_frame, v.fps) };
            write!(target.angles[i], "+({})", v.time(&angle, &time)).unwrap();
        }
        !deferred && local.rotate(out)
    }
    pub(crate) fn rotate(&mut self, out: &mut String) -> bool {
        let [rx, ry, rz] = std::mem::take(&mut self.angles);
        if !rz.is_empty() {
            write!(out, "format=rgba,rotate=angle='(0{rz})*PI/180':ow='ceil(hypot(iw,ih))':oh=ow:c=black@0,").unwrap();
        }
        if rx.is_empty() && ry.is_empty() {
            return !rz.is_empty();
        }
        // Project Rz, Ry(-y), Rx(-x) onto the YMM 1000 px focal plane.
        // Two guard pixels keep the replicated border transparent.
        out.push_str("format=gbrap,pad=iw+4:ih+4:2:2:color=black@0,perspective=");
        let d = self.distance;
        for i in 0..4 {
            let x = if i % 2 == 0 { "-W/2" } else { "W/2" };
            let y = if i < 2 { "-H/2" } else { "H/2" };
            let setup = format!(
                "st(5,(0{rx})*PI/180);st(6,(0{ry})*PI/180);st(7,({x})*sin(ld(6)));st(8,{d}/max(1,{d}-ld(7)*cos(ld(5))+({y})*sin(ld(5))));"
            );
            write!(
                out,
                "x{i}='{setup}W/2+({x})*cos(ld(6))*ld(8)':y{i}='{setup}H/2+(({y})*cos(ld(5))+ld(7)*sin(ld(5)))*ld(8)':"
            )
            .unwrap();
        }
        out.push_str("sense=destination:eval=frame,format=rgba,");
        true
    }
}

fn nonzero(v: &Video<'_>, indexes: &[usize]) -> bool {
    indexes.iter().any(|&i| v.animated(i) || v.n(i) != 0.)
}

fn clip_transform(v: &Video<'_>, property: crate::document::TransformProperty) -> String {
    match v.preview {
        Some(frame) => v.clip.value_at(property, frame).to_string(),
        None => crate::export::value_expression(v.clip, property, v.project, "T"),
    }
}

fn projected_scale(v: &Video<'_>) -> String {
    format!(
        "(({})/100*{:.9})",
        clip_transform(v, crate::document::TransformProperty::Scale),
        1. / (1. - v.clip.depth.z / 1000.)
    )
}

fn min_expr(values: &[String]) -> String {
    values
        .iter()
        .rev()
        .skip(1)
        .fold(values.last().cloned().unwrap_or_else(|| "1".into()), |acc, value| format!("min({value},{acc})"))
}

fn clip_position_bound(v: &Video<'_>, property: crate::document::TransformProperty, value: f32) -> f32 {
    let keys = v.clip.keyframes(property);
    value.abs().max(crate::export::channel_extent(keys, 100_000.))
}

pub(super) fn render(out: &mut String, v: &Video<'_>) -> bool {
    match v.id() {
        "DrawPositionEffect" => {
            if !nonzero(v, &[2]) {
                return false;
            }
            let z = v.p(2);
            let depth = v.clip.depth.z;
            let ratio = format!("if(gt(1000-({depth})-({z}),0),(1000-({depth}))/(1000-({depth})-({z})),0)");
            super::oscillate::append_scale(out, &ratio, &ratio, v)
        }
        "ZoomEffect" => {
            if v.n(0) == 100. && v.n(1) == 100. && v.n(2) == 100. && !(0..3).any(|i| v.animated(i)) {
                return false;
            }
            let x = format!("(({})*({}))/10000", v.p(0), v.p(1));
            let y = format!("(({})*({}))/10000", v.p(0), v.p(2));
            super::oscillate::append_scale(out, &x, &y, v)
        }
        "PolarDrawPositionEffect" => {
            if !nonzero(v, &[0, 1, 2]) {
                return false;
            }
            let r = v.px(0);
            let a = v.p(1);
            let b = v.p(2);
            let x = format!("({r})*cos(({a})*PI/180)*cos(({b})*PI/180)");
            let y = format!("({r})*sin(({a})*PI/180)*cos(({b})*PI/180)");
            super::oscillate::append_move(out, &x, &y, v.extent(0), v.extent(0), v);
            if v.on(3) && nonzero(v, &[1, 2]) {
                let angle = format!("({a})+90");
                let tilt = format!("abs(cos(({b})*PI/180))");
                super::oscillate::append_scale(out, &tilt, "1", v);
                super::oscillate::append_rotate(out, &angle, v);
            }
            true
        }
        "AutomaticZoomEffect" => {
            let px = clip_transform(v, crate::document::TransformProperty::PositionX);
            let py = clip_transform(v, crate::document::TransformProperty::PositionY);
            let scale = projected_scale(v);
            let rotation =
                if v.on(4) { "0".to_owned() } else { clip_transform(v, crate::document::TransformProperty::Rotation) };
            let half_w = format!(
                "((abs(cos(({rotation})*PI/180))*iw+abs(sin(({rotation})*PI/180))*ih)/2*min({}/iw,{}/ih)*({scale}))",
                v.width, v.height
            );
            let half_h = format!(
                "((abs(sin(({rotation})*PI/180))*iw+abs(cos(({rotation})*PI/180))*ih)/2*min({}/iw,{}/ih)*({scale}))",
                v.width, v.height
            );
            let mx = v.p(3);
            let my = v.p(2);
            let mut limits = Vec::new();
            if v.n(1) != 2. {
                limits.push(format!("({}/2-({mx})-({px}))/max(1,{half_w})", v.width));
                limits.push(format!("({}/2+({px})-({mx}))/max(1,{half_w})", v.width));
            }
            if v.n(1) != 1. {
                limits.push(format!("({}/2-({my})-({py}))/max(1,{half_h})", v.height));
                limits.push(format!("({}/2+({py})-({my}))/max(1,{half_h})", v.height));
            }
            let min_zoom = if v.n(0) == 1. { "1" } else { "0" };
            let max_zoom = if v.n(0) == 2. { "1" } else { "1000000" };
            let zoom = format!("clip({}, {min_zoom}, {max_zoom})", min_expr(&limits));
            super::oscillate::append_scale(out, &zoom, &zoom, v)
        }
        "XYToPolarTransformEffect" => {
            let xr = v.p(0);
            let zr = v.p(1);
            let clockwise = if v.on(2) { "1" } else { "-1" };
            let px = clip_transform(v, crate::document::TransformProperty::PositionX);
            let py = clip_transform(v, crate::document::TransformProperty::PositionY);
            let angle = format!("if(eq({xr},0),PI/2,2*PI*({px})/({xr}))*{clockwise}");
            let radius = format!("-({py})");
            let new_x = format!("({radius})*sin({angle})");
            let new_y = format!("-({radius})*cos({angle})");
            let dx = format!("({new_x})-({px})");
            let dy = format!("({new_y})-({py})");
            let max_pos_x = clip_position_bound(v, crate::document::TransformProperty::PositionX, v.clip.position_x);
            let max_pos_y = clip_position_bound(v, crate::document::TransformProperty::PositionY, v.clip.position_y);
            super::oscillate::append_move(out, &dx, &dy, max_pos_x + max_pos_y, max_pos_x + max_pos_y, v);
            if v.on(3) {
                let tilt = format!("if(eq({zr},0),PI/2,2*PI*({})/({zr}))", v.clip.depth.z);
                let angle = format!("(({angle})*180/PI+170)");
                let width = format!("abs(cos({tilt}))");
                super::oscillate::append_scale(out, &width, "1", v);
                super::oscillate::append_rotate(out, &angle, v);
            }
            true
        }
        _ => unreachable!(),
    }
}
