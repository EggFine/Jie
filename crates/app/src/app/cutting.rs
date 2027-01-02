//! The two processes behind the cutting window: one shows the film and plays it, the other
//! makes the new one. Both are told what to do in lines, and answer in lines; after a line
//! about a picture come its pixels.

use crate::platform::{self, Lent, Result, film};
use jie_core::canvas::over;
use jie_core::codec::decode_png;
use jie_core::cutter::{Choice, OUTS, Out};
use jie_core::geom::{Rect, rect};
use jie_core::image::Image;
use jie_core::look::{Dress, Look, Paper};
use jie_film::cut::{Show, Shown};
use jie_film::make::{self, Cut, Frame, Kind, Kit, Sound, picture_of};
use jie_film::read::Film;
use jie_film::reel;
use jie_film::take::TICKS;
use std::fs::File;
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

/// What can be made on this computer.
pub fn outs() -> Vec<Out> {
    let known = film::press_known().and_then(|p| p.track().ok_or_else(|| "".into())).is_ok_and(|t| t.codec == jie_film::mp4::Codec::Aac);
    OUTS.into_iter()
        .filter(|o| match o {
            Out::Hevc => film::pack((640, 360), 30, true, jie_film::cut::Rate::Good).is_ok(),
            #[cfg(target_os = "macos")]
            Out::Clear => film::clear((640, 360), 30, jie_film::cut::Rate::Good).is_ok(),
            #[cfg(not(target_os = "macos"))]
            Out::Clear => false,
            Out::M4a => known,
            _ => true,
        })
        .collect()
}

fn say(line: &str) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{line}").and_then(|_| o.flush());
}

fn say_picture(head: &str, w: i32, h: i32, px: &[u32]) -> Result<()> {
    let mut o = std::io::stdout().lock();
    writeln!(o, "{head} {w} {h}")?;
    let bytes: Vec<u8> = px.iter().flat_map(|p| p.to_le_bytes()).collect();
    o.write_all(&bytes)?;
    o.flush()?;
    Ok(())
}

/// Lines from the other process; ends with it.
fn orders() -> Receiver<String> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(|l| l.ok()) {
            if tx.send(l).is_err() {
                return;
            }
        }
    });
    rx
}

fn long_of(film: &Film) -> u64 {
    film.tracks.iter().enumerate().map(|(i, t)| film.long(i) * 1000 / t.rate.max(1) as u64).max().unwrap_or(0)
}

// ---- looking at it -------------------------------------------------------------------------------

struct Viewer {
    film: Film,
    track: usize,
    show: Option<Box<dyn Show>>,
    /// The next sample for the decoder, and the picture that came out last.
    next: usize,
    last: Option<Shown>,
    /// Came out already, but belongs to later.
    more: std::collections::VecDeque<Shown>,
    size: (i32, i32),
    part: Rect,
}

impl Viewer {
    fn full(&self) -> (usize, usize) {
        let (w, h) = self.film.tracks[self.track].size;
        (w as usize, h as usize)
    }

    fn send(&self, head: &str, px: &[u32], (w, h): (i32, i32), part: Rect) -> Result<()> {
        let all = self.full();
        let px = if part == rect(0, 0, all.0 as i32, all.1 as i32) && (w, h) == (part.w, part.h) {
            return say_picture(head, w, h, px);
        } else {
            picture_of(px.to_vec(), all, part, (w, h))
        };
        say_picture(head, w, h, &px)
    }

    /// The next picture in the order of time.
    fn step(&mut self) -> Result<Option<Shown>> {
        loop {
            if let Some(s) = self.more.pop_front() {
                return Ok(Some(s));
            }
            let Some(show) = &mut self.show else { return Ok(None) };
            let mut out = Vec::new();
            if let Some(p) = self.film.samples[self.track].get(self.next).copied() {
                let d = self.film.data(self.track, self.next)?;
                show.show(p.at, &d, &mut out)?;
                self.next += 1;
            } else {
                // After this it has to begin anew.
                show.rest(&mut out)?;
                self.show = None;
                if out.is_empty() {
                    return Ok(None);
                }
            }
            self.more.extend(out);
        }
    }

    /// Begin at the last picture before `k` that needs no other.
    fn enter(&mut self, k: usize) -> Result<()> {
        let key = (0..=k).rev().find(|k| self.film.samples[self.track][*k].key).unwrap_or(0);
        self.show = Some(Lent.show(&self.film.tracks[self.track])?);
        self.next = key;
        self.more.clear();
        self.last = None;
        Ok(())
    }

    /// Decode up to the picture that is seen at a time. Gives up when told something new.
    fn find(&mut self, ms: u64, orders: &mut dyn FnMut() -> bool) -> Result<bool> {
        let k = self.film.at(self.track, ms * TICKS as u64 / 1000);
        let Some(want) = self.film.samples[self.track].get(k).map(|p| p.at) else { return Ok(false) };
        if self.last.as_ref().is_some_and(|l| l.0 == want) {
            return Ok(true);
        }
        let key = (0..=k).rev().find(|k| self.film.samples[self.track][*k].key).unwrap_or(0);
        let ahead = self.show.is_some() && self.last.as_ref().is_some_and(|l| l.0 < want) && self.next > key;
        if !ahead {
            self.enter(k)?;
        }
        let mut rough = k - key > 12 && !ahead;
        while let Some(s) = self.step()? {
            let there = s.0 >= want;
            if std::mem::take(&mut rough) {
                // Something to look at until the right one is there.
                self.send("rough", &s.1, self.size, self.part)?;
            }
            self.last = Some(s);
            if there {
                return Ok(true);
            }
            if orders() {
                return Ok(false);
            }
        }
        Ok(self.last.is_some())
    }

    fn look(&mut self, ms: u64, orders: &mut dyn FnMut() -> bool) -> Result<()> {
        if self.find(ms, orders)?
            && let Some((_, px)) = &self.last
        {
            self.send(&format!("pic {ms}"), px, self.size, self.part)?;
        }
        Ok(())
    }
}

/// `cut FILE`: "view W H X Y W H", "look MS", "strip N W H", "play FROM TO SPEED LOUD LOUD",
/// "halt". Answers "film W H MS SYSTEM MIC HEVC", "pic MS W H", "small N W H", "at MS", "end".
pub fn serve(file: &str) -> Result<()> {
    let film = Film::open(File::open(file)?)?;
    let track = film.tracks.iter().position(|t| t.size.1 > 0);
    let heard = |n: &str| film.tracks.iter().any(|t| t.name == n && t.size.1 == 0);
    // One sound without a name is taken for the computer's.
    let some = film.tracks.iter().any(|t| t.size.1 == 0);
    let (mic, system) = (heard("mic"), heard("system") || (some && !heard("mic")));
    let (w, h) = track.map_or((0, 0), |t| film.tracks[t].size);
    let hevc = track.is_some_and(|t| film.tracks[t].codec == jie_film::mp4::Codec::Hevc);
    say(&format!("film {w} {h} {} {} {} {}", long_of(&film), system as u8, mic as u8, hevc as u8));
    let rx = orders();
    let mut waiting = std::collections::VecDeque::new();
    let all = rect(0, 0, w as i32, h as i32);
    let size = (w as i32, h as i32);
    let mut v = track.map(|track| Viewer { film, track, show: None, next: 0, last: None, more: Default::default(), size, part: all });
    loop {
        let line: String = match waiting.pop_front() {
            Some(l) => l,
            None => match rx.recv() {
                Ok(l) => l,
                Err(_) => return Ok(()),
            },
        };
        let (what, rest) = line.split_once(' ').unwrap_or((&line, ""));
        let n: Vec<i32> = rest.split(' ').map_while(|n| n.parse().ok()).collect();
        waiting.extend(rx.try_iter());
        match (what, &n[..]) {
            ("view", &[w, h, x, y, cw, ch]) => {
                if let Some(v) = &mut v {
                    v.size = (w.clamp(2, 8000), h.clamp(2, 8000));
                    v.part = rect(x, y, cw, ch).intersect(&all);
                }
            }
            ("look", &[ms]) => {
                // Only the newest counts.
                if waiting.iter().any(|l: &String| l.starts_with("look") || l.starts_with("play")) {
                    continue;
                }
                if let Some(v) = &mut v {
                    v.look(ms as u64, &mut || {
                        waiting.extend(rx.try_iter());
                        waiting.iter().any(|l| l.starts_with("look") || l.starts_with("play"))
                    })?;
                }
            }
            ("strip", &[count, w, h]) => {
                if let Some(v) = &mut v {
                    strip(file, v, count, w, h)?;
                }
            }
            ("play", &[from, to, speed, a, b]) => {
                let c = Cut { from: from as u64, to: to as u64, speed: speed as u32, system: a as u32, mic: b as u32, ..whole() };
                play(file, v.as_mut(), &c, &rx, &mut waiting)?;
            }
            _ => {}
        }
    }
}

fn whole() -> Cut {
    Cut { from: 0, to: 0, crop: None, speed: 100, system: 100, mic: 100, scale: 100, kind: Kind::Film { hevc: false }, fps: 60, most: None }
}

/// Small pictures from all over the film: each from a place that is quick to get at.
fn strip(file: &str, v: &Viewer, count: i32, w: i32, h: i32) -> Result<()> {
    let (file, track) = (file.to_string(), v.track);
    let all = v.full();
    std::thread::spawn(move || {
        let go = || -> Result<()> {
            let film = Film::open(File::open(&file)?)?;
            let long = film.long(track);
            let places = film.samples[track].clone();
            let mut v = Viewer { film, track, show: None, next: 0, last: None, more: Default::default(), size: (w, h), part: Rect::EMPTY };
            // As much of the middle as fits the shape.
            let (fw, fh) = (all.0 as i32, all.1 as i32);
            let k = (fw as f32 / w as f32).min(fh as f32 / h as f32);
            let (cw, ch) = (((w as f32 * k) as i32).clamp(1, fw), ((h as f32 * k) as i32).clamp(1, fh));
            let part = rect((fw - cw) / 2, (fh - ch) / 2, cw, ch);
            for i in 0..count {
                let at = long * (i as u64 * 2 + 1) / (count as u64 * 2);
                let exact = v.film.at(track, at);
                // The nearest that needs no other, if it lies within this piece.
                let near = (0..places.len()).filter(|k| places[*k].key).min_by_key(|k| places[*k].at.abs_diff(at));
                let k = near.filter(|k| places[*k].at.abs_diff(at) < long / count as u64 / 2).unwrap_or(exact);
                if v.find(places[k].at * 1000 / TICKS as u64 + 1, &mut || false)?
                    && let Some((_, px)) = &v.last
                {
                    v.send(&format!("small {i}"), px, (w, h), part)?;
                }
            }
            Ok(())
        };
        let _ = go();
    });
    Ok(())
}

fn play(file: &str, mut v: Option<&mut Viewer>, c: &Cut, rx: &Receiver<String>, waiting: &mut std::collections::VecDeque<String>) -> Result<()> {
    let over = Arc::new(AtomicBool::new(false));
    let (tx, began) = channel::<u64>();
    let (name, cut, stop) = (file.to_string(), c.clone(), over.clone());
    let sound = std::thread::spawn(move || {
        let go = || -> Result<()> {
            let mut film = Film::open(File::open(&name)?)?;
            let Some(mut s) = Sound::new(&film, &cut, &Lent)? else { return Ok(()) };
            let first = s.next(&mut film)?;
            let mut to = film::speaker()?;
            let mut next = first;
            let mut told = false;
            while let Some(part) = next {
                for p in part.chunks(4800) {
                    if stop.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    if !std::mem::replace(&mut told, true) {
                        let _ = tx.send(to.late());
                    }
                    to.say(p)?;
                }
                next = s.next(&mut film)?;
            }
            // What is still on its way has to be heard.
            let end = Instant::now() + Duration::from_millis(to.late());
            while Instant::now() < end && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(())
        };
        if let Err(e) = go()
            && cfg!(debug_assertions)
        {
            eprintln!("sound: {e}");
        }
    });
    if let Some(v) = v.as_mut() {
        v.find(c.from, &mut || false)?;
    }
    // Pictures go by the sound, if there is any.
    let late = began.recv_timeout(Duration::from_millis(700)).unwrap_or(0);
    let start = Instant::now() + Duration::from_millis(late);
    let due = |ms: u64| start + Duration::from_millis(ms.saturating_sub(c.from) * 100 / c.speed as u64);
    let mut shown = v.as_ref().and_then(|v| v.last.clone());
    let halted = loop {
        let now = Instant::now();
        if now >= due(c.to) {
            break false;
        }
        let mut until = (now + Duration::from_millis(40)).min(due(c.to));
        if let Some(v) = v.as_mut() {
            match shown.take() {
                Some((at, px)) => {
                    let ms = at * 1000 / TICKS as u64;
                    if due(ms) > now {
                        until = until.min(due(ms));
                        shown = Some((at, px));
                    } else {
                        // Too late ones are left out.
                        if now < due(ms) + Duration::from_millis(120) {
                            v.send(&format!("pic {}", ms.max(c.from)), &px, v.size, v.part)?;
                        }
                        v.last = Some((at, px));
                        shown = v.step()?;
                        until = Instant::now();
                    }
                }
                None if v.show.is_some() => shown = v.step()?,
                None => {}
            }
        }
        if v.is_none() || shown.is_none() {
            let past = now.saturating_duration_since(start).as_millis() as u64;
            say(&format!("at {}", c.from + past * c.speed as u64 / 100));
        }
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(l) => {
                // A change of size does not stop it.
                let other = !l.starts_with("view");
                waiting.push_back(l);
                if other {
                    break true;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break true,
        }
    };
    over.store(true, Ordering::Relaxed);
    let _ = sound.join();
    // The one that was decoded but not shown yet.
    if let (Some(v), Some(s)) = (v, shown) {
        v.more.push_front(s);
    }
    if !halted {
        say("end");
    }
    Ok(())
}

// ---- making the new one --------------------------------------------------------------------------

/// Everything the window knows that the new film needs.
pub struct Order {
    pub choice: Choice,
    pub look: Look,
    /// Of the screen it was recorded on.
    pub scale: f32,
    pub tone: u32,
    pub paper: String,
}

impl Order {
    pub fn to_args(&self) -> Vec<String> {
        vec![self.choice.to_line(), self.look.to_line(), self.scale.to_string(), self.tone.to_string(), self.paper.clone()]
    }

    fn from_args(a: &[&str]) -> Option<Order> {
        let [choice, look, scale, tone, paper] = a else { return None };
        Some(Order {
            choice: Choice::from_line(choice)?,
            look: Look::from_line(look).unwrap_or_default(),
            scale: scale.parse().ok()?,
            tone: tone.parse().ok()?,
            paper: paper.to_string(),
        })
    }

    /// What lies around a picture of that size.
    fn dress(&self, whole: i32, w: i32, h: i32, paper: Option<&Paper>, fonts: &jie_core::text::Fonts) -> Option<Frame> {
        let c = &self.choice;
        if c.dress == Dress::Plain {
            return None;
        }
        let look = Look { dress: c.dress, ..self.look.clone() };
        let s = self.scale * w as f32 / whole.max(1) as f32;
        let pic = rect(0, 0, w, h);
        let all = look.outer(pic, s);
        let with = |p: u32| {
            let i = look.apply(&Image::filled(w, h, p), s, Some(self.tone), paper, fonts);
            // Films have even sizes.
            let mut i = if i.w % 2 + i.h % 2 > 0 { i.crop(rect(0, 0, i.w & !1, i.h & !1)) } else { i };
            if c.out.is_flat() {
                i.px.iter_mut().for_each(|p| *p = over(0xFFFF_FFFF, *p));
            }
            i
        };
        Some(Frame::new(&with(0xFFFF_FFFF), with(0xFF00_0000), rect(-all.x, -all.y, w, h)))
    }
}

/// `make FILE NEW-FILE ORDER...`: says "done FILE", "gone" or "no MESSAGE", and "at PERCENT BYTES"
/// in between.
pub fn make(file: &str, to: &str, order: &[&str]) -> Result<()> {
    let o = Order::from_args(order).ok_or("nothing to do")?;
    let c = &o.choice;
    let mut film = Film::open(File::open(file)?)?;
    let kind = match c.out {
        Out::Mp4 => Kind::Film { hevc: false },
        Out::Hevc => Kind::Film { hevc: true },
        Out::Mov => Kind::Mov,
        Out::Clear => Kind::Clear,
        Out::Gif => Kind::Reel(reel::Kind::Gif),
        Out::Webp => Kind::Reel(reel::Kind::Webp),
        Out::Apng => Kind::Reel(reel::Kind::Png),
        Out::M4a => Kind::Sound,
        Out::Wav => Kind::Wav,
    };
    let fps = match c.out {
        Out::Gif => 15,
        Out::Webp | Out::Apng => 20,
        _ => 60,
    };
    let cut = Cut {
        from: c.from,
        to: c.to,
        crop: c.crop,
        speed: c.speed,
        system: c.loud[0],
        mic: c.loud[1],
        scale: c.scale,
        kind,
        fps,
        most: (c.most > 0).then_some(c.most as u64 * 1_000_000),
    };
    let fonts = platform::fonts();
    let paper = (!o.paper.is_empty() && c.dress == Dress::Back).then(|| {
        let d = std::fs::read(&o.paper).ok()?;
        decode_png(&d).ok().or_else(|| platform::decode(Path::new(&o.paper)).ok())
    });
    let paper = paper.flatten().map(Paper::new);
    let whole = c.crop.map_or_else(|| film.tracks.iter().find(|t| t.size.1 > 0).map_or(0, |t| t.size.0 as i32), |r| r.w);
    let over = Arc::new(AtomicBool::new(false));
    let stop = over.clone();
    std::thread::spawn(move || {
        // "stop", or the one who asked is gone.
        let mut l = String::new();
        let _ = std::io::stdin().read_line(&mut l);
        stop.store(true, Ordering::Relaxed);
    });
    // Under its own name only once it is whole.
    let part = format!("{to}.part");
    let done = make::make(&mut film, &cut, &Lent, &|w, h| o.dress(whole, w, h, paper.as_ref(), &fonts), Path::new(&part), &mut |n, bytes| {
        say(&format!("at {n} {bytes}"));
        !over.load(Ordering::Relaxed)
    });
    match done {
        Ok(true) => {
            std::fs::rename(&part, to)?;
            say(&format!("done {to}"));
        }
        other => {
            let _ = std::fs::remove_file(&part);
            other?;
            say("gone");
        }
    }
    Ok(())
}
