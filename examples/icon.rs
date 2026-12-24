//! Draws assets/icon.ico again. Run this after changing `drawings::icon`:
//!
//!     cargo run --example icon

use quickconvert::{drawings, images};

fn main() -> std::io::Result<()> {
    let pictures: Vec<(u32, Vec<u8>)> = [16, 24, 32, 48, 64, 128, 256]
        .into_iter()
        .map(|size| {
            let icon = drawings::icon(size);
            let image = image::RgbaImage::from_raw(size, size, icon.rgba).expect("the size fits");
            (
                size,
                images::encode_png(&image.into(), None).expect("a PNG can be made"),
            )
        })
        .collect();
    // An icon file is a list of sizes and places, followed by the pictures.
    let mut file = vec![0, 0, 1, 0, pictures.len() as u8, 0];
    let mut place = 6 + 16 * pictures.len() as u32;
    for (size, png) in &pictures {
        // 0 stands for 256.
        file.extend([*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
        file.extend((png.len() as u32).to_le_bytes());
        file.extend(place.to_le_bytes());
        place += png.len() as u32;
    }
    file.extend(pictures.into_iter().flat_map(|(_, png)| png));
    std::fs::write("assets/icon.ico", file)
}
