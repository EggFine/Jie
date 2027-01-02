//! What it takes to change a film: reading pictures and sound back, and writing new ones.

use crate::Result;
use crate::h264::{Decoder, Encoder};
use crate::mp4::{Codec, Track};
use crate::take::{Kept, RATE, TICKS};
use crate::yuv::{Planes, pixels};
use crate::{flac, nal};

/// A picture and when it is shown.
pub type Shown = (u64, Vec<u32>);

/// Turns what lies in a file back into pictures.
pub trait Show {
    /// The next sample of the file; what is ready goes into `out`, often one later.
    fn show(&mut self, at: u64, data: &[u8], out: &mut Vec<Shown>) -> Result<()>;
    /// There is no more.
    fn rest(&mut self, out: &mut Vec<Shown>) -> Result<()>;
}

/// Writes pictures.
pub trait Pack {
    fn pack(&mut self, px: &[u32], at: u64, out: &mut Vec<Kept>) -> Result<()>;
    fn rest(&mut self, out: &mut Vec<Kept>) -> Result<()>;
    /// Known once something came out.
    fn track(&self) -> Option<Track>;
}

/// Turns what lies in a file back into sound, two channels.
pub trait Play {
    fn play(&mut self, data: &[u8], out: &mut Vec<i16>) -> Result<()>;
    /// There is no more.
    fn rest(&mut self, _: &mut Vec<i16>) -> Result<()> {
        Ok(())
    }
}

/// Lets sound be heard, two channels at 48000.
pub trait Speaker {
    /// Waits while there is enough to play already.
    fn say(&mut self, s: &[i16]) -> Result<()>;
    /// Milliseconds until the next of it is heard.
    fn late(&mut self) -> u64;
}

/// How good a new film is to be.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rate {
    /// So that nobody sees a difference.
    Good,
    /// At most so many bits in a second.
    Bits(u32),
}

// ---- with nothing but our own ------------------------------------------------------------------

pub struct SoftShow {
    d: Decoder,
    w: usize,
    h: usize,
}

impl SoftShow {
    pub fn new(t: &Track) -> SoftShow {
        let (w, h) = (t.size.0 as usize, t.size.1 as usize);
        SoftShow { d: Decoder::new(w, h), w, h }
    }
}

impl Show for SoftShow {
    fn show(&mut self, at: u64, data: &[u8], out: &mut Vec<Shown>) -> Result<()> {
        let p = self.d.decode(data).ok_or("this film was not made by Jie")?;
        let (half, mut px) = (p.w / 2, Vec::new());
        pixels(&p.p[0], p.w, &|x, y| (p.p[1][y * half + x], p.p[2][y * half + x]), self.w, self.h, &mut px);
        out.push((at, px));
        Ok(())
    }

    fn rest(&mut self, _: &mut Vec<Shown>) -> Result<()> {
        Ok(())
    }
}

pub struct SoftPack {
    enc: Encoder,
    w: usize,
    h: usize,
    setup: Option<Vec<u8>>,
    rate: Rate,
    qp: f32,
    /// What was written, in bits, up to when.
    spent: f64,
    key: u64,
}

impl SoftPack {
    pub fn new(w: usize, h: usize, rate: Rate) -> SoftPack {
        let qp = if rate == Rate::Good { 20.0 } else { 28.0 };
        SoftPack { enc: Encoder::new(w, h, qp as usize), w, h, setup: None, rate, qp, spent: 0.0, key: 0 }
    }
}

impl Pack for SoftPack {
    fn pack(&mut self, px: &[u32], at: u64, out: &mut Vec<Kept>) -> Result<()> {
        let mut p = Planes::new(self.w.next_multiple_of(16), self.h.next_multiple_of(16));
        p.fill(px, self.w, self.h);
        // Everything new now and then, so that a player can jump there.
        let key = self.setup.is_none() || at > self.key + 5 * TICKS as u64;
        if let Rate::Bits(b) = self.rate {
            // A little ahead is fine, a little behind is better: a first picture costs much.
            let may = b as f64 * (at as f64 / TICKS as f64 + 1.5);
            let off = (self.spent / may.max(1.0)) as f32;
            self.qp = (self.qp + (off - 1.0).clamp(-0.5, 1.0) * 2.0).clamp(18.0, 48.0);
            self.enc.quality(self.qp.round() as usize);
        }
        let (d, key) = self.enc.encode(p, key);
        if key {
            self.key = at;
        }
        self.spent += d.len() as f64 * 8.0;
        if self.setup.is_none() {
            self.setup = nal::avc_setup(&d);
        }
        out.push(Kept { at, key, data: nal::packed(&d, false) });
        Ok(())
    }

    fn rest(&mut self, _: &mut Vec<Kept>) -> Result<()> {
        Ok(())
    }

    fn track(&self) -> Option<Track> {
        let setup = self.setup.clone()?;
        Some(Track { codec: Codec::H264, setup, rate: TICKS, size: (self.w as u32, self.h as u32), name: "Picture" })
    }
}

/// Sound that needs no help from the system.
pub struct Plain(pub Codec);

impl Play for Plain {
    fn play(&mut self, data: &[u8], out: &mut Vec<i16>) -> Result<()> {
        match self.0 {
            Codec::Flac => out.extend(flac::decode(data).ok_or("damaged sound")?),
            _ => out.extend(data.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b))),
        }
        Ok(())
    }
}

// ---- sound -------------------------------------------------------------------------------------

/// Faster or slower without changing how high it sounds: short bits are laid over each other
/// where they fit best.
pub struct Stretch {
    /// In hundredths.
    speed: u32,
    /// What came in and is still needed, and how much went before it.
    src: Vec<(f32, f32)>,
    gone: usize,
    /// The end of what goes out, which the next bit is laid over, and how much went before it.
    out: Vec<(f32, f32)>,
    made: usize,
    /// Where the last bit would have gone on by itself.
    on: usize,
}

const LONG: usize = RATE as usize / 25;
const LAP: usize = LONG / 4;
const SEEK: usize = RATE as usize / 90;

impl Stretch {
    pub fn new(speed: u32) -> Stretch {
        Stretch { speed: speed.clamp(10, 1000), src: Vec::new(), gone: 0, out: Vec::new(), made: 0, on: 0 }
    }

    /// More sound, two channels; `last` when there is no more.
    pub fn put(&mut self, s: &[i16], last: bool) -> Vec<i16> {
        if self.speed == 100 {
            return s.to_vec();
        }
        self.src.extend(s.as_chunks::<2>().0.iter().map(|c| (c[0] as f32, c[1] as f32)));
        let all = self.gone + self.src.len();
        let want = if last { (all as u64 * 100 / self.speed as u64) as usize } else { usize::MAX };
        let gone = self.gone;
        let src = &self.src;
        // Silence where there is no more.
        let at = |i: usize| i.checked_sub(gone).and_then(|i| src.get(i)).copied().unwrap_or_default();
        let both = |i: usize| at(i).0 + at(i).1;
        if self.on == 0 {
            if !last && all < LONG {
                return Vec::new();
            }
            self.out = (0..LONG).map(at).collect();
            self.on = LONG;
        }
        while self.made + self.out.len() < want {
            let near = ((self.made + self.out.len() - LAP) as u64 * self.speed as u64 / 100) as usize;
            if !last && near.max(self.on) + SEEK + LONG > all {
                break;
            }
            // How alike the two are: every few places is enough to tell.
            let fit = |k: usize| -> f32 {
                let (mut sum, mut all) = (0.0, 1.0f32);
                for i in (0..LAP).step_by(6) {
                    let (a, b) = (both(self.on - LAP + i), both(k + i));
                    sum += a * b;
                    all += b * b;
                }
                sum / all.sqrt()
            };
            let from = near.saturating_sub(SEEK);
            let best = (from..near + SEEK).step_by(4).map(|k| (fit(k), k)).fold((fit(near), near), |a, b| if b.0 > a.0 { b } else { a }).1;
            let start = self.out.len() - LAP;
            for i in 0..LAP {
                let t = i as f32 / LAP as f32;
                let (a, b) = (at(self.on - LAP + i), at(best + i));
                self.out[start + i] = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            }
            self.out.extend((best + LAP..best + LONG).map(at));
            self.on = best + LONG;
        }
        let n = if last { want.saturating_sub(self.made).min(self.out.len()) } else { self.out.len().saturating_sub(LAP) };
        self.made += n;
        let ready = self.out.drain(..n).flat_map(|(l, r)| [l as i16, r as i16]).collect();
        // Nothing before these is looked at again.
        let next = ((self.made as u64 * self.speed as u64 / 100) as usize).saturating_sub(SEEK).min(self.on.saturating_sub(LAP));
        let old = next.saturating_sub(self.gone).min(self.src.len());
        self.src.drain(..old);
        self.gone += old;
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faster_but_not_higher() {
        let tone = |n: usize| -> Vec<i16> {
            (0..n).flat_map(|i| [((i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin() * 9000.0) as i16; 2]).collect()
        };
        let crossings = |s: &[i16]| s.chunks(2).map(|c| c[0]).collect::<Vec<_>>().windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        for speed in [50, 150, 200, 400] {
            let (mut s, mut out) = (Stretch::new(speed), Vec::new());
            let all = tone(RATE as usize * 2);
            for part in all.chunks(10_000) {
                out.extend(s.put(part, false));
            }
            assert!(s.src.len() < RATE as usize / 5);
            out.extend(s.put(&[], true));
            let secs = out.len() as f32 / 2.0 / RATE as f32;
            assert!((secs - 200.0 / speed as f32).abs() < 0.01, "{speed}: {secs} s");
            let high = crossings(&out) as f32 / secs;
            assert!((high - 440.0).abs() < 8.0, "{speed}: {high} Hz");
            let jump = out.chunks(2).map(|c| c[0] as i32).collect::<Vec<_>>().windows(2).map(|w| (w[0] - w[1]).abs()).max().unwrap();
            assert!(jump < 1500, "{speed}: cracks, {jump}");
        }
    }

    #[test]
    fn there_and_back() {
        let (w, h) = (70, 50);
        let px: Vec<u32> = (0..w * h).map(|i| 0xFF00_0000 | ((i % w * 3) as u32) << 16 | ((i / w * 4) as u32) << 8 | 90).collect();
        let mut p = SoftPack::new(w, h, Rate::Good);
        let mut out = Vec::new();
        p.pack(&px, 0, &mut out).unwrap();
        let mut s = SoftShow::new(&p.track().unwrap());
        let mut back = Vec::new();
        s.show(0, &out[0].data, &mut back).unwrap();
        let far = back[0]
            .1
            .iter()
            .zip(&px)
            .map(|(a, b)| (0..3).map(|s| ((a >> (s * 8) & 255) as i32 - (b >> (s * 8) & 255) as i32).abs()).max().unwrap())
            .max()
            .unwrap();
        assert!(far < 24, "{far}");
    }
}
