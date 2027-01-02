//! Files and clipboard formats.

use crate::geom::{Rect, rect};
use crate::image::{Image, luma};
use std::collections::HashMap;
use std::io::Cursor;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// How hard to squeeze. Copying must feel instant; saving may take a moment.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effort {
    Instant,
    Small,
}

/// As letters that go through any text.
pub fn base64(d: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { SIGNS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Lossless PNG without any hidden data: no cropped-away pixels, no metadata.
pub fn encode_png(img: &Image, effort: Effort) -> Result<Vec<u8>> {
    let opaque = img.px.iter().all(|p| p >> 24 == 255);
    let (w, h) = (img.w as usize, img.h as usize);
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, img.w as u32, img.h as u32);
    enc.set_compression(match effort {
        Effort::Instant => png::Compression::Fastest,
        Effort::Small => png::Compression::Balanced,
    });
    let palette = if opaque { palette(img) } else { None };
    let data: Vec<u8>;
    if let Some((colors, index)) = palette {
        // Few colours, as in most windows and terminals: one byte a pixel or less.
        let bits = match colors.len() {
            0..=2 => 1,
            3..=4 => 2,
            5..=16 => 4,
            _ => 8,
        };
        enc.set_color(png::ColorType::Indexed);
        enc.set_depth(match bits {
            1 => png::BitDepth::One,
            2 => png::BitDepth::Two,
            4 => png::BitDepth::Four,
            _ => png::BitDepth::Eight,
        });
        enc.set_palette(colors.iter().flat_map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8]).collect::<Vec<u8>>());
        enc.set_filter(png::Filter::NoFilter);
        if bits == 8 {
            data = index;
        } else {
            let per = 8 / bits;
            let mut v = Vec::with_capacity(w.div_ceil(per) * h);
            for row in index.chunks_exact(w) {
                for c in row.chunks(per) {
                    let mut b = 0u8;
                    for (i, &x) in c.iter().enumerate() {
                        b |= x << (8 - bits * (i + 1));
                    }
                    v.push(b);
                }
            }
            data = v;
        }
    } else if opaque {
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        if effort == Effort::Small {
            enc.set_filter(png::Filter::Adaptive);
        }
        data = img.px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
    } else {
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        data = rgba(img);
    }
    let mut wr = enc.write_header()?;
    wr.write_image_data(&data)?;
    wr.finish()?;
    Ok(out)
}

/// Always four bytes a pixel, as the pictures of one animation have to be alike.
pub fn encode_png_rgba(img: &Image) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, img.w as u32, img.h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Balanced);
    enc.set_filter(png::Filter::Adaptive);
    let mut wr = enc.write_header()?;
    wr.write_image_data(&rgba(img))?;
    wr.finish()?;
    Ok(out)
}

/// The image's colours, most used first, if there are no more than 256.
fn palette(img: &Image) -> Option<(Vec<u32>, Vec<u8>)> {
    let mut map: HashMap<u32, u8, Mix> = HashMap::with_capacity_and_hasher(512, Mix);
    let mut colors = Vec::new();
    let mut index = Vec::with_capacity(img.px.len());
    let (mut last, mut last_i) = (!0u32, 0u8);
    for &p in &img.px {
        if p != last || colors.is_empty() {
            last = p;
            last_i = match map.get(&p) {
                Some(&i) => i,
                None => {
                    if colors.len() == 256 {
                        return None;
                    }
                    colors.push(p);
                    map.insert(p, (colors.len() - 1) as u8);
                    (colors.len() - 1) as u8
                }
            };
        }
        index.push(last_i);
    }
    Some((colors, index))
}

/// Tiny hasher for pixel values.
#[derive(Clone, Copy)]
struct Mix;
struct MixState(u64);
impl std::hash::BuildHasher for Mix {
    type Hasher = MixState;
    fn build_hasher(&self) -> MixState {
        MixState(0)
    }
}
impl std::hash::Hasher for MixState {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, b: &[u8]) {
        for &x in b {
            self.0 = (self.0 ^ x as u64).wrapping_mul(0x100_0000_01B3);
        }
    }
    fn write_u32(&mut self, v: u32) {
        let m = (v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = m ^ (m >> 32);
    }
}

/// Straight-alpha RGBA bytes.
pub fn rgba(img: &Image) -> Vec<u8> {
    img.px
        .iter()
        .flat_map(|&p| {
            let a = p >> 24;
            let un = |s: u32| {
                let c = (p >> s) & 255;
                (c * 255 + a / 2).checked_div(a).map_or(0, |v| v.min(255) as u8)
            };
            [un(16), un(8), un(0), a as u8]
        })
        .collect()
}

pub fn decode_png(data: &[u8]) -> Result<Image> {
    let mut dec = png::Decoder::new(Cursor::new(data));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut rd = dec.read_info()?;
    let mut buf = vec![0; rd.output_buffer_size().ok_or("image too large")?];
    let info = rd.next_frame(&mut buf)?;
    let (w, h) = (info.width as i32, info.height as i32);
    let ch = info.color_type.samples();
    let px = buf[..info.buffer_size()]
        .chunks_exact(ch)
        .map(|c| {
            let (r, g, b, a) = match ch {
                1 => (c[0], c[0], c[0], 255),
                2 => (c[0], c[0], c[0], c[1]),
                3 => (c[0], c[1], c[2], 255),
                _ => (c[0], c[1], c[2], c[3]),
            };
            crate::canvas::premul((a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32)
        })
        .collect();
    Ok(Image { w, h, px })
}

pub fn encode_jpeg(img: &Image, quality: u8) -> Result<Vec<u8>> {
    if img.w > 65500 || img.h > 65500 {
        return Err("JPEG cannot hold an image this long; use PNG".into());
    }
    // JPEG has no transparency: put the picture on white.
    let rgb: Vec<u8> = img
        .px
        .iter()
        .flat_map(|&p| {
            let p = crate::canvas::over(0xFFFF_FFFF, p);
            [(p >> 16) as u8, (p >> 8) as u8, p as u8]
        })
        .collect();
    let mut out = Vec::new();
    let mut enc = jpeg_encoder::Encoder::new(&mut out, quality);
    // Keep coloured text sharp.
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
    enc.encode(&rgb, img.w as u16, img.h as u16, jpeg_encoder::ColorType::Rgb)?;
    Ok(out)
}

/// One byte for each pixel.
pub fn encode_grey(px: &[u8], w: i32, h: i32, quality: u8) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, quality).encode(px, w as u16, h as u16, jpeg_encoder::ColorType::Luma)?;
    Ok(out)
}

/// Bottom-up 32-bit DIB, the clipboard format every Windows program reads.
pub fn encode_dib(img: &Image) -> Vec<u8> {
    let size = img.px.len() * 4;
    let mut v = Vec::with_capacity(40 + size);
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&img.w.to_le_bytes());
    v.extend_from_slice(&img.h.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&32u16.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&(size as u32).to_le_bytes());
    v.extend_from_slice(&[0; 16]);
    for y in (0..img.h).rev() {
        for &p in img.row(y) {
            v.extend_from_slice(&crate::canvas::over(0xFFFF_FFFF, p).to_le_bytes());
        }
    }
    v
}

/// Uncompressed DIB (24 or 32 bit) from another program's clipboard.
pub fn decode_dib(d: &[u8]) -> Result<Image> {
    let u32_at = |i: usize| d.get(i..i + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or("short DIB");
    let head = u32_at(0)? as usize;
    let (w, h) = (u32_at(4)? as i32, u32_at(8)? as i32);
    let bits = (u32_at(12)? >> 16) as usize;
    let comp = u32_at(16)?;
    if !(1..=32767).contains(&w) || h == 0 || h.unsigned_abs() > 200_000 || !matches!(bits, 24 | 32) || !matches!(comp, 0 | 3) {
        return Err("unsupported DIB".into());
    }
    let skip = head + if comp == 3 && head == 40 { 12 } else { 0 };
    let stride = (w as usize * bits / 8).div_ceil(4) * 4;
    let rows = h.unsigned_abs() as usize;
    let data = d.get(skip..skip + stride * rows).ok_or("short DIB")?;
    let mut img = Image::new(w, rows as i32);
    for y in 0..rows {
        let src = &data[if h > 0 { rows - 1 - y } else { y } * stride..];
        for (x, p) in img.row_mut(y as i32).iter_mut().enumerate() {
            let c = &src[x * bits / 8..];
            *p = 0xFF00_0000 | (c[2] as u32) << 16 | (c[1] as u32) << 8 | c[0] as u32;
        }
    }
    Ok(img)
}

/// Every QR code in the picture.
pub fn read_qr(img: &Image) -> Vec<(Rect, String)> {
    let full = img.w;
    // Small codes read better enlarged, huge pictures faster reduced.
    let side = img.w.max(img.h).max(1);
    let scaled;
    let img = if side < 400 {
        scaled = img.resized(img.w * 2, img.h * 2);
        &scaled
    } else if side > 2400 {
        scaled = img.resized((img.w as i64 * 2400 / side as i64) as i32, (img.h as i64 * 2400 / side as i64) as i32);
        &scaled
    } else {
        img
    };
    let mut found = Vec::new();
    for invert in [0, 255] {
        let mut p =
            rqrr::PreparedImage::prepare_from_greyscale(img.w as usize, img.h as usize, |x, y| luma(img.get(x as i32, y as i32)) as u8 ^ invert);
        for g in p.detect_grids() {
            if let Ok((_, s)) = g.decode()
                && !found.iter().any(|f: &(Rect, String)| f.1 == s)
            {
                let at = |v: i32| (v as i64 * full as i64 / img.w as i64) as i32;
                let r = g.bounds.iter().fold(Rect::EMPTY, |r, p| r.union(&rect(at(p.x), at(p.y), 1, 1)));
                found.push((r, s));
            }
        }
        if !found.is_empty() {
            break;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pic(colors: u32) -> Image {
        let mut i = Image::new(61, 33);
        for (n, p) in i.px.iter_mut().enumerate() {
            let c = (n as u32).wrapping_mul(2654435761) >> 8;
            *p = 0xFF000000 | ((c % colors) * 0x010307);
        }
        i
    }

    #[test]
    fn png_round_trip_is_exact() {
        for colors in [1, 2, 3, 4, 5, 16, 17, 256, 257, 30000] {
            for e in [Effort::Instant, Effort::Small] {
                let a = pic(colors);
                let b = decode_png(&encode_png(&a, e).unwrap()).unwrap();
                assert!(a.px == b.px && a.w == b.w, "{colors} colours, {e:?}");
            }
        }
    }

    #[test]
    fn transparency_survives_png() {
        let mut a = pic(300);
        a.px[7] = 0;
        a.px[8] = crate::canvas::premul(0x80FF0000);
        let b = decode_png(&encode_png(&a, Effort::Small).unwrap()).unwrap();
        assert_eq!(b.px[7], 0);
        assert_eq!(b.px[8], a.px[8]);
    }

    #[test]
    fn dib_round_trip() {
        let a = pic(999);
        let b = decode_dib(&encode_dib(&a)).unwrap();
        assert_eq!(a.px, b.px);
        assert!(decode_dib(&[40, 0, 0]).is_err());
    }
}
