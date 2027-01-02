//! How the history keeps a picture: an ordinary PNG that any program opens, with a few
//! private notes inside for taking the picture up again. Nothing that leaves the history
//! carries them, because exported pictures are encoded afresh.

use crate::codec::{Effort, Result, decode_png, encode_png};
use crate::image::Image;

/// What is known about a picture without opening it.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Info {
    /// Milliseconds since 1970; also the name of the file.
    pub id: u64,
    pub w: i32,
    pub h: i32,
    pub bytes: u64,
    /// Percent of the normal scale at which it was taken.
    pub scale: u16,
    pub app: String,
    pub title: String,
    /// Words in the picture, if they were read.
    pub words: String,
    /// For a recording: where it lies, and how long it is in milliseconds.
    pub film: String,
    pub long: u64,
}

fn clean(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

impl Info {
    pub fn to_line(&self) -> String {
        let (a, t, w) = (clean(&self.app), clean(&self.title), clean(&self.words));
        let film = if self.film.is_empty() { String::new() } else { format!("\t{} {}", self.long, clean(&self.film)) };
        format!("{}\t{}\t{}\t{}\t{}\t{a}\t{t}\t{w}{film}", self.id, self.w, self.h, self.bytes, self.scale)
    }

    pub fn from_line(s: &str) -> Option<Info> {
        let v: Vec<&str> = s.split('\t').collect();
        let [id, w, h, bytes, scale, app, title, words, ref film @ ..] = v[..] else { return None };
        let (long, film) = film.first().and_then(|f| f.split_once(' ')).unwrap_or(("0", ""));
        Some(Info {
            id: id.parse().ok()?,
            w: w.parse().ok()?,
            h: h.parse().ok()?,
            bytes: bytes.parse().ok()?,
            scale: scale.parse().ok()?,
            app: app.into(),
            title: title.into(),
            words: words.into(),
            film: film.into(),
            long: long.parse().ok()?,
        })
    }

    /// Whether every word asked for is somewhere in it.
    pub fn matches(&self, ask: &str) -> bool {
        let all = [&self.app, &self.title, &self.words].map(|s| s.to_lowercase());
        ask.to_lowercase().split_whitespace().all(|w| all.iter().any(|s| s.contains(w)))
    }
}

/// A picture from the history.
pub struct Book {
    pub info: Info,
    pub pic: Image,
    pub marks: String,
    /// What the drawings cover, see-through where nothing was drawn.
    pub under: Option<Image>,
}

/// First letter small: other programs may skip it. Second small: nobody's but ours.
const INFO: &[u8; 4] = b"jiEi";
const SMALL: &[u8; 4] = b"jiEt";
const MARKS: &[u8; 4] = b"jiEM";
const UNDER: &[u8; 4] = b"jiEP";

/// Size of the small picture, in real pixels.
pub const THUMB: (i32, i32) = (400, 260);

fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let from = out.len();
    out.extend_from_slice(name);
    out.extend_from_slice(data);
    let crc = crc32fast::hash(&out[from..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// Name and place of each part.
fn chunks(d: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut at = if d.starts_with(b"\x89PNG\r\n\x1a\n") { 8 } else { d.len() };
    std::iter::from_fn(move || {
        let head = d.get(at..at + 8)?;
        let n = u32::from_be_bytes(head[..4].try_into().ok()?) as usize;
        let data = d.get(at + 8..(at + 8).checked_add(n)?)?;
        at += 12 + n;
        Some((head[4..8].try_into().ok()?, data))
    })
}

/// A wide or tall picture shows its top left, the rest shrinks to fit.
pub fn small(pic: &Image) -> Image {
    let (w, h) = THUMB;
    let (kx, ky) = (w as f32 / pic.w as f32, h as f32 / pic.h as f32);
    let fit = kx.min(ky).min(1.0);
    // A long screenshot would be a thread: keep it readable and cut the end.
    let thin = (pic.w as f32 * fit) < w as f32 * 0.2 && pic.w > w / 4 || (pic.h as f32 * fit) < h as f32 * 0.1 && pic.h > h / 4;
    let k = if thin { (kx.max(ky).min(1.0) * 0.5).max(fit) } else { fit };
    let part = crate::geom::rect(0, 0, ((w as f32 / k) as i32).min(pic.w), ((h as f32 / k) as i32).min(pic.h));
    let cut = if part == pic.rect() { pic.clone() } else { pic.crop(part) };
    cut.resized(((part.w as f32 * k).round() as i32).clamp(1, w), ((part.h as f32 * k).round() as i32).clamp(1, h))
}

pub fn pack(info: &Info, pic: &Image, marks: &str, under: Option<&Image>) -> Result<Vec<u8>> {
    let png = encode_png(pic, Effort::Small)?;
    // After the signature and the header, which are 33 bytes.
    let mut out = Vec::with_capacity(png.len() + png.len() / 4);
    out.extend_from_slice(&png[..33]);
    chunk(&mut out, INFO, info.to_line().as_bytes());
    chunk(&mut out, SMALL, &encode_png(&small(pic), Effort::Small)?);
    let end = png.len() - 12;
    out.extend_from_slice(&png[33..end]);
    if let Some(u) = under {
        chunk(&mut out, MARKS, marks.as_bytes());
        chunk(&mut out, UNDER, &encode_png(u, Effort::Small)?);
    }
    out.extend_from_slice(&png[end..]);
    Ok(out)
}

pub fn unpack(d: &[u8]) -> Result<Book> {
    let mut b = Book { info: Info::default(), pic: decode_png(d)?, marks: String::new(), under: None };
    for (name, data) in chunks(d) {
        match &name {
            INFO => b.info = Info::from_line(&String::from_utf8_lossy(data)).unwrap_or_default(),
            MARKS => b.marks = String::from_utf8_lossy(data).into_owned(),
            UNDER => b.under = decode_png(data).ok().filter(|u| (u.w, u.h) == (b.pic.w, b.pic.h)),
            _ => {}
        }
    }
    Ok(b)
}

/// The notes at the start of a file, and the small picture if all of it is there.
pub fn peek(d: &[u8]) -> (Option<Info>, Option<Image>) {
    let mut r = (None, None);
    for (name, data) in chunks(d).take(3) {
        match &name {
            INFO => r.0 = Info::from_line(&String::from_utf8_lossy(data)),
            SMALL => r.1 = decode_png(data).ok(),
            _ => {}
        }
    }
    r
}

impl Book {
    /// What was there before anything was drawn.
    pub fn bare(&self) -> Image {
        let mut img = self.pic.clone();
        if let Some(u) = &self.under {
            for (d, s) in img.px.iter_mut().zip(&u.px) {
                if s >> 24 == 255 {
                    *d = *s;
                }
            }
        }
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::rect;

    #[test]
    fn a_picture_comes_back_with_its_drawings() {
        let mut bare = Image::filled(900, 500, 0xFFEEEEEE);
        for (i, p) in bare.px.iter_mut().enumerate() {
            *p = 0xFF000000 | (i as u32).wrapping_mul(2654435761) >> 12;
        }
        let mut pic = bare.clone();
        pic.blit(&Image::filled(40, 20, 0xFFFF0000), 10, 10);
        let mut under = Image::new(900, 500);
        under.blit(&bare.crop(rect(10, 10, 40, 20)), 10, 10);
        let info = Info { id: 5, w: 900, h: 500, scale: 150, app: "a\tb".into(), title: "标题".into(), ..Info::default() };
        let d = pack(&info, &pic, "marks\nhere", Some(&under)).unwrap();
        // Any program reads it as a plain picture.
        assert!(decode_png(&d).unwrap().px == pic.px);
        let b = unpack(&d).unwrap();
        assert_eq!((b.info.app.as_str(), b.info.title.as_str(), b.marks.as_str()), ("a b", "标题", "marks\nhere"));
        assert!(b.bare().px == bare.px);
        let (i, s) = peek(&d);
        assert_eq!((i.unwrap().id, s.map(|s| (s.w, s.h))), (5, Some((400, 222))));
        assert!(peek(&d[..200]).0.is_some());
        assert!(unpack(b"nothing").is_err());
    }

    #[test]
    fn small_pictures_of_odd_shapes() {
        for (w, h) in [(1, 1), (4000, 20), (900, 40000), (300, 200), (5120, 2880)] {
            let s = small(&Image::filled(w, h, 0xFF123456));
            assert!(s.w <= THUMB.0 && s.h <= THUMB.1 && s.w > 0 && s.h > 0, "{w}x{h}: {}x{}", s.w, s.h);
        }
    }

    #[test]
    fn finding() {
        let i = Info { app: "Firefox".into(), title: "账单 2027".into(), words: "Total 42".into(), ..Info::default() };
        assert!(i.matches("") && i.matches("fire 账单") && i.matches("TOTAL"));
        assert!(!i.matches("fire chrome"));
    }
}
