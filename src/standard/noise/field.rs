const GRAD3: [[f32; 3]; 12] = [
    [1., 1., 0.], [-1., 1., 0.], [1., -1., 0.], [-1., -1., 0.],
    [1., 0., 1.], [-1., 0., 1.], [1., 0., -1.], [-1., 0., -1.],
    [0., 1., 1.], [0., -1., 1.], [0., 1., -1.], [0., -1., -1.],
];

#[inline]
fn hash(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    let mut h = seed ^ (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^ (h >> 16)
}

#[inline]
fn unit(h: u32) -> f32 { (h as f64 / u32::MAX as f64 * 2. - 1.) as f32 }

#[inline]
fn fade(t: f32) -> f32 { t * t * t * (t * (t * 6. - 15.) + 10.) }

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }

#[inline]
fn lattice(x: i32, y: i32, z: i32, seed: u32) -> f32 { unit(hash(x, y, z, seed)) }

fn value(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    let (ix, iy, iz) = (x.floor() as i32, y.floor() as i32, z.floor() as i32);
    let (fx, fy, fz) = (fade(x - x.floor()), fade(y - y.floor()), fade(z - z.floor()));
    let x00 = lerp(lattice(ix, iy, iz, seed), lattice(ix.wrapping_add(1), iy, iz, seed), fx);
    let x10 = lerp(lattice(ix, iy.wrapping_add(1), iz, seed), lattice(ix.wrapping_add(1), iy.wrapping_add(1), iz, seed), fx);
    let x01 = lerp(lattice(ix, iy, iz.wrapping_add(1), seed), lattice(ix.wrapping_add(1), iy, iz.wrapping_add(1), seed), fx);
    let x11 = lerp(lattice(ix, iy.wrapping_add(1), iz.wrapping_add(1), seed), lattice(ix.wrapping_add(1), iy.wrapping_add(1), iz.wrapping_add(1), seed), fx);
    lerp(lerp(x00, x10, fy), lerp(x01, x11, fy), fz)
}

fn perlin(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    let (ix, iy, iz) = (x.floor() as i32, y.floor() as i32, z.floor() as i32);
    let (fx, fy, fz) = (x - x.floor(), y - y.floor(), z - z.floor());
    let (u, v, w) = (fade(fx), fade(fy), fade(fz));
    let mut layers = [0.; 2];
    for dz in 0..2 {
        let mut rows = [0.; 2];
        for dy in 0..2 {
            let mut vals = [0.; 2];
            for dx in 0..2 {
                let h = hash(ix.wrapping_add(dx), iy.wrapping_add(dy), iz.wrapping_add(dz), seed) as usize % 12;
                let g = GRAD3[h];
                vals[dx as usize] = g[0] * (fx - dx as f32) + g[1] * (fy - dy as f32) + g[2] * (fz - dz as f32);
            }
            rows[dy as usize] = lerp(vals[0], vals[1], u);
        }
        layers[dz as usize] = lerp(rows[0], rows[1], v);
    }
    (lerp(layers[0], layers[1], w) * 0.9).clamp(-1., 1.)
}

fn distance(dx: f32, dy: f32, dz: f32, mode: usize) -> f32 {
    match mode {
        1 => dx.abs() + dy.abs() + dz.abs(),
        2 => dx.abs().max(dy.abs()).max(dz.abs()),
        _ => (dx * dx + dy * dy + dz * dz).sqrt(),
    }
}

fn cellular(x: f32, y: f32, z: f32, seed: u32, metric: usize, output: usize, voronoi: bool) -> f32 {
    let (ix, iy, iz) = (x.floor() as i32, y.floor() as i32, z.floor() as i32);
    let (mut first, mut second) = (f32::INFINITY, f32::INFINITY);
    let mut nearest = 0.;
    for dz in -1..=1 { for dy in -1..=1 { for dx in -1..=1 {
        let (cx, cy, cz) = (ix.wrapping_add(dx), iy.wrapping_add(dy), iz.wrapping_add(dz));
        let h = hash(cx, cy, cz, seed);
        let px = cx as f32 + unit(h ^ 0x68bc_21eb) * 0.5 + 0.5;
        let py = cy as f32 + unit(h ^ 0x02e5_be93) * 0.5 + 0.5;
        let pz = cz as f32 + unit(h ^ 0x967a_889b) * 0.5 + 0.5;
        let d = distance(x - px, y - py, z - pz, metric);
        if d < first { second = first; first = d; nearest = unit(h); }
        else if d < second { second = d; }
    } } }
    if voronoi {
        if output == 0 { nearest }
        else { // Approximate distance to the bisector, retaining a signed [-1,1] range.
            (second - first).mul_add(2., -1.).clamp(-1., 1.)
        }
    } else {
        match output {
            1 => (second * 0.5 - 1.).clamp(-1., 1.),
            2 => ((second - first) * 2. - 1.).clamp(-1., 1.),
            _ => (first * 0.5 - 1.).clamp(-1., 1.),
        }
    }
}

fn simplex(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    const F3: f32 = 1. / 3.;
    const G3: f32 = 1. / 6.;
    let s = (x + y + z) * F3;
    let (i, j, k) = ((x + s).floor() as i32, (y + s).floor() as i32, (z + s).floor() as i32);
    let t = (i as f32 + j as f32 + k as f32) * G3;
    let (x0, y0, z0) = (x - (i as f32 - t), y - (j as f32 - t), z - (k as f32 - t));
    let (i1, j1, k1, i2, j2, k2) = if x0 >= y0 {
        if y0 >= z0 { (1,0,0, 1,1,0) } else if x0 >= z0 { (1,0,0, 1,0,1) } else { (0,0,1, 1,0,1) }
    } else if y0 < z0 { (0,0,1, 0,1,1) } else if x0 < z0 { (0,1,0, 0,1,1) } else { (0,1,0, 1,1,0) };
    let offsets = [(0,0,0, x0,y0,z0), (i1,j1,k1, x0-i1 as f32+G3,y0-j1 as f32+G3,z0-k1 as f32+G3), (i2,j2,k2, x0-i2 as f32+2.*G3,y0-j2 as f32+2.*G3,z0-k2 as f32+2.*G3), (1,1,1, x0-1.+3.*G3,y0-1.+3.*G3,z0-1.+3.*G3)];
    let mut sum = 0.;
    for (ox, oy, oz, px, py, pz) in offsets {
        let q = 0.6 - px*px - py*py - pz*pz;
        if q > 0. {
            let g = GRAD3[hash(i.wrapping_add(ox), j.wrapping_add(oy), k.wrapping_add(oz), seed) as usize % 12];
            let dot = g[0]*px + g[1]*py + g[2]*pz;
            sum += q*q*q*q*dot;
        }
    }
    (sum * 32.).clamp(-1., 1.)
}

pub(super) fn sample(kind: usize, x: f32, y: f32, z: f32, seed: u32, distance_mode: usize, output: usize) -> f32 {
    match kind {
        0 => value(x, y, z, seed),
        1 => {
            // Hash the exact sample position: unlike block noise, adjacent points need not share a cell.
            let h = hash(x.to_bits() as i32, y.to_bits() as i32, z.to_bits() as i32, seed);
            unit(h)
        }
        2 => lattice(x.floor() as i32, y.floor() as i32, z.floor() as i32, seed),
        3 => perlin(x, y, z, seed),
        4 => cellular(x, y, z, seed, distance_mode, output, false),
        5 => cellular(x, y, z, seed, distance_mode, output, true),
        6 => simplex(x, y, z, seed),
        7 => {
            // A finite-difference curl component of a smooth scalar potential.
            let e = 0.01;
            ((value(x, y + e, z, seed) - value(x, y - e, z, seed))
                - (value(x, y, z + e, seed) - value(x, y, z - e, seed))) / (4. * e)
        }
        _ => unreachable!("unknown noise primitive"),
    }.clamp(-1., 1.)
}

#[cfg(test)]
mod tests {
    use super::sample;

    #[test]
    fn continuous_fields_vary_smoothly_and_repeat() {
        for kind in [0, 3, 6, 7] {
            let a = sample(kind, 0.37, 0.61, 0.23, 19, 0, 0);
            let b = sample(kind, 0.37, 0.61, 0.2301, 19, 0, 0);
            assert_eq!(a, sample(kind, 0.37, 0.61, 0.23, 19, 0, 0));
            assert!((a - b).abs() < 0.02, "kind {kind}: {a} vs {b}");
            assert!((-1. ..=1.).contains(&a));
        }
        assert_ne!(
            sample(0, 0.37, 0.61, 0.23, 19, 0, 0),
            sample(0, 3.37, 1.61, 4.23, 19, 0, 0)
        );
    }
}
