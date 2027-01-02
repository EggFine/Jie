//! A new film from one that was recorded: shorter, cut to a part of the picture, faster,
//! dressed, in another format or small enough to send.

use crate::cut::{Pack, Plain, Play, Rate, Show, Shown, Stretch};
use crate::mp4::{Codec, Sample, Track, Writer};
use crate::read::Film;
use crate::reel::{self, Reel};
use crate::take::{Kept, Press, RATE, TICKS};
use crate::{Result, prores};
use jie_core::geom::Rect;
use jie_core::image::Image;
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

/// What the system lends a hand with.
pub trait Kit {
    fn show(&self, t: &Track) -> Result<Box<dyn Show>>;
    fn pack(&self, size: (usize, usize), fps: u32, hevc: bool, rate: Rate) -> Result<Box<dyn Pack>>;
    /// HEVC with see-through parts.
    fn clear(&self, _: (usize, usize), _: u32, _: Rate) -> Result<Box<dyn Pack>> {
        Err("only Macs make such films".into())
    }
    fn play(&self, t: &Track) -> Result<Box<dyn Play>>;
    fn press(&self) -> Result<Box<dyn Press>>;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Film {
        hevc: bool,
    },
    /// For editing programs, with see-through parts.
    Mov,
    /// HEVC with see-through parts.
    Clear,
    Reel(reel::Kind),
    /// Only what is heard.
    Sound,
    Wav,
}

#[derive(Clone, Debug)]
pub struct Cut {
    /// Thousandths of a second in the old film.
    pub from: u64,
    pub to: u64,
    /// The part of the picture that stays.
    pub crop: Option<Rect>,
    /// In hundredths, like the next two.
    pub speed: u32,
    pub system: u32,
    pub mic: u32,
    /// Width and height against the old film.
    pub scale: u32,
    pub kind: Kind,
    /// Pictures in a second, at most.
    pub fps: u32,
    /// Bytes, at most.
    pub most: Option<u64>,
}

/// What lies around the picture, and how much of it shows through at round corners. Worked
/// out once from a white picture and a black one, as it is the same all through the film.
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pic: Rect,
    under: Vec<u32>,
    /// Where the picture counts only in part: the place, and how much of it in 255.
    part: Vec<(u32, u8)>,
    pub clear: bool,
}

impl Frame {
    pub fn new(white: &Image, black: Image, pic: Rect) -> Frame {
        let part = (pic.y..pic.bottom())
            .flat_map(|y| (pic.x..pic.right()).map(move |x| (y * black.w + x) as usize))
            .map(|i| (i as u32, (white.px[i] & 255) as i32 - (black.px[i] & 255) as i32))
            .filter(|p| p.1 < 255)
            .map(|p| (p.0, p.1.max(0) as u8))
            .collect();
        let clear = black.px.iter().any(|p| p >> 24 != 255);
        Frame { w: black.w as usize, h: black.h as usize, pic, under: black.px, part, clear }
    }

    fn around(&self, px: &[u32]) -> Vec<u32> {
        let mut out = self.under.clone();
        let wide = self.pic.w as usize;
        for (y, row) in px.chunks_exact(wide).enumerate() {
            let at = (self.pic.y as usize + y) * self.w + self.pic.x as usize;
            out[at..at + wide].copy_from_slice(row);
        }
        for &(i, k) in &self.part {
            let i = i as usize;
            out[i] = self.under[i].wrapping_add(jie_core::canvas::scale_px(out[i] & 0xFF_FFFF, k as u32));
        }
        out
    }
}

/// Dresses a picture of that size; none if it stays as it is.
pub type Dress<'a> = &'a dyn Fn(i32, i32) -> Option<Frame>;
/// Told how far it is, in hundredths; says whether to go on.
pub type Tell<'a> = &'a mut dyn FnMut(u32, u64) -> bool;

/// Sound that starts where the film does, in order.
struct Voice {
    track: usize,
    next: usize,
    play: Box<dyn Play>,
    /// Two channels, and where the first of it belongs, in moments of the old film.
    have: Vec<i16>,
    at: u64,
    loud: u32,
}

impl Voice {
    fn new(film: &Film, track: usize, from: u64, loud: u32, kit: &dyn Kit) -> Result<Voice> {
        let t = &film.tracks[track];
        let play: Box<dyn Play> = if matches!(t.codec, Codec::Flac | Codec::Pcm) { Box::new(Plain(t.codec)) } else { kit.play(t)? };
        // One block earlier, as each leans on the one before.
        let next = film.at(track, from).saturating_sub(1);
        let at = film.samples[track].get(next).map_or(0, |p| p.at);
        Ok(Voice { track, next, play, have: Vec::new(), at, loud })
    }

    /// The sound from one moment to another; silence where there is none.
    fn part(&mut self, film: &mut Film, from: u64, to: u64) -> Result<Vec<i16>> {
        while self.at + (self.have.len() as u64 / 2) < to && self.next < film.samples[self.track].len() {
            let d = film.data(self.track, self.next)?;
            let old = self.have.len();
            let p = film.samples[self.track][self.next];
            // Where something is missing in the old film.
            let end = self.at + old as u64 / 2;
            if p.at > end + 64 && old > 0 {
                self.have.resize(old + (p.at - end) as usize * 2, 0);
            }
            self.play.play(&d, &mut self.have)?;
            self.next += 1;
            if self.next == film.samples[self.track].len() {
                self.play.rest(&mut self.have)?;
            }
        }
        let skip = (from.saturating_sub(self.at) as usize * 2).min(self.have.len());
        self.have.drain(..skip);
        self.at += skip as u64 / 2;
        let n = (to - from) as usize * 2;
        let mut out: Vec<i16> = Vec::with_capacity(n);
        out.resize((self.at.saturating_sub(from) as usize * 2).min(n), 0);
        let rest = (n - out.len()).min(self.have.len());
        out.extend(self.have.drain(..rest));
        self.at += rest as u64 / 2;
        out.resize(n, 0);
        Ok(out)
    }
}

/// Everything that is heard, as it will be.
pub struct Sound {
    voices: Vec<Voice>,
    stretch: Stretch,
    /// Moments of the old film.
    now: u64,
    end: u64,
}

impl Sound {
    /// None if the new film is silent.
    pub fn new(film: &Film, c: &Cut, kit: &dyn Kit) -> Result<Option<Sound>> {
        let find = |n: &str| film.tracks.iter().position(|t| t.name == n && t.size.1 == 0);
        let first = film.tracks.iter().position(|t| t.size.1 == 0);
        let picked = match (find("mix"), find("system"), find("mic")) {
            (Some(m), ..) if c.system == 100 && c.mic == 100 => vec![(m, 100)],
            (_, None, None) => first.map(|t| (t, c.system)).into_iter().collect(),
            (_, s, m) => s.map(|t| (t, c.system)).into_iter().chain(m.map(|t| (t, c.mic))).collect(),
        };
        Sound::of(film, c, kit, picked)
    }

    /// These tracks, each as loud as it says.
    fn of(film: &Film, c: &Cut, kit: &dyn Kit, picked: Vec<(usize, u32)>) -> Result<Option<Sound>> {
        let moments = |ms: u64| ms * RATE as u64 / 1000;
        let (from, to) = (moments(c.from), moments(c.to));
        let voices = picked.into_iter().filter(|p| p.1 > 0).map(|(t, loud)| Voice::new(film, t, from, loud, kit)).collect::<Result<Vec<_>>>()?;
        Ok((!voices.is_empty()).then(|| Sound { voices, stretch: Stretch::new(c.speed), now: from, end: to }))
    }

    /// The next half second or so; none at the end.
    pub fn next(&mut self, film: &mut Film) -> Result<Option<Vec<i16>>> {
        if self.now >= self.end {
            return Ok(None);
        }
        let to = (self.now + RATE as u64 / 2).min(self.end);
        let mut sum: Vec<i32> = Vec::new();
        for v in &mut self.voices {
            let s = v.part(film, self.now, to)?;
            sum.resize(s.len(), 0);
            sum.iter_mut().zip(s).for_each(|(a, b)| *a += b as i32 * v.loud as i32 / 100);
        }
        self.now = to;
        let s: Vec<i16> = sum.into_iter().map(crate::take::soft).collect();
        Ok(Some(self.stretch.put(&s, to == self.end)))
    }
}

/// Sound on its way into a file.
struct Line {
    sound: Sound,
    press: Box<dyn Press>,
    wait: Vec<i16>,
    blocks: u64,
    over: bool,
}

impl Line {
    fn end(&self) -> u64 {
        self.blocks * self.press.block() as u64
    }

    /// At least up to a moment of the new film.
    fn until(&mut self, film: &mut Film, until: u64, track: usize, out: &mut Vec<Sample>) -> Result<()> {
        let n = self.press.block() * 2;
        while !self.over && self.end() < until {
            match self.sound.next(film)? {
                Some(s) => self.wait.extend(s),
                None => {
                    self.over = true;
                    // What the encoder holds back has to come out too.
                    let more = self.wait.len().next_multiple_of(n) + self.press.early() * n;
                    self.wait.resize(more, 0);
                }
            }
            let full = self.wait.len() / n * n;
            let mut parts = Vec::new();
            for b in self.wait[..full].chunks(n) {
                self.press.put(b, &mut parts)?;
            }
            self.wait.drain(..full);
            if self.over {
                self.press.rest(&mut parts)?;
            }
            for data in parts {
                let k = self.blocks;
                self.blocks += 1;
                if let Some(k) = k.checked_sub(self.press.early() as u64) {
                    out.push(Sample { track, at: k * n as u64 / 2, key: true, data });
                }
            }
        }
        Ok(())
    }
}

/// The pictures of the old film that the new one shows, at their new times in milliseconds.
struct Scenes {
    track: usize,
    next: usize,
    show: Box<dyn Show>,
    ready: std::collections::VecDeque<Shown>,
    over: bool,
}

impl Scenes {
    fn new(film: &Film, track: usize, from: u64, kit: &dyn Kit) -> Result<Scenes> {
        let k = film.at(track, from * TICKS as u64 / 1000);
        let next = (0..=k).rev().find(|k| film.samples[track].get(*k).is_none_or(|p| p.key)).unwrap_or(0);
        Ok(Scenes { track, next, show: kit.show(&film.tracks[track])?, ready: Default::default(), over: false })
    }

    /// The next one, with its time in the old film.
    fn next(&mut self, film: &mut Film) -> Result<Option<Shown>> {
        loop {
            if let Some((at, px)) = self.ready.pop_front() {
                return Ok(Some((at * 1000 / TICKS as u64, px)));
            }
            if self.over {
                return Ok(None);
            }
            let mut out = Vec::new();
            if let Some(p) = film.samples[self.track].get(self.next).copied() {
                let d = film.data(self.track, self.next)?;
                self.show.show(p.at, &d, &mut out)?;
                self.next += 1;
            } else {
                self.show.rest(&mut out)?;
                self.over = true;
            }
            self.ready.extend(out);
        }
    }
}

/// Where the pictures go.
enum Into {
    Film(Box<dyn Pack>),
    Mov(bool),
    Reel(Box<Reel<File>>),
}

enum End {
    Done,
    /// That many times too large.
    Large(f32),
    Stopped,
}

fn even(v: f32) -> i32 {
    ((v / 2.0).round() as i32 * 2).max(2)
}

/// The whole film again with sound that every player knows, if it has not got that yet and
/// this computer can make it. Says whether anything was written.
pub fn known_sound(film: &mut Film, kit: &dyn Kit, to: &Path) -> Result<bool> {
    let sounds: Vec<Codec> = film.tracks.iter().filter(|t| t.size.1 == 0).map(|t| t.codec).collect();
    let Some(picture) = film.tracks.iter().position(|t| t.size.1 > 0).filter(|_| !sounds.is_empty()) else { return Ok(false) };
    let known = kit.press()?.track().map(|t| t.codec);
    if sounds.iter().all(|s| Some(*s) == known) {
        return Ok(false);
    }
    let long = film.tracks.iter().enumerate().map(|(i, t)| film.long(i) * 1000 / t.rate as u64).max().unwrap_or(0);
    let hevc = film.tracks[picture].codec == Codec::Hevc;
    let c = Cut { from: 0, to: long, crop: None, speed: 100, system: 100, mic: 100, scale: 100, kind: Kind::Film { hevc }, fps: 60, most: None };
    copy(film, &c, &|_, _| None, picture, kit, to)
}

/// Make it. False if it was told to stop.
pub fn make(film: &mut Film, c: &Cut, kit: &dyn Kit, dress: Dress, to: &Path, tell: Tell) -> Result<bool> {
    let picture = film.tracks.iter().position(|t| t.size.1 > 0);
    let sounds_only = matches!(c.kind, Kind::Sound | Kind::Wav);
    let old = film.tracks.iter().enumerate().map(|(i, t)| film.long(i) * 1000 / t.rate as u64).max().unwrap_or(0);
    let c = Cut { to: c.to.min(old), ..c.clone() };
    if c.to < c.from + 20 {
        return Err("nothing is left of it".into());
    }
    if sounds_only {
        return only_sound(film, &c, kit, to, tell);
    }
    let picture = picture.ok_or("there is no picture in it")?;
    if copy(film, &c, dress, picture, kit, to)? {
        return Ok(true);
    }
    let secs = (c.to - c.from) as f32 / 1000.0 * 100.0 / c.speed as f32;
    let (w, h) = film.tracks[picture].size;
    let pic = c.crop.unwrap_or(Rect { x: 0, y: 0, w: w as i32, h: h as i32 });
    let pic = Rect { w: pic.w & !1, h: pic.h & !1, ..pic };
    let mut scale = c.scale as f32 / 100.0;
    let mut rate = Rate::Good;
    let mut fps = c.fps.max(1);
    let Some(most) = c.most else {
        return match try_out(film, &c, kit, dress, to, tell, picture, (pic, scale), rate, fps)? {
            End::Stopped => Ok(false),
            _ => Ok(true),
        };
    };
    let sound = if film.tracks.len() > 1 && matches!(c.kind, Kind::Film { .. } | Kind::Clear) { 128_000.0 } else { 0.0 };
    let mut room = (most as f32 * 8.0 * 0.95 / secs - sound).max(20_000.0);
    for round in 0..7 {
        match try_out(film, &c, kit, dress, to, tell, picture, (pic, scale), rate, fps)? {
            End::Done => return Ok(true),
            End::Stopped => return Ok(false),
            End::Large(k) => match c.kind {
                Kind::Film { .. } | Kind::Clear => {
                    // Fewer bits first. Below some number of them a smaller picture looks better.
                    if let Rate::Bits(_) = rate {
                        room *= 0.9 / k;
                    }
                    fps = fps.min(30);
                    let (w, h) = (pic.w as f32 * scale, pic.h as f32 * scale);
                    let each = room / (w * h * fps as f32);
                    if each < 0.03 {
                        scale = (scale * (each / 0.03).sqrt()).max(0.2);
                    }
                    rate = Rate::Bits(room as u32);
                }
                _ => {
                    if round == 1 && fps > 10 {
                        fps = 10;
                    }
                    scale *= (0.9 / k).sqrt().clamp(0.4, 0.92);
                }
            },
        }
        if pic.w as f32 * scale < 80.0 {
            break;
        }
    }
    let _ = std::fs::remove_file(to);
    Err("it cannot be made that small; shorten it".into())
}

/// A film that only gets shorter keeps its pictures as they are, if it can start with one
/// that needs no other.
fn copy(film: &mut Film, c: &Cut, dress: Dress, picture: usize, kit: &dyn Kit, to: &Path) -> Result<bool> {
    let t = &film.tracks[picture];
    let same = matches!((t.codec, c.kind), (Codec::H264, Kind::Film { hevc: false }) | (Codec::Hevc, Kind::Film { hevc: true }));
    let (w, h) = (t.size.0 as i32, t.size.1 as i32);
    let all = c.crop.is_none_or(|r| r == Rect { x: 0, y: 0, w, h });
    if !same || !all || c.speed != 100 || c.scale != 100 || dress(w, h).is_some() {
        return Ok(false);
    }
    let from = c.from * TICKS as u64 / 1000;
    let k = film.at(picture, from);
    let places = film.samples[picture].clone();
    // Within a hundredth of a second nobody can tell.
    let Some(k) = (k..=k + 1).find(|k| places.get(*k).is_some_and(|p| p.key && p.at.abs_diff(from) <= TICKS as u64 / 100)) else {
        return Ok(false);
    };
    let start = places[k].at;
    let end = (c.to * TICKS as u64 / 1000).max(start + 1);
    let n = places.iter().skip(k).take_while(|p| p.at < end).count();
    let bytes: u64 = places[k..k + n].iter().map(|p| p.size as u64).sum();
    if c.most.is_some_and(|m| bytes as f32 * 1.02 + (c.to - c.from) as f32 * 20.0 > m as f32) {
        return Ok(false);
    }
    // Sound can stay as it is too, unless its loudness changes or few players know it.
    let sounds: Vec<usize> = (0..film.tracks.len()).filter(|i| film.tracks[*i].size.1 == 0).collect();
    let press = if sounds.is_empty() { None } else { Some(kit.press()?) };
    let same = c.system == 100 && c.mic == 100;
    let keep = same && press.as_ref().and_then(|p| p.track()).is_none_or(|p| sounds.iter().all(|i| film.tracks[*i].codec == p.codec));
    let mut lines = Vec::new();
    let mut tracks = vec![film.tracks[picture].clone()];
    let line = |sound| -> Result<Line> { Ok(Line { sound, press: kit.press()?, wait: Vec::new(), blocks: 0, over: false }) };
    if keep {
        tracks.extend(sounds.iter().map(|i| film.tracks[*i].clone()));
    } else if same {
        // Each in a track of its own, as before.
        for i in &sounds {
            let l = line(Sound::of(film, c, kit, vec![(*i, 100)])?.ok_or("no sound")?)?;
            tracks.extend(l.press.track().map(|t| Track { name: film.tracks[*i].name, ..t }));
            lines.push(l);
        }
    } else if let Some(sound) = Sound::new(film, c, kit)? {
        let l = line(sound)?;
        tracks.extend(l.press.track());
        lines.push(l);
    }
    let mut out = Writer::new(File::create(to)?, tracks, false)?;
    let mut next: Vec<usize> = sounds.iter().map(|i| film.at(*i, start * film.tracks[*i].rate as u64 / TICKS as u64)).collect();
    for (p, place) in places.iter().enumerate().skip(k).take(n) {
        let at = place.at - start;
        out.push(Sample { track: 0, at, key: place.key, data: film.data(picture, p)? })?;
        let until = if p + 1 == k + n { end - start } else { at };
        for (i, l) in lines.iter_mut().enumerate() {
            let mut s = Vec::new();
            l.until(film, if p + 1 == k + n { u64::MAX } else { until * RATE as u64 / TICKS as u64 }, i + 1, &mut s)?;
            s.into_iter().try_for_each(|s| out.push(s))?;
        }
        for (i, t) in sounds.iter().enumerate().filter(|_| keep) {
            let rate = film.tracks[*t].rate as u64;
            let zero = start * rate / TICKS as u64;
            while let Some(s) = film.samples[*t].get(next[i]).filter(|s| s.at < zero + until * rate / TICKS as u64).copied() {
                out.push(Sample { track: i + 1, at: s.at.saturating_sub(zero), key: true, data: film.data(*t, next[i])? })?;
                next[i] += 1;
            }
        }
    }
    out.finish()?;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
fn try_out(
    film: &mut Film,
    c: &Cut,
    kit: &dyn Kit,
    dress: Dress,
    to: &Path,
    tell: Tell,
    picture: usize,
    (pic, scale): (Rect, f32),
    rate: Rate,
    fps: u32,
) -> Result<End> {
    let (wide, high) = film.tracks[picture].size;
    let (w, h) = (even(pic.w as f32 * scale), even(pic.h as f32 * scale));
    let frame = dress(w, h);
    let size = frame.as_ref().map_or((w as usize, h as usize), |f| (f.w, f.h));
    let clear = frame.as_ref().is_some_and(|f| f.clear);
    let mut into = match c.kind {
        Kind::Film { hevc } => Into::Film(kit.pack(size, fps, hevc, rate)?),
        Kind::Clear => Into::Film(kit.clear(size, fps, rate)?),
        Kind::Reel(k) => Into::Reel(Box::new(Reel::new(File::create(to)?, k, size.0, size.1, clear)?)),
        _ => Into::Mov(clear),
    };
    let mut line = match &into {
        Into::Reel(_) => None,
        _ => Sound::new(film, c, kit)?
            .map(|sound| -> Result<Line> { Ok(Line { sound, press: kit.press()?, wait: Vec::new(), blocks: 0, over: false }) })
            .transpose()?,
    };
    // Thousandths of a second in the new film.
    let time = |ms: u64| (ms.saturating_sub(c.from)) * 100 / c.speed as u64;
    let end = time(c.to).max(1);
    let mut scenes = Scenes::new(film, picture, c.from, kit)?;
    let mut writer: Option<Writer<File>> = None;
    let mut samples: Vec<Sample> = Vec::new();
    // Waits until it is clear that no later one takes its place.
    let (mut wait, mut first) = (None::<Shown>, true);
    let (mut last, mut least) = (0, end.min(1000 / fps as u64 * 4).max(1));
    let slot = |ms: u64| ms * fps as u64 / 1000;
    let (mut told, mut bytes, mut head) = (0, 0u64, 0u64);
    loop {
        let next = scenes.next(film)?.filter(|n| n.0 < c.to);
        let over = next.is_none();
        let next = next.map(|(at, px)| (time(at), px));
        let due = match (&wait, &next) {
            (Some(w), Some(n)) => slot(n.0) != slot(w.0) && n.0 > 0,
            (w, None) => w.is_some(),
            _ => false,
        };
        if due && let Some((at, px)) = wait.take() {
            let at = if std::mem::take(&mut first) { 0 } else { at };
            // The last one comes twice where that makes the film as long as it should be: a
            // file lets it stay for the shortest time between any two.
            least = least.min(at.checked_sub(last).filter(|d| *d > 0).unwrap_or(least));
            last = at;
            let rest = end.saturating_sub(at);
            let twice = if rest >= least * 2 { end - least } else { at + rest / 2 };
            let times = [Some(at), (over && !matches!(into, Into::Reel(_)) && rest > least + 4).then_some(twice)];
            let px = picture_of(px, (wide as usize, high as usize), pic, (w, h));
            let px = frame.as_ref().map_or_else(|| px.clone(), |f| f.around(&px));
            for at in times.into_iter().flatten() {
                let ticks = at * TICKS as u64 / 1000;
                let mut kept: Vec<Kept> = Vec::new();
                match &mut into {
                    Into::Film(p) => p.pack(&px, ticks, &mut kept)?,
                    Into::Mov(clear) => kept.push(Kept { at: ticks, key: true, data: prores::encode(&px, size.0, size.1, *clear) }),
                    Into::Reel(r) => r.add(at, &px)?,
                }
                samples.extend(kept.into_iter().map(|k| Sample { track: 0, at: k.at, key: k.key, data: k.data }));
            }
            let done = at as f32 / end as f32;
            if let Into::Reel(r) = &into {
                bytes = r.size();
            }
            // The first picture is whole, and later ones may be only what changes. A reel waits
            // for the next one, and has little more than its name until then.
            if head == 0 && bytes > 100 {
                head = bytes;
            }
            // No need to go to the end when it will be far too large.
            if let Some(m) = c.most.filter(|m| bytes > *m && matches!(into, Into::Reel(_))) {
                return Ok(End::Large(bytes as f32 / done.max(0.01) / m as f32));
            }
            let now = (done * 100.0) as u32;
            if now != told {
                told = now;
                let whole = if now < 2 || head == 0 { 0 } else { head + (bytes.saturating_sub(head) as f32 / done.max(0.01)) as u64 };
                if !tell(now, whole) {
                    return Ok(End::Stopped);
                }
            }
        }
        if over && let Into::Film(p) = &mut into {
            let mut kept = Vec::new();
            p.rest(&mut kept)?;
            samples.extend(kept.into_iter().map(|k| Sample { track: 0, at: k.at, key: k.key, data: k.data }));
        }
        if !matches!(into, Into::Reel(_)) {
            if writer.is_none() {
                let t = match &into {
                    Into::Film(p) => p.track(),
                    _ => Some(prores::track(size.0, size.1)),
                };
                if let Some(t) = t.filter(|_| !samples.is_empty()) {
                    let mut tracks = vec![t];
                    tracks.extend(line.as_ref().and_then(|l| l.press.track()));
                    writer = Some(Writer::new(File::create(to)?, tracks, matches!(c.kind, Kind::Mov | Kind::Clear))?);
                }
            }
            if let Some(f) = &mut writer {
                let at = samples.last().map_or(0, |s| s.at);
                bytes += samples.iter().map(|s| s.data.len() as u64).sum::<u64>();
                samples.drain(..).try_for_each(|s| f.push(s))?;
                if let Some(l) = &mut line {
                    l.until(film, if over { u64::MAX } else { at * RATE as u64 / TICKS as u64 }, 1, &mut samples)?;
                    bytes += samples.iter().map(|s| s.data.len() as u64).sum::<u64>();
                    samples.drain(..).try_for_each(|s| f.push(s))?;
                }
            }
        }
        if over {
            break;
        }
        // Everything before the beginning is only needed for what comes after it.
        wait = next;
    }
    match into {
        Into::Reel(r) => drop(r.finish(end)?),
        _ => drop(writer.ok_or("the encoder gave nothing")?.finish()?),
    }
    let bytes = std::fs::metadata(to)?.len();
    Ok(match c.most {
        Some(m) if bytes > m => End::Large(bytes as f32 / m as f32),
        _ => End::Done,
    })
}

/// The part that stays, at its new size.
pub fn picture_of(px: Vec<u32>, (wide, high): (usize, usize), r: Rect, (w, h): (i32, i32)) -> Vec<u32> {
    let all = Rect { x: 0, y: 0, w: wide as i32, h: high as i32 };
    if r == all && (w, h) == (all.w, all.h) {
        return px;
    }
    let img = Image { w: all.w, h: all.h, px };
    let img = if r == all { img } else { img.crop(r) };
    if (img.w, img.h) == (w, h) { img.px } else { img.resized(w, h).px }
}

fn only_sound(film: &mut Film, c: &Cut, kit: &dyn Kit, to: &Path, tell: Tell) -> Result<bool> {
    let mut sound = Sound::new(film, c, kit)?.ok_or("there is no sound in it")?;
    let all = (c.to - c.from).max(1) * RATE as u64 / 1000;
    let from = sound.now;
    if c.kind == Kind::Wav {
        let mut f = File::create(to)?;
        f.write_all(&wav(0))?;
        let mut n = 0;
        while let Some(s) = sound.next(film)? {
            let d: Vec<u8> = s.iter().flat_map(|v| v.to_le_bytes()).collect();
            f.write_all(&d)?;
            n += d.len() as u32;
            if !tell(((sound.now - from) * 100 / all) as u32, all * 4 + 44) {
                return Ok(false);
            }
        }
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&wav(n))?;
        return Ok(true);
    }
    let press = kit.press()?;
    let mut f = Writer::new(File::create(to)?, vec![press.track().ok_or("no encoder for sound")?], false)?;
    let mut line = Line { sound, press, wait: Vec::new(), blocks: 0, over: false };
    let mut out = Vec::new();
    while !line.over {
        line.until(film, line.end() + 1, 0, &mut out)?;
        out.drain(..).try_for_each(|s| f.push(s))?;
        if !tell(((line.sound.now - from) * 100 / all) as u32, 0) {
            return Ok(false);
        }
    }
    f.finish()?;
    Ok(true)
}

fn wav(n: u32) -> Vec<u8> {
    let mut o = b"RIFF".to_vec();
    o.extend((n + 36).to_le_bytes());
    o.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    o.extend(RATE.to_le_bytes());
    o.extend((RATE * 4).to_le_bytes());
    o.extend(b"\x04\0\x10\0data");
    o.extend(n.to_le_bytes());
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cut::{SoftPack, SoftShow};
    use crate::take::Lossless;
    use jie_core::geom::rect;

    struct Own;

    impl Kit for Own {
        fn show(&self, t: &Track) -> Result<Box<dyn Show>> {
            Ok(Box::new(SoftShow::new(t)))
        }
        fn pack(&self, (w, h): (usize, usize), _: u32, _: bool, rate: Rate) -> Result<Box<dyn Pack>> {
            Ok(Box::new(SoftPack::new(w, h, rate)))
        }
        fn play(&self, _: &Track) -> Result<Box<dyn Play>> {
            Err("not here".into())
        }
        fn press(&self) -> Result<Box<dyn Press>> {
            Ok(Box::new(Lossless::new()))
        }
    }

    const W: usize = 320;
    const H: usize = 200;

    /// Four seconds: a ball that crosses the picture, and a beep at every second.
    fn old(to: &Path) -> Film {
        let mut enc = SoftPack::new(W, H, Rate::Good);
        let mut kept = Vec::new();
        for t in 0..80 {
            enc.pack(&crate::reel::tests::scene(W, H, t / 2, false), t as u64 * 4500, &mut kept).unwrap();
        }
        let mut press = Lossless::new();
        let n = press.block();
        let tracks = vec![enc.track().unwrap(), Track { name: "system", ..press.track().unwrap() }, Track { name: "mic", ..press.track().unwrap() }];
        let mut f = Writer::new(File::create(to).unwrap(), tracks, false).unwrap();
        kept.into_iter().for_each(|k| f.push(Sample { track: 0, at: k.at, key: k.key, data: k.data }).unwrap());
        for track in [1, 2] {
            for b in 0..4 * RATE as usize / n {
                let beep = |i: usize| if (i % RATE as usize) < 2400 { ((i as f32 * 0.06 * track as f32).sin() * 8000.0) as i16 } else { 0 };
                let mut out = Vec::new();
                press.put(&(b * n..(b + 1) * n).flat_map(|i| [beep(i); 2]).collect::<Vec<_>>(), &mut out).unwrap();
                f.push(Sample { track, at: (b * n) as u64, key: true, data: out.remove(0) }).unwrap();
            }
        }
        f.finish().unwrap();
        Film::open(File::open(to).unwrap()).unwrap()
    }

    #[test]
    fn cuts_and_changes() {
        let dir = std::env::var_os("JIE_OUT").map_or_else(std::env::temp_dir, std::path::PathBuf::from);
        let mut film = old(&dir.join("old.mp4"));
        assert_eq!(film.tracks.iter().map(|t| t.name).collect::<Vec<_>>(), ["", "system", "mic"]);
        let whole = Cut {
            from: 0,
            to: 4000,
            crop: None,
            speed: 100,
            system: 100,
            mic: 100,
            scale: 100,
            kind: Kind::Film { hevc: false },
            fps: 60,
            most: None,
        };
        let plain = |_: i32, _: i32| None;
        let framed = |w: i32, h: i32| {
            let with = |c: u32| {
                let mut i = Image::new(w + 40, h + 40);
                for y in 20..h + 20 {
                    i.row_mut(y)[20..w as usize + 20].fill(c);
                }
                i.px[((20 * (w + 40)) + 20) as usize] = 0xFF00_0000 | ((c & 0xFF_FFFF) / 3);
                i
            };
            Some(Frame::new(&with(0xFFFF_FFFF), with(0xFF00_0000), rect(20, 20, w, h)))
        };
        type Try<'a> = (&'static str, Cut, Dress<'a>, (u32, u32), f32);
        let all: Vec<Try> = vec![
            ("same.mp4", whole.clone(), &plain, (320, 200), 4.0),
            ("short.mp4", Cut { from: 1030, to: 2500, ..whole.clone() }, &plain, (320, 200), 1.47),
            ("part.mp4", Cut { crop: Some(rect(20, 40, 101, 80)), ..whole.clone() }, &plain, (100, 80), 4.0),
            ("fast.mp4", Cut { speed: 200, mic: 30, ..whole.clone() }, &plain, (320, 200), 2.0),
            ("slow.mp4", Cut { from: 1000, to: 3000, speed: 50, ..whole.clone() }, &plain, (320, 200), 4.0),
            ("framed.mp4", Cut { scale: 50, ..whole.clone() }, &framed, (200, 140), 4.0),
            ("framed.mov", Cut { to: 1000, kind: Kind::Mov, ..whole.clone() }, &framed, (360, 240), 1.0),
            ("framed.webp", Cut { to: 1000, fps: 15, kind: Kind::Reel(reel::Kind::Webp), ..whole.clone() }, &framed, (360, 240), 1.0),
            ("framed.png", Cut { to: 1000, fps: 15, kind: Kind::Reel(reel::Kind::Png), ..whole.clone() }, &framed, (360, 240), 1.0),
            ("small.gif", Cut { fps: 15, kind: Kind::Reel(reel::Kind::Gif), most: Some(40_000), ..whole.clone() }, &plain, (0, 0), 4.0),
            ("small.mp4", Cut { most: Some(30_000), ..whole.clone() }, &plain, (0, 0), 4.0),
            ("sound.wav", Cut { from: 500, kind: Kind::Wav, ..whole.clone() }, &plain, (0, 0), 3.5),
            ("sound.m4a", Cut { kind: Kind::Sound, ..whole.clone() }, &plain, (0, 0), 4.0),
        ];
        for (name, c, dress, size, long) in all {
            let to = dir.join(name);
            let mut told = Vec::new();
            assert!(make(&mut film, &c, &Own, dress, &to, &mut |n, b| (told.push((n, b)), true).1).unwrap(), "{name}");
            let bytes = std::fs::metadata(&to).unwrap().len();
            // Half way through it is known roughly how large it will be.
            if let Some(half) = told.iter().rev().find(|t| t.0 <= 60 && t.1 > 0).filter(|_| c.most.is_none()) {
                assert!(half.1.abs_diff(bytes) < bytes / 2, "{name}: {half:?} of {bytes}");
            }
            assert!(c.most.is_none_or(|m| bytes <= m), "{name}: {bytes}");
            if let Kind::Film { .. } | Kind::Mov = c.kind {
                let f = Film::open(File::open(&to).unwrap()).unwrap();
                assert!(size.0 == 0 || f.tracks[0].size == size, "{name}: {:?}", f.tracks[0].size);
                let secs = f.long(0) as f32 / TICKS as f32;
                assert!((secs - long).abs() < 0.06, "{name}: {secs}");
                let heard = f.long(1) as f32 / RATE as f32;
                assert!((heard - long).abs() < 0.1, "{name}: {heard}");
            }
        }
    }
}
