use image::{DynamicImage, ImageFormat};

pub fn encode(w: u32, h: u32, fmt: ImageFormat) -> Vec<u8> {
    let mut img = image::RgbImage::new(w, h);
    // Some structure, so compression is not trivial.
    for (x, y, p) in img.enumerate_pixels_mut() {
        *p = image::Rgb([
            (x * 7 % 256) as u8,
            (y * 13 % 256) as u8,
            ((x ^ y) % 256) as u8,
        ]);
    }
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut out), fmt)
        .unwrap();
    out
}
