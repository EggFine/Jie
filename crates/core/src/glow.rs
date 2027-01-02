//! JPEG files that are brighter than white where the screen was. Everything opens them as a
//! normal picture; programs that know how show the rest too. Behind the picture stands a
//! second, grey one, which says how much brighter each place is. It is announced three
//! times: for phones and browsers (XMP), for macOS, iOS and newer ones (ISO 21496-1), and
//! where the second picture begins (MPF).

use crate::codec::{Result, encode_grey, encode_jpeg};
use crate::image::Image;
use crate::light::STEPS;

const ISO: &[u8] = b"urn:iso:std:iso:ts:21496:-1\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

fn part(kind: u8, name: &[u8], body: &[u8]) -> Vec<u8> {
    let n = (2 + name.len() + body.len()) as u16;
    [&[0xFF, kind][..], &n.to_be_bytes(), name, body].concat()
}

fn xmp(more: &str, inside: &str) -> Vec<u8> {
    let s = format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description xmlns:hdrgm=\"http://ns.adobe.com/hdr-gain-map/1.0/\" hdrgm:Version=\"1.0\"{more}>{inside}</rdf:Description>\
         </rdf:RDF></x:xmpmeta>"
    );
    part(0xE1, XMP, s.as_bytes())
}

/// Behind the head that every such file begins with.
fn after_head(d: &[u8]) -> usize {
    if d[2..4] == [0xFF, 0xE0] { 4 + u16::from_be_bytes([d[4], d[5]]) as usize } else { 2 }
}

/// `glow`: as `light::Light` tells it, of the same size.
pub fn encode(img: &Image, glow: &Image, quality: u8) -> Result<Vec<u8>> {
    let most = glow.px.iter().map(|p| p & 255).max().unwrap_or(0);
    if most == 0 || (glow.w, glow.h) != (img.w, img.h) {
        return encode_jpeg(img, quality);
    }
    // Every step the file has goes to what this picture needs.
    let map: Vec<u8> = glow.px.iter().map(|p| (((p & 255) * 255 + most / 2) / most) as u8).collect();
    let map = encode_grey(&map, img.w, img.h, 92)?;
    let stops = most as f32 / STEPS;
    let about = xmp(
        &format!(
            " hdrgm:GainMapMin=\"0\" hdrgm:GainMapMax=\"{stops}\" hdrgm:Gamma=\"1\" hdrgm:OffsetSDR=\"0\" hdrgm:OffsetHDR=\"0\" \
             hdrgm:HDRCapacityMin=\"0\" hdrgm:HDRCapacityMax=\"{stops}\" hdrgm:BaseRenditionIsHDR=\"False\""
        ),
        "",
    );
    // One grey for all three colours, which are those of the picture; fractions of STEPS.
    let mut iso = vec![0, 0, 0, 0, 0x40];
    let one = STEPS as u32;
    for (n, d) in [(0, one), (most, one), (0, one), (most, one), (1, 1), (0, 1), (0, 1)] {
        iso.extend(n.to_be_bytes());
        iso.extend(d.to_be_bytes());
    }
    let at = after_head(&map);
    let map = [&map[..at], &about, &part(0xE2, ISO, &iso), &map[at..]].concat();

    let pic = encode_jpeg(img, quality)?;
    let item = |what: &str, more: &str| {
        format!("<rdf:li rdf:parseType=\"Resource\"><Container:Item Item:Semantic=\"{what}\" Item:Mime=\"image/jpeg\"{more}/></rdf:li>")
    };
    let list = format!(
        "<Container:Directory><rdf:Seq>{}{}</rdf:Seq></Container:Directory>",
        item("Primary", ""),
        item("GainMap", &format!(" Item:Length=\"{}\"", map.len()))
    );
    let names = " xmlns:Container=\"http://ns.google.com/photos/1.0/container/\" xmlns:Item=\"http://ns.google.com/photos/1.0/container/item/\"";
    let front = [xmp(names, &list), part(0xE2, ISO, &[0; 4])].concat();
    let at = after_head(&pic);
    const MPF: usize = 90;
    let len = pic.len() + front.len() + MPF;
    // Places count from behind the name of this part.
    let from = at + front.len() + 8;
    let mut mpf = b"II*\0\x08\0\0\0\x03\0".to_vec();
    let mut tag = |t: u16, kind: u16, n: u32, v: [u8; 4]| {
        mpf.extend([&t.to_le_bytes()[..], &kind.to_le_bytes(), &n.to_le_bytes(), &v].concat());
    };
    tag(0xB000, 7, 4, *b"0100");
    tag(0xB001, 4, 1, 2u32.to_le_bytes());
    tag(0xB002, 7, 32, 50u32.to_le_bytes());
    for n in [0, 0x03_0000, len as u32, 0, 0, 0, map.len() as u32, (len - from) as u32, 0] {
        mpf.extend(n.to_le_bytes());
    }
    Ok([&pic[..at], &front, &part(0xE2, b"MPF\0", &mpf), &pic[at..], &map].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Width and height, as a JPEG says them.
    fn size_of(d: &[u8]) -> (i32, i32) {
        let mut at = 2;
        while d[at + 1] != 0xC0 {
            at += 2 + u16::from_be_bytes([d[at + 2], d[at + 3]]) as usize;
        }
        let n = |i: usize| u16::from_be_bytes([d[at + i], d[at + i + 1]]) as i32;
        (n(7), n(5))
    }

    fn sample() -> (Image, Image) {
        let (mut pic, mut glow) = (Image::filled(320, 200, 0xFF30_6090), Image::filled(320, 200, 0xFF00_0000));
        for y in 0..200 {
            for x in 0..320 {
                let i = (y * 320 + x) as usize;
                if (40..120).contains(&x) && (40..120).contains(&y) {
                    pic.px[i] = 0xFFFF_FFFF;
                    glow.px[i] = 0xFF00_0000 | (96 * 0x01_0101);
                } else if x >= 160 {
                    pic.px[i] = 0xFFFF_C040;
                    glow.px[i] = 0xFF00_0000 | ((x as u32 - 160) / 4 * 0x01_0101);
                }
            }
        }
        (pic, glow)
    }

    #[test]
    fn a_normal_picture_with_its_light_behind_it() {
        let (pic, glow) = sample();
        let d = encode(&pic, &glow, 92).unwrap();
        if let Some(f) = std::env::var_os("JIE_GLOW") {
            std::fs::write(f, &d).unwrap();
        }
        // Opens as it always did.
        assert_eq!(size_of(&d), (320, 200));
        // Where the file says the second one is, there it is.
        let at = d.windows(4).position(|w| w == b"MPF\0").unwrap() + 4;
        let n = |i: usize| u32::from_le_bytes(d[at + i..at + i + 4].try_into().unwrap()) as usize;
        let (first, size, off) = (n(54), n(70), n(74));
        assert_eq!(first, at + off);
        assert_eq!(first + size, d.len());
        let text = String::from_utf8_lossy(&d);
        assert!(text.contains(&format!("Item:Length=\"{size}\"")));
        assert!(text.contains("hdrgm:GainMapMax=\"3\""));
        assert_eq!(d[first..first + 2], [0xFF, 0xD8]);
        assert_eq!(size_of(&d[first..]), (320, 200));
    }

    #[test]
    fn nothing_bright_nothing_more() {
        let pic = Image::filled(40, 30, 0xFF30_6090);
        let dark = Image::filled(40, 30, 0xFF00_0000);
        assert_eq!(encode(&pic, &dark, 92).unwrap(), encode_jpeg(&pic, 92).unwrap());
    }
}
