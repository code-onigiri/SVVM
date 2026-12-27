use super::{ResidentTexture, Vertex};
use std::sync::Arc;
use tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, PixmapRef, Transform};

pub(super) fn draw(
    width: u32,
    height: u32,
    background: u32,
    vertices: &[[Vertex; 4]],
    textures: &[Arc<ResidentTexture>],
) -> Option<Vec<u8>> {
    // Keep both sides in premultiplied BGRA: source-over treats RGB channels alike.
    let mut target = Pixmap::new(width, height)?;
    let channel = |c: u32| (((c & 255) * (background >> 24) + 127) / 255) as u8;
    target.fill(Color::from_rgba8(
        channel(background), channel(background >> 8), channel(background >> 16), 255,
    ));
    for (quad, texture) in vertices.iter().zip(textures) {
        let super::Storage::Software(pixels) = &texture.storage else { return None };
        let image = PixmapRef::from_bytes(&pixels.data, pixels.width, pixels.height)?;
        blit(&mut target, quad, image);
    }
    Some(target.take())
}

fn blit(target: &mut Pixmap, quad: &[Vertex; 4], image: PixmapRef<'_>) {
    if quad[0].alpha == 0. { return; }
    let point = |i: usize| {
        let [x, y] = quad[i].position;
        [(1. + x) * 0.5 * target.width() as f32, (1. - y) * 0.5 * target.height() as f32]
    };
    // Choose the three corners in source order, including horizontal flips.
    let left = usize::from(quad[0].uv[0] == 1.);
    let [x, y] = point(left);
    let [right, top] = point(1 - left);
    let [bottom_x, bottom_y] = point(left + 2);
    let (w, h) = (image.width() as f32, image.height() as f32);
    let paint = PixmapPaint {
        opacity: quad[0].alpha,
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    // Allow for the pixel -> NDC -> pixel round trip. Identity draws skip path
    // construction and tiny-skia uses nearest sampling for integer offsets.
    let aligned = |start: f32, end: f32, size: f32| {
        (start - start.round()).abs() < 0.0002 && (end - start.round() - size).abs() < 0.0002
    };
    if top == y && bottom_x == x && aligned(x, right, w) && aligned(y, bottom_y, h) {
        target.draw_pixmap(
            x.round() as i32, y.round() as i32, image, &paint, Transform::identity(), None,
        );
    } else {
        let transform = Transform::from_row(
            (right - x) / w, (top - y) / w, (bottom_x - x) / h, (bottom_y - y) / h, x, y,
        );
        target.draw_pixmap(0, 0, image, &paint, transform, None);
    }
}

#[test]
fn rotated_flip_blends_premultiplied_pixels_over_black() {
    let image = PixmapRef::from_bytes(&[0, 0, 128, 128, 255, 0, 0, 255], 2, 1).unwrap();
    let mut target = Pixmap::new(1, 2).unwrap();
    target.fill(Color::BLACK);
    let quad = [[1., 0.], [0., 0.], [1., 1.], [0., 1.]].map(|[u, v]| Vertex {
        position: [1. - 2. * v, 2. * u - 1.], uv: [u, v], alpha: 0.5,
    });
    blit(&mut target, &quad, image);
    assert_eq!(&target.data()[4..], &[0, 0, 64, 255]);
    assert!((127..=128).contains(&target.data()[0]));
}
