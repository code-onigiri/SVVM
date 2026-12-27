pub const WIDTH: usize = 768;
pub const HEIGHT: usize = 512;
pub type Chart = [[[u8; 3]; WIDTH]; HEIGHT];

#[repr(C)]
pub struct Stats {
    pub min: u32,
    pub max: u32,
    pub total: u64,
    pub clipped: [u64; 2],
}

pub type Measure = unsafe extern "C" fn(*const [u8; 3], u32, u32, *mut Chart) -> Stats;
