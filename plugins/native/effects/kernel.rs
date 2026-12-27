mod kernel_api;
use kernel_api::{Chart, Measure, Stats};

const _: Measure = svvm_kernel_v1;

/// # Safety
/// `input` must contain width × height packed RGB pixels. `out` must point to
/// an initialized, exclusively writable chart disjoint from the input.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn svvm_kernel_v1(
    input: *const [u8; 3],
    width: u32,
    height: u32,
    out: *mut Chart,
) -> Stats {
    let width = width as usize;
    let input = unsafe { std::slice::from_raw_parts(input, width * height as usize) };
    let out = unsafe { &mut *out };
    let mut density = vec![0u32; 5 * 256 * 256];
    let mut hist = [[0u32; 256]; 3];
    let (mut min, mut max, mut total) = (255u32, 0u32, 0u64);
    let mut clipped = [0u64; 2];
    for row in input.chunks_exact(width.max(1)) {
        for (x, pixel) in row.iter().enumerate() {
            let [r, g, b] = pixel.map(i32::from);
            let y = (13933*r + 46871*g + 4732*b + 32768) >> 16;
            let cb = (128 + (b-y)*539/1000).clamp(0,255) as usize;
            let cr = (128 + (r-y)*635/1000).clamp(0,255) as usize;
            let col = x * 256 / width;
            density[(255-y as usize)*256 + col] += 1;
            density[(511-cr)*256 + cb] += 1;
            for (i, &v) in pixel.iter().enumerate() {
                hist[i][v as usize] += 1;
                density[((i+3)*256-1-v as usize)*256 + col] += 1;
            }
            min = min.min(y as u32);
            max = max.max(y as u32);
            total += y as u64;
            clipped[0] += u64::from(y == 0);
            clipped[1] += u64::from(y == 255);
        }
    }
    // Top: luma waveform, Cb/Cr, RGB histogram. Bottom: RGB parade.
    for (y, row) in out.iter_mut().enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            let grid = if x%256 == 0 || y%256 == 0 { 78 } else if x%64 == 0 || y%64 == 0 { 40 } else { 13 };
            *pixel = [grid; 3];
        }
    }
    for (slot, plane) in density.chunks_exact(65536).enumerate() {
        let max = plane.iter().max().copied().unwrap_or(1).max(1) as f32;
        for (index, &count) in plane.iter().enumerate().filter(|(_, n)| **n != 0) {
            let v = 96 + (159. * (count as f32 / max).sqrt()) as u8;
            let x = index % 256;
            let y = index / 256;
            if slot < 2 {
                out[y][slot * 256 + x] = if slot == 0 { [v; 3] } else { [v/2,v,v] };
            } else {
                out[y+256][(slot-2)*256 + x][slot-2] = v;
            }
        }
    }
    let peak = hist.iter().flatten().copied().max().unwrap_or(1).max(1) as f64;
    for (channel, bins) in hist.iter().enumerate() {
        for (x, n) in bins.iter().enumerate() {
            let height = (255. * f64::from(*n).ln_1p() / peak.ln_1p()).ceil() as usize;
            for row in &mut out[256-height..256] { row[512+x][channel] = 232; }
        }
    }
    Stats { min, max, total, clipped }
}
