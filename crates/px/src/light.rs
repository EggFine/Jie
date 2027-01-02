//! Screens that show more than white. A picture of one comes as light: three half floats for
//! each pixel, where 1.0 is white and a lamp may be 8.0. What is kept of it is a normal
//! picture, and beside it how much brighter than white each pixel was.

use crate::image::Image;

/// Steps of brightness for each doubling of light, as the second picture counts them.
pub const STEPS: f32 = 32.0;

/// Half a float: ten bits after the point, five of exponent.
fn whole(h: u16) -> f32 {
    let (e, m) = ((h >> 10 & 31) as i32, (h & 1023) as f32);
    let v = match e {
        0 => m / 1024.0 * 2f32.powi(-14),
        31 => 0.0,
        _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    };
    if h >> 15 == 1 { -v } else { v }
}

/// As numbers in a picture go: even steps for the eye, not for the light.
fn coded(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

const DARK: u32 = 0xFF00_0000;

/// Light into pictures, for one brightness of white.
pub struct Light {
    k: f32,
    /// For every half float: its number in a picture, and whether it is above white.
    all: Vec<u8>,
    over: Vec<bool>,
}

impl Light {
    /// `white` is what white is in the light.
    pub fn new(white: f32) -> Light {
        let k = 1.0 / white.max(0.01);
        let every = 0..=u16::MAX;
        Light {
            k,
            all: every.clone().map(|h| (coded(whole(h) * k) * 255.0 + 0.5) as u8).collect(),
            over: every.map(|h| whole(h) * k > 1.012).collect(),
        }
    }

    /// One row. A lamp keeps its colour and loses what is above white; `shine` is told where,
    /// and how much that was in [`STEPS`].
    pub fn row(&self, from: &[[u16; 4]], to: &mut [u32], shine: &mut dyn FnMut(usize, u32)) {
        let px = |c: [u8; 3]| DARK | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
        for (x, (o, c)) in to.iter_mut().zip(from).enumerate() {
            let c = [c[0], c[1], c[2]];
            if !c.iter().any(|c| self.over[*c as usize]) {
                *o = px(c.map(|c| self.all[c as usize]));
                continue;
            }
            let v = c.map(|c| whole(c) * self.k);
            let most = v[0].max(v[1]).max(v[2]);
            *o = px(v.map(|v| (coded(v / most) * 255.0 + 0.5) as u8));
            shine(x, (most.log2() * STEPS + 0.5).clamp(0.0, 255.0) as u32);
        }
    }

    /// A whole picture; `row` gives each row of light. Beside it, where it is brighter than
    /// white, how much that is, in the lowest byte of each pixel.
    pub fn split<'a>(&self, w: i32, h: i32, row: &dyn Fn(usize) -> &'a [[u16; 4]]) -> (Image, Option<Image>) {
        let mut pic = Image::new(w, h);
        let mut glow: Option<Image> = None;
        let wide = w.max(1) as usize;
        for (y, out) in pic.px.chunks_exact_mut(wide).enumerate() {
            self.row(row(y), out, &mut |x, by| {
                glow.get_or_insert_with(|| Image::filled(w, h, DARK)).px[y * wide + x] = DARK | (by * 0x01_0101);
            });
        }
        (pic, glow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The way back, for numbers that fit.
    fn half(v: f32) -> u16 {
        if v <= 0.0 {
            return 0;
        }
        let e = v.log2().floor().max(-14.0) as i32;
        let m = v / 2f32.powi(e);
        if m < 1.0 { (m * 1024.0).round() as u16 } else { ((e + 15) as u16) << 10 | ((m - 1.0) * 1024.0).round() as u16 }
    }

    fn light(c: u8) -> f32 {
        let v = c as f32 / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }

    #[test]
    fn what_is_not_brighter_than_white_stays_exact() {
        // White set to 200 nits, as Windows counts: 2.5 times 80.
        let row: Vec<[u16; 4]> = (0..=255u8).map(|c| [half(light(c) * 2.5), half(light(255 - c) * 2.5), half(light(c / 2) * 2.5), 0]).collect();
        let (pic, glow) = Light::new(2.5).split(256, 1, &|_| &row);
        assert!(glow.is_none());
        for (c, p) in pic.px.iter().enumerate() {
            let c = c as u32;
            assert_eq!(*p, 0xFF00_0000 | (c << 16) | ((255 - c) << 8) | (c / 2));
        }
    }

    #[test]
    fn lamps_keep_their_colour_and_tell_how_bright_they_are() {
        let row = [[half(8.0), half(4.0), 0, 0], [half(1.0); 4], [half(16.0); 4], [half(2.0), half(0.5), half(0.5), 0]];
        let (pic, glow) = Light::new(1.0).split(4, 1, &|_| &row);
        let g = glow.unwrap();
        let by: Vec<u32> = g.px.iter().map(|p| p & 255).collect();
        assert_eq!(by, [96, 0, 128, 32]);
        assert_eq!(pic.px[1], 0xFFFF_FFFF);
        assert_eq!(pic.px[2], 0xFFFF_FFFF);
        // Half the light is 188 in numbers, a quarter 137.
        assert_eq!(pic.px[0], 0xFFFF_BC00);
        assert_eq!(pic.px[3], 0xFFFF_8989);
    }
}
