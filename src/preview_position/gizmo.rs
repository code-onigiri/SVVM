#[derive(Clone, Copy)]
pub(super) struct Basis {
    pub directions: [[f32; 2]; 3],
    pub vectors: [[f32; 3]; 3],
    pub scales: [f32; 3],
    pub visible: [bool; 3],
}

const SCREEN_Z: f32 = std::f32::consts::FRAC_1_SQRT_2;
const WORLD: Basis = Basis {
    vectors: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
    directions: [[1., 0.], [0., 1.], [SCREEN_Z, -SCREEN_Z]],
    scales: [1.; 3],
    visible: [true; 3],
};

fn rotate(v: [f32; 3], [rx, ry, rz]: [f32; 3]) -> [f32; 3] {
    let (sx, cx) = rx.sin_cos();
    let y = v[1] * cx - v[2] * sx;
    let z = v[1] * sx + v[2] * cx;
    let (sy, cy) = ry.sin_cos();
    let x = v[0] * cy + z * sy;
    let z = -v[0] * sy + z * cy;
    let (sz, cz) = rz.sin_cos();
    [x * cz - y * sz, x * sz + y * cz, z]
}

fn project(v: [f32; 3]) -> Option<([f32; 2], f32)> {
    let screen = [v[0] + v[2] * SCREEN_Z, v[1] - v[2] * SCREEN_Z];
    let scale = screen[0].hypot(screen[1]);
    (scale > 1e-4).then_some(([screen[0] / scale, screen[1] / scale], scale))
}

pub(super) fn basis(local: bool, rotation_deg: [f32; 3]) -> Basis {
    if !local {
        return WORLD;
    }
    let rotation = rotation_deg.map(f32::to_radians);
    let mut basis = WORLD;
    for (axis, vector) in WORLD.vectors.into_iter().enumerate() {
        let vector = rotate(vector, rotation).map(|v| if v.abs() < 1e-6 { 0. } else { v });
        basis.vectors[axis] = vector;
        if let Some((direction, scale)) = project(vector) {
            basis.directions[axis] = direction;
            basis.scales[axis] = scale;
        } else {
            basis.visible[axis] = false;
        }
    }
    basis
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_basis_matches_renderer_rotation_and_marks_edge_on_axes_hidden() {
        let rotated = basis(true, [0., 0., 90.]);
        assert!((rotated.directions[0][0]).abs() < 1e-5);
        assert!((rotated.directions[0][1] - 1.).abs() < 1e-5);
        assert!((rotated.scales[0] - 1.).abs() < 1e-5);

        let edge_on = basis(true, [0., -45., 135.]);
        assert!(!edge_on.visible[0]);
        assert!(
            project([
                -std::f32::consts::FRAC_1_SQRT_2,
                std::f32::consts::FRAC_1_SQRT_2,
                1.
            ])
            .is_none()
        );
    }

    #[test]
    fn local_basis_preserves_projected_length_for_drag_sensitivity() {
        let tilted = basis(true, [0., 45., 0.]);
        assert!(tilted.visible[0]);
        assert!(tilted.scales[0] > 0. && tilted.scales[0] < 1.);
        assert!((tilted.directions[0][0].hypot(tilted.directions[0][1]) - 1.).abs() < 1e-5);
    }
}
