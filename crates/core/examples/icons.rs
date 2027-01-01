//! Draws the program icon in every size and writes the files in `assets/`.

use jie_core::codec::{Effort, encode_png};
use jie_core::panels::logo_image;

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let png = |s: i32| encode_png(&logo_image(s), Effort::Small);
    std::fs::write("assets/jie.png", png(256)?)?;

    let sizes = [16, 20, 24, 32, 40, 48, 64, 256];
    let pics = sizes.iter().map(|s| png(*s)).collect::<Result<Vec<_>, _>>()?;
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut at = 6 + 16 * sizes.len() as u32;
    for (s, p) in sizes.iter().zip(&pics) {
        ico.extend([*s as u8, *s as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((p.len() as u32).to_le_bytes());
        ico.extend(at.to_le_bytes());
        at += p.len() as u32;
    }
    pics.iter().for_each(|p| ico.extend(p));
    std::fs::write("assets/jie.ico", ico)?;

    // The Mac's icon file: a list of tagged PNGs.
    let mut body = Vec::new();
    for (tag, s) in [("icp4", 16), ("icp5", 32), ("ic07", 128), ("ic08", 256), ("ic09", 512), ("ic10", 1024)] {
        let p = png(s)?;
        body.extend(tag.as_bytes());
        body.extend((p.len() as u32 + 8).to_be_bytes());
        body.extend(p);
    }
    let mut icns = b"icns".to_vec();
    icns.extend((body.len() as u32 + 8).to_be_bytes());
    icns.extend(body);
    std::fs::write("assets/jie.icns", icns)?;
    Ok(())
}
