mod kernel_api;
use kernel_api::{Batch, Geometry, Kind};

/// # Safety
/// `batches` must point to `len` valid batches and `output` to distinct writable
/// storage for one Geometry per shape, or three (left, right, top) per cube.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svvm_kernel_v1(
    batches: *const Batch,
    len: usize,
    size: f32,
    color_argb: u32,
    seed: u64,
    mut output: *mut Geometry,
) {
    let mut rng = seed.max(1);
    let mut random = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 40) as f32 / 16_777_215.
    };
    let mut emit = |geometry| unsafe {
        output.write(geometry);
        output = output.add(1);
    };
    let square = Geometry { width: size, height: size, color_argb, ..Geometry::default() };
    for spec in unsafe { std::slice::from_raw_parts(batches, len) } {
        if spec.kind == Kind::Cube {
            let faces = [
                (-0.25, 0.125, 0.5, 0_f32, 0.5_f32, 0.8),
                (0.25, 0.125, 0.5, 0., -0.5, 0.55),
                (0., -0.25, 0.25, 2., -0.5, 1.),
            ].map(|(dx, dy, height, slope_x, slope_y, shade)| {
                let mut color = color_argb.to_be_bytes();
                for channel in &mut color[1..] {
                    *channel = (f32::from(*channel) * shade).round() as u8;
                }
                Geometry {
                    x: dx * size,
                    y: spec.y + dy * size,
                    width: size / 2.,
                    height: height * size,
                    color_argb: u32::from_be_bytes(color),
                    angle_x: slope_x.atan().to_degrees(),
                    angle_y: slope_y.atan().to_degrees(),
                }
            });
            for index in 0..spec.count {
                let center = spec.x + index as f32 * size;
                for face in faces {
                    emit(Geometry { x: center + face.x, ..face });
                }
            }
            continue;
        }
        for index in 0..spec.count {
            let (x, y) = match spec.kind {
                Kind::Circle => {
                    let angle = std::f32::consts::TAU * index as f32 / spec.count as f32;
                    (spec.x + spec.radius * angle.cos(), spec.y + spec.radius * angle.sin())
                }
                Kind::Particle => (
                    spec.x + (random() - 0.5) * spec.radius * 2.,
                    spec.y + (random() - 0.5) * spec.radius * 2.,
                ),
                Kind::Repeat => (spec.x + index as f32 * size, spec.y),
                Kind::Cube => unreachable!(),
            };
            emit(Geometry { x, y, ..square });
        }
    }
}
