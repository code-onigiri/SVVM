#[repr(u8)]
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Repeat,
    Circle,
    Cube,
    Particle,
}

#[repr(C)]
pub struct Batch {
    pub kind: Kind,
    pub count: usize,
    pub radius: f32,
    pub x: f32,
    pub y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Geometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color_argb: u32,
    pub angle_x: f32,
    pub angle_y: f32,
}
