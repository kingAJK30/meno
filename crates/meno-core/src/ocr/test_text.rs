const GLYPHS: &[(char, [u8; 7])] = &[
    (
        'H',
        [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
    ),
    (
        'E',
        [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
    ),
    (
        'L',
        [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
    ),
    (
        'O',
        [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
    ),
    (
        'W',
        [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
        ],
    ),
    (
        'R',
        [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
    ),
    (
        'D',
        [
            0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
        ],
    ),
    (' ', [0; 7]),
];

pub fn render(text: &str) -> image::GrayImage {
    let scale = 8u32;
    let (cw, ch) = (6 * scale, 7 * scale);
    let w = text.chars().count() as u32 * cw + 4 * cw;
    let h = ch + 4 * scale * 2;
    let mut img = image::GrayImage::from_pixel(w, h, image::Luma([255]));
    for (i, c) in text.chars().enumerate() {
        let rows = GLYPHS.iter().find(|(g, _)| *g == c).map_or([0; 7], |g| g.1);
        for (y, row) in rows.iter().enumerate() {
            for x in 0..5u32 {
                if row >> (4 - x) & 1 == 1 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            img.put_pixel(
                                2 * cw + i as u32 * cw + x * scale + dx,
                                4 * scale + y as u32 * scale + dy,
                                image::Luma([0]),
                            );
                        }
                    }
                }
            }
        }
    }
    img
}
