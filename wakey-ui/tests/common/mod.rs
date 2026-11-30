//! Drawing a scene on the host: what the tests share.

#![allow(dead_code)] // each test file uses part of it

use wakey_ui::damage::Region;
use wakey_ui::scene::{HEIGHT, WIDTH};
use wakey_ui::{DisplayList, Rect, raster, theme};

pub const W: usize = WIDTH as usize;
pub const H: usize = HEIGHT as usize;

/// The whole screen as a region.
pub fn all() -> Region {
    Region::full(Rect::new(0, 0, W as i32, H as i32))
}

/// Draws `region` of `list` into `fb` over the page background.
pub fn draw(list: &DisplayList, region: &Region, fb: &mut [u16]) {
    let mut spans = Vec::new();
    for y in 0..H {
        region.spans(y as i32, &mut spans);
        for &(a, b) in &spans {
            let px = &mut fb[y * W + a as usize..y * W + b as usize];
            px.fill(theme::BACKGROUND.rgb565());
            raster::render_span(list, y as i32, a, px);
        }
    }
}

/// Writes `fb` to `target/<name>.png`.
pub fn save(name: &str, fb: &[u16]) {
    let path = format!("{}/target/{name}.png", env!("CARGO_MANIFEST_DIR"));
    let file = std::fs::File::create(&path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), W as u32, H as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    let rgb: Vec<u8> = fb
        .iter()
        .flat_map(|&p| {
            let (r, g, b) = ((p >> 11) as u8, (p >> 5 & 0x3F) as u8, (p & 0x1F) as u8);
            [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
        })
        .collect();
    w.write_image_data(&rgb).expect("png data");
}
