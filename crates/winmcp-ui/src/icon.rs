//! The tray icon, drawn here because the tray wants plain RGBA pixels.

use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

const SIZE: u32 = 32;
const ORANGE: [u8; 3] = [0xD9, 0x77, 0x57];
const GREY: [u8; 3] = [0x8A, 0x8A, 0x8A];

/// A filled disc with a white ring inside: orange while working, grey while
/// paused.
pub fn tray(paused: bool) -> Image {
    let fill = if paused { GREY } else { ORANGE };
    let mut buf = SharedPixelBuffer::<Rgba8Pixel>::new(SIZE, SIZE);
    let c = SIZE as f32 / 2.0;
    for (i, px) in buf.make_mut_slice().iter_mut().enumerate() {
        let x = (i as u32 % SIZE) as f32 + 0.5 - c;
        let y = (i as u32 / SIZE) as f32 + 0.5 - c;
        let r = (x * x + y * y).sqrt();
        // a soft edge, one pixel wide
        let coverage = |edge: f32| (edge - r + 0.5).clamp(0.0, 1.0);
        let disc = coverage(c - 1.0);
        let ring = coverage(9.0) - coverage(6.0);
        let rgb = if ring > 0.0 {
            mix(fill, [255, 255, 255], ring)
        } else {
            fill
        };
        *px = Rgba8Pixel {
            r: rgb[0],
            g: rgb[1],
            b: rgb[2],
            a: (disc * 255.0) as u8,
        };
    }
    Image::from_rgba8(buf)
}

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}
