use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraSettings {
    pub position: [f32; 3],
    pub focal_length: f32,
    pub focal_distance: f32,
    pub aperture: f32,
    pub target_layer_start: Option<usize>,
    pub target_layer_end: Option<usize>,
    pub fov: Option<f32>,
    pub shake: f32,
    pub exclude_fixed_captions: bool,
    pub keyframes: Vec<CameraKeyframe>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraKeyframe {
    pub frame: u64,
    pub position: [f32; 3],
}

impl Default for CameraSettings {
    fn default() -> Self {
        Self {
            position: [0.; 3],
            focal_length: 1_000.,
            focal_distance: 0.,
            aperture: 0.,
            target_layer_start: None,
            target_layer_end: None,
            fov: None,
            shake: 0.,
            exclude_fixed_captions: false,
            keyframes: Vec::new(),
        }
    }
}

impl CameraSettings {
    pub fn view_at(&self, frame: u64, width: u32) -> ([f32; 3], f32) {
        let mut position = self.position_at(frame);
        if self.shake > 0. {
            let t = frame as f32;
            position[0] += self.shake * (t * 0.173).sin();
            position[1] += self.shake * (t * 0.137 + 1.7).sin();
        }
        let focal = self.fov.map_or(self.focal_length, |degrees| {
            width as f32 / (2. * (degrees.to_radians() * 0.5).tan())
        });
        (position, focal)
    }

    pub fn validate(&self) -> bool {
        let valid_position = |position: [f32; 3]| {
            position.into_iter().all(|value| (-100_000. ..=100_000.).contains(&value))
        };
        valid_position(self.position)
            && self.keyframes.iter().all(|key| valid_position(key.position))
            && self.keyframes.windows(2).all(|pair| pair[0].frame < pair[1].frame)
            && (10. ..=100_000.).contains(&self.focal_length)
            && (-100_000. ..=100_000.).contains(&self.focal_distance)
            && (0. ..=100.).contains(&self.aperture)
            && self.target_layer_start.zip(self.target_layer_end).is_none_or(|(start, end)| start <= end)
            && self.fov.is_none_or(|fov| (1. ..=179.).contains(&fov))
            && (0. ..=100.).contains(&self.shake)
    }

    pub fn position_at(&self, frame: u64) -> [f32; 3] {
        let Some(first) = self.keyframes.first() else { return self.position };
        if frame <= first.frame { return first.position; }
        let Some(pair) = self.keyframes.windows(2).find(|pair| frame <= pair[1].frame) else {
            return self.keyframes.last().unwrap().position;
        };
        let amount = (frame - pair[0].frame) as f32 / (pair[1].frame - pair[0].frame) as f32;
        std::array::from_fn(|axis| pair[0].position[axis] + (pair[1].position[axis] - pair[0].position[axis]) * amount)
    }
}

pub struct CameraView<'a> {
    camera: &'a CameraSettings,
    position: [f32; 3],
    focal: f32,
}

impl<'a> CameraView<'a> {
    pub fn new(camera: &'a CameraSettings, frame: u64, width: u32) -> Self {
        let (position, focal) = camera.view_at(frame, width);
        Self { camera, position, focal }
    }

    pub fn targets(&self, layer: usize, fixed_caption: bool) -> bool {
        self.camera.target_layer_start.is_none_or(|start| layer >= start)
            && self.camera.target_layer_end.is_none_or(|end| layer <= end)
            && !(self.camera.exclude_fixed_captions && fixed_caption)
    }

    /// Perspective factor and camera origin for a world-space Z coordinate.
    pub fn perspective(&self, z: f32) -> Option<(f32, [f32; 2])> {
        let [x, y, camera_z] = self.position;
        let distance = self.focal - (z - camera_z);
        (distance > 1.).then(|| (self.focal / distance, [x, y]))
    }
}

// Untargeted layers use their own near plane, without the camera's one-unit margin.
pub fn depth_projection(z: f32) -> Option<f32> {
    (z < 1_000.).then(|| 1. / (1. - z / 1_000.))
}

pub struct Projection {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub blur: f32,
}

/// Sample [x, y, scale] only if the point is in front of the near plane.
pub fn project(view: Option<&CameraView<'_>>, z: f32, transform: impl FnOnce() -> [f32; 3]) -> Option<Projection> {
    let (perspective, [x, y], blur) = if let Some(view) = view {
        let (perspective, origin) = view.perspective(z)?;
        let depth = z - view.position[2];
        let blur = ((depth - view.camera.focal_distance).abs() * view.camera.aperture / view.focal).clamp(0., 250.);
        (perspective, origin, blur)
    } else {
        (depth_projection(z)?, [0., 0.], 0.)
    };
    let [source_x, source_y, scale] = transform();
    Some(Projection {
        x: (source_x - x) * perspective,
        y: (source_y - y) * perspective,
        scale: scale * perspective,
        blur,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_camera_holds_endpoints_and_interpolates_between_keys() {
        let mut camera: CameraSettings = serde_json::from_str(r#"{"keyframes":[
            {"frame":2,"position":[2,4,6]}, {"frame":6,"position":[10,0,-2]}
        ]}"#).unwrap();
        assert!(camera.validate());
        assert_eq!(camera.view_at(0, 1920), ([2., 4., 6.], 1_000.));
        assert_eq!(camera.position_at(3), [4., 3., 4.]);
        assert_eq!(camera.position_at(7), [10., 0., -2.]);
        camera.keyframes[1].frame = 2;
        assert!(!camera.validate());
        camera.keyframes[1].frame = 6;
        camera.keyframes[0].position[1] = f32::NAN;
        assert!(!camera.validate());
    }

    #[test]
    fn layer_bounds_are_inclusive_and_captions_can_be_excluded_inside_them() {
        let camera = CameraSettings {
            target_layer_start: Some(1), target_layer_end: Some(2),
            exclude_fixed_captions: true, ..Default::default()
        };
        let view = CameraView::new(&camera, 0, 1920);
        assert!(!view.targets(0, false));
        assert!(view.targets(1, false));
        assert!(view.targets(2, false));
        assert!(!view.targets(2, true));
        assert!(!view.targets(3, false));
    }

    #[test]
    fn camera_and_untargeted_depth_have_distinct_near_planes() {
        let camera = CameraSettings::default();
        let view = CameraView::new(&camera, 0, 1920);
        assert!(project(Some(&view), 999., || unreachable!()).is_none());
        assert!(project(Some(&view), 998.5, || [1.; 3]).is_some());
        assert!(project(None, 999., || [1.; 3]).is_some());
        assert!(project(None, 1_000., || unreachable!()).is_none());
    }

    #[test]
    fn fov_overrides_focal_length_and_blur_uses_camera_relative_depth() {
        let camera = CameraSettings {
            position: [4., -2., 100.], fov: Some(90.), focal_distance: 200.,
            aperture: 20., ..Default::default()
        };
        let view = CameraView::new(&camera, 0, 1600);
        let sample = |z| project(Some(&view), z, || [12., -8., 30.]).unwrap();
        let p = sample(500.);
        assert!((p.x - 16.).abs() < 0.001 && (p.y + 12.).abs() < 0.001);
        assert!((p.scale - 60.).abs() < 0.001 && (p.blur - 5.).abs() < 0.001);
        assert_eq!(sample(300.).blur, 0.);
        assert_eq!(sample(-20_000.).blur, 250.);
    }
}
