//! The kinds of file a picture can be saved as.

use crate::codec::{Effort, Result, encode_jpeg, encode_png, rgba};
use crate::image::Image;
use std::io::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Format {
    #[default]
    Png,
    Jpeg,
    Webp,
    /// These two only where the system can write them.
    Heic,
    Avif,
    Tiff,
    Pdf,
}

pub const FORMATS: [Format; 7] = [Format::Png, Format::Jpeg, Format::Webp, Format::Heic, Format::Avif, Format::Tiff, Format::Pdf];

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::Webp => "webp",
            Format::Heic => "heic",
            Format::Avif => "avif",
            Format::Tiff => "tiff",
            Format::Pdf => "pdf",
        }
    }

    pub fn from_ext(s: &str) -> Option<Format> {
        Some(match s.to_ascii_lowercase().as_str() {
            "jpeg" => Format::Jpeg,
            "tif" => Format::Tiff,
            "heif" => Format::Heic,
            s => *FORMATS.iter().find(|f| f.ext() == s)?,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpeg => "JPG",
            Format::Webp => "WebP",
            Format::Heic => "HEIC",
            Format::Avif => "AVIF",
            Format::Tiff => "TIFF",
            Format::Pdf => "PDF",
        }
    }

    /// Needs the system's help.
    pub fn is_borrowed(self) -> bool {
        matches!(self, Format::Heic | Format::Avif)
    }

    /// `scale` is how many pixels make one point on the screen it came from.
    pub fn encode(self, img: &Image, scale: f32) -> Result<Vec<u8>> {
        match self {
            Format::Png => encode_png(img, Effort::Small),
            Format::Jpeg => encode_jpeg(img, 92),
            Format::Webp => crate::webp::encode(img),
            Format::Tiff => Ok(encode_tiff(img)),
            Format::Pdf => encode_pdf(img, scale),
            Format::Heic | Format::Avif => Err("this system cannot write such files".into()),
        }
    }
}

fn squeeze(data: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(data, 6)
}

/// One strip, squeezed, each byte as the step from its neighbour on the left.
fn encode_tiff(img: &Image) -> Vec<u8> {
    let opaque = img.px.iter().all(|p| p >> 24 == 255);
    let ch = if opaque { 3 } else { 4 };
    let all = rgba(img);
    let mut raw: Vec<u8> = all.as_chunks::<4>().0.iter().flat_map(|p| &p[..ch]).copied().collect();
    for row in raw.chunks_exact_mut(img.w as usize * ch) {
        for i in (ch..row.len()).rev() {
            row[i] = row[i].wrapping_sub(row[i - ch]);
        }
    }
    let data = squeeze(&raw);
    let (w, h) = (img.w as u32, img.h as u32);
    let pad = data.len() % 2;
    let ifd = 8 + data.len() + pad;
    let extra = ifd + 2 + 12 * 12 + 4;
    let mut v = Vec::with_capacity(extra + 24);
    v.extend_from_slice(b"II*\0");
    v.extend_from_slice(&(ifd as u32).to_le_bytes());
    v.extend_from_slice(&data);
    v.extend(std::iter::repeat_n(0, pad));
    let n = if opaque { 11 } else { 12 };
    v.extend_from_slice(&(n as u16).to_le_bytes());
    let mut tag = |id: u16, kind: u16, count: u32, value: u32| {
        v.extend_from_slice(&id.to_le_bytes());
        v.extend_from_slice(&kind.to_le_bytes());
        v.extend_from_slice(&count.to_le_bytes());
        v.extend_from_slice(&value.to_le_bytes());
    };
    // In order of their numbers, as the format asks.
    tag(256, 4, 1, w);
    tag(257, 4, 1, h);
    tag(258, 3, ch as u32, extra as u32); // bits per channel
    tag(259, 3, 1, 8); // deflate
    tag(262, 3, 1, 2); // red, green, blue
    tag(273, 4, 1, 8); // where the strip begins
    tag(277, 3, 1, ch as u32);
    tag(278, 4, 1, h);
    tag(279, 4, 1, data.len() as u32);
    tag(284, 3, 1, 1);
    tag(317, 3, 1, 2); // stored as steps
    if !opaque {
        tag(338, 3, 1, 2); // the fourth channel is transparency
    }
    v.extend_from_slice(&0u32.to_le_bytes());
    v.resize(extra, 0);
    v.extend(std::iter::repeat_n(8u16.to_le_bytes(), ch).flatten());
    v
}

/// One page of the picture's own size. The pixels are stored without loss.
fn encode_pdf(img: &Image, scale: f32) -> Result<Vec<u8>> {
    // A page has its limits; a very long picture becomes finer, not shorter.
    let k = (1.0 / scale.max(0.5)).min(14000.0 / img.w.max(img.h) as f32);
    let (w, h) = (img.w as f32 * k, img.h as f32 * k);
    let opaque = img.px.iter().all(|p| p >> 24 == 255);
    let all = rgba(img);
    let steps = |ch: usize, pick: &dyn Fn(&[u8; 4]) -> Vec<u8>| {
        // Every row as its difference from the one above, or from the pixel before.
        let n = img.w as usize * ch;
        let raw: Vec<u8> = all.as_chunks::<4>().0.iter().flat_map(pick).collect();
        let mut out = Vec::with_capacity(raw.len() + img.h as usize);
        let none = vec![0u8; n];
        for y in 0..img.h as usize {
            let (row, up) = (&raw[y * n..(y + 1) * n], if y > 0 { &raw[(y - 1) * n..y * n] } else { &none[..] });
            let size = |v: &[u8]| v.iter().map(|b| (*b as i8).unsigned_abs() as u32).sum::<u32>();
            let from_up: Vec<u8> = row.iter().zip(up).map(|(a, b)| a.wrapping_sub(*b)).collect();
            let from_left: Vec<u8> = (0..n).map(|i| row[i].wrapping_sub(if i >= ch { row[i - ch] } else { 0 })).collect();
            let (kind, best) = if size(&from_up) <= size(&from_left) { (2, from_up) } else { (1, from_left) };
            out.push(kind);
            out.extend(best);
        }
        squeeze(&out)
    };
    let mut v: Vec<u8> = Vec::new();
    let mut at = Vec::new();
    v.extend_from_slice(b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n");
    let mut object = |v: &mut Vec<u8>, head: &str, data: Option<&[u8]>| -> Result<()> {
        at.push(v.len());
        write!(v, "{} 0 obj\n{head}", at.len())?;
        if let Some(d) = data {
            v.extend_from_slice(b"\nstream\n");
            v.extend_from_slice(d);
            v.extend_from_slice(b"\nendstream");
        }
        v.extend_from_slice(b"\nendobj\n");
        Ok(())
    };
    object(&mut v, "<</Type/Catalog/Pages 2 0 R>>", None)?;
    object(&mut v, "<</Type/Pages/Kids[3 0 R]/Count 1>>", None)?;
    object(&mut v, &format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w:.2} {h:.2}]/Resources<</XObject<</P 5 0 R>>>>/Contents 4 0 R>>"), None)?;
    let draw = format!("q {w:.2} 0 0 {h:.2} 0 0 cm /P Do Q");
    object(&mut v, &format!("<</Length {}>>", draw.len()), Some(draw.as_bytes()))?;
    let image = |space: &str, ch: usize, len: usize, more: &str| {
        format!(
            "<</Type/XObject/Subtype/Image/Width {0}/Height {1}/ColorSpace/{space}/BitsPerComponent 8/Filter/FlateDecode\
             /DecodeParms<</Predictor 15/Colors {ch}/Columns {0}>>{more}/Length {len}>>",
            img.w, img.h
        )
    };
    let rgb = steps(3, &|p| p[..3].to_vec());
    object(&mut v, &image("DeviceRGB", 3, rgb.len(), if opaque { "" } else { "/SMask 6 0 R" }), Some(&rgb))?;
    if !opaque {
        let a = steps(1, &|p| vec![p[3]]);
        object(&mut v, &image("DeviceGray", 1, a.len(), ""), Some(&a))?;
    }
    let table = v.len();
    write!(v, "xref\n0 {}\n0000000000 65535 f \n", at.len() + 1)?;
    for a in &at {
        writeln!(v, "{a:010} 00000 n ")?;
    }
    write!(v, "trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{table}\n%%EOF\n", at.len() + 1)?;
    Ok(v)
}
