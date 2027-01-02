//! Recording: pictures and sound come from the system, each in its own time, and go into one
//! file. Runs in a process of its own, told what to do line by line.

use crate::mp4::{Codec, Sample, Track, Writer};
use crate::{Result, flac};
use std::collections::VecDeque;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Ticks of the picture track in a second.
pub const TICKS: u32 = 90_000;
pub const RATE: u32 = 48_000;

/// What the system shows, and its encoder.
pub trait Eye {
    /// Wait for the next picture until a moment; false if everything looks as before.
    fn look(&mut self, until: Instant) -> Result<bool>;
    /// Encode what was seen last, to be shown at `at`. Encoders may hand out pictures later.
    fn keep(&mut self, at: u64, key: bool, out: &mut Vec<Kept>) -> Result<()>;
    /// What the encoder still has.
    fn rest(&mut self, out: &mut Vec<Kept>) -> Result<()>;
    /// Known once the first picture came out.
    fn track(&self) -> Option<Track>;
    /// The area has moved.
    fn follow(&mut self, _x: i32, _y: i32) {}
}

/// An encoded picture.
pub struct Kept {
    pub at: u64,
    pub key: bool,
    pub data: Vec<u8>,
}

/// Sound as it comes in: when the first of it was heard, then left and right in turns.
pub struct Heard {
    pub when: Instant,
    pub sound: Vec<i16>,
}

/// Encodes blocks of sound.
pub trait Press {
    /// Moments in a block.
    fn block(&self) -> usize;
    fn put(&mut self, block: &[i16], out: &mut Vec<Vec<u8>>) -> Result<()>;
    /// What the encoder still has.
    fn rest(&mut self, _: &mut Vec<Vec<u8>>) -> Result<()> {
        Ok(())
    }
    fn track(&self) -> Option<Track>;
    /// Blocks at the beginning that only warm the decoder up.
    fn early(&self) -> usize {
        0
    }
}

/// For systems without an encoder.
pub struct Lossless {
    n: u32,
}

impl Lossless {
    pub fn new() -> Lossless {
        Lossless { n: 0 }
    }
}

impl Default for Lossless {
    fn default() -> Lossless {
        Lossless::new()
    }
}

impl Press for Lossless {
    fn block(&self) -> usize {
        flac::BLOCK
    }

    fn put(&mut self, block: &[i16], out: &mut Vec<Vec<u8>>) -> Result<()> {
        out.push(flac::encode(block, RATE, self.n));
        self.n += 1;
        Ok(())
    }

    fn track(&self) -> Option<Track> {
        Some(Track { codec: Codec::Flac, setup: flac::setup(RATE), rate: RATE, size: (2, 0), name: "" })
    }
}

/// Time as the film counts it: without the pauses.
struct Clock {
    start: Instant,
    gaps: Vec<(Instant, Option<Instant>)>,
}

impl Clock {
    /// None before the start and in a pause.
    fn at(&self, t: Instant) -> Option<Duration> {
        let mut long = t.checked_duration_since(self.start)?;
        for (from, to) in &self.gaps {
            match to {
                _ if t < *from => {}
                Some(to) if t >= *to => long -= *to - *from,
                _ => return None,
            }
        }
        Some(long)
    }

    fn is_paused(&self) -> bool {
        self.gaps.last().is_some_and(|g| g.1.is_none())
    }

    /// How long the film is, also during a pause.
    fn long(&self, now: Instant) -> Duration {
        let t = match self.gaps.last() {
            Some((from, None)) => *from,
            _ => now,
        };
        self.at(t).or_else(|| t.checked_duration_since(self.start)).unwrap_or_default()
    }
}

/// A sound that is heard, by its name, and who writes it down.
pub type Sound = (&'static str, Option<Receiver<Heard>>, Box<dyn Press>);

/// Makes one unbroken line of the bits of sound that come in.
struct Line {
    name: &'static str,
    /// None for the one that holds all others together.
    from: Option<Receiver<Heard>>,
    press: Box<dyn Press>,
    /// Moments given to the encoder so far, and what waits to fill a block.
    done: u64,
    wait: Vec<i16>,
    blocks: u64,
    loud: i32,
}

const MOMENT: u64 = RATE as u64;

impl Line {
    fn end(&self) -> u64 {
        self.done + self.wait.len() as u64 / 2
    }

    fn take(&mut self, h: &Heard, clock: &Clock) {
        let Some(at) = clock.at(h.when) else { return };
        let at = (at.as_nanos() * MOMENT as u128 / 1_000_000_000) as u64;
        let mut s = &h.sound[..];
        let end = self.end();
        // A little early or late is only the clock; more is a gap.
        if at > end + MOMENT / 12 {
            self.wait.resize(self.wait.len() + (at - end) as usize * 2, 0);
        } else if at + MOMENT / 12 < end {
            s = s.get((end - at) as usize * 2..).unwrap_or_default();
        }
        self.loud = s.iter().map(|v| (*v as i32).abs()).fold(self.loud, i32::max);
        self.wait.extend_from_slice(s);
    }

    /// Where nothing came for a while there was silence.
    fn fill(&mut self, until: Duration) {
        let at = (until.as_nanos() * MOMENT as u128 / 1_000_000_000) as u64;
        if at > self.end() {
            self.wait.resize(self.wait.len() + (at - self.end()) as usize * 2, 0);
        }
    }

    /// Encode what is there, up to a moment.
    fn press(&mut self, track: usize, last: bool, until: u64, out: &mut Vec<Sample>) -> Result<()> {
        let n = self.press.block() * 2;
        if last && !self.wait.is_empty() {
            self.wait.resize(self.wait.len().next_multiple_of(n), 0);
        }
        let most = if last { usize::MAX } else { until.saturating_sub(self.done) as usize * 2 };
        let full = self.wait.len().min(most) / n * n;
        let mut parts = Vec::new();
        for b in self.wait[..full].chunks(n) {
            self.press.put(b, &mut parts)?;
        }
        if last {
            self.press.rest(&mut parts)?;
        }
        self.wait.drain(..full);
        self.done += full as u64 / 2;
        for data in parts {
            let k = self.blocks;
            self.blocks += 1;
            if let Some(k) = k.checked_sub(self.press.early() as u64) {
                out.push(Sample { track, at: k * n as u64 / 2, key: true, data });
            }
        }
        Ok(())
    }
}

/// Two loud ones together stay within bounds without cracking.
pub fn soft(sum: i32) -> i16 {
    let (a, room) = (sum.abs(), i16::MAX as i32 - 24_000);
    let soft = if a <= 24_000 { a } else { 24_000 + (a - 24_000) * room / (a - 24_000 + room) };
    (soft * sum.signum()) as i16
}

/// Add up what the other lines have by now; how far that goes.
fn mix(all: &mut [Line]) -> u64 {
    let end = all.iter().filter(|l| l.from.is_some()).map(Line::end).min().unwrap_or(0);
    let (one, rest): (Vec<&mut Line>, Vec<&mut Line>) = all.iter_mut().partition(|l| l.from.is_none());
    for m in one {
        let from = m.end();
        m.wait.extend((from * 2..end * 2).map(|i| {
            let sum: i32 = rest.iter().map(|l| l.wait[(i - l.done * 2) as usize] as i32).sum();
            soft(sum)
        }));
    }
    end
}

/// Where everything goes.
enum Into {
    File(PathBuf),
    /// Only the last while is kept, in memory, until somebody asks for it.
    Last(Duration),
}

pub struct Plan {
    pub file: PathBuf,
    /// Keep only the last seconds of this and write them when told to.
    pub last: Option<u32>,
    pub fps: u32,
}

/// What the other process is told.
pub type Tell<'a> = &'a mut dyn FnMut(&str);

pub fn run(plan: &Plan, mut eye: Option<Box<dyn Eye>>, sounds: Vec<Sound>, orders: &Receiver<String>, tell: Tell) -> Result<()> {
    let mut lines: Vec<Line> =
        sounds.into_iter().map(|(name, from, press)| Line { name, from, press, done: 0, wait: Vec::new(), blocks: 0, loud: 0 }).collect();
    let into = plan.last.map_or_else(|| Into::File(plan.file.clone()), |s| Into::Last(Duration::from_secs(s as u64)));
    // Set by the first picture, so that the film does not begin with nothing.
    let mut clock = Clock { start: Instant::now(), gaps: Vec::new() };
    let first = eye.is_some() as usize;
    let mut out: Vec<Sample> = Vec::new();
    let mut ring: VecDeque<Sample> = VecDeque::new();
    let mut file: Option<Writer<File>> = None;
    let (mut bytes, mut told) = (0u64, Instant::now());
    let step = Duration::from_secs(1) / plan.fps.max(1);
    let (mut next, mut last, mut began, mut whole) = (Instant::now(), None::<u64>, false, true);
    let (mut ended, mut heard) = (None, Vec::new());
    tell("on");
    loop {
        match orders.try_recv() {
            Ok(o) => {
                let mut w = o.split_whitespace();
                match w.next().unwrap_or("") {
                    "pause" if !clock.is_paused() => clock.gaps.push((Instant::now(), None)),
                    "go" => {
                        if let Some(g) = clock.gaps.last_mut().filter(|g| g.1.is_none()) {
                            g.1 = Some(Instant::now());
                            whole = true;
                        }
                    }
                    "to" => {
                        let mut n = || w.next().and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                        let (x, y) = (n(), n());
                        if let Some(e) = &mut eye {
                            e.follow(x, y);
                        }
                    }
                    "save" => {
                        let s = w.next().and_then(|v| v.parse().ok()).unwrap_or(30);
                        let to = PathBuf::from(w.collect::<Vec<_>>().join(" "));
                        let tracks = tracks(&eye, &lines);
                        match tracks.ok_or("nothing yet".into()).and_then(|t| save(&ring, t, &to, s)) {
                            Ok(()) => tell(&format!("saved {}", to.display())),
                            Err(e) => tell(&format!("no {e}")),
                        }
                    }
                    "stop" => ended = Some(true),
                    "drop" => ended = Some(false),
                    _ => {}
                }
                if ended.is_none() {
                    continue;
                }
            }
            // The one who gave the orders is gone: keep what there is.
            Err(TryRecvError::Disconnected) => ended = Some(true),
            Err(TryRecvError::Empty) => {}
        }
        let end = ended.is_some();
        let now = Instant::now();
        if let Some(e) = &mut eye {
            let changed = e.look(next)?;
            let now = Instant::now();
            if !began {
                clock.start = now;
                began = true;
            }
            if let Some(t) = clock.at(now).or_else(|| end.then(|| clock.long(now))) {
                let at = (t.as_nanos() * TICKS as u128 / 1_000_000_000) as u64;
                // Now and then a picture goes in even when nothing moves, and one at the end
                // so that the film is as long as it took.
                // What is kept for later may be cut anywhere, so it can be entered often.
                if plan.last.is_some() && last.is_some_and(|l| at / (2 * TICKS as u64) != l / (2 * TICKS as u64)) {
                    whole = true;
                }
                let due = last.is_none_or(|l| at > l + TICKS as u64);
                if (changed || whole || due || end) && last.is_none_or(|l| at > l) {
                    let mut kept = Vec::new();
                    e.keep(at, whole, &mut kept)?;
                    whole = false;
                    last = Some(at);
                    out.extend(kept.into_iter().map(|k| Sample { track: 0, at: k.at, key: k.key, data: k.data }));
                }
            }
            if end {
                let mut kept = Vec::new();
                e.rest(&mut kept)?;
                out.extend(kept.into_iter().map(|k| Sample { track: 0, at: k.at, key: k.key, data: k.data }));
            }
        } else {
            began = true;
            std::thread::sleep(next.saturating_duration_since(now));
        }
        next += step;
        if next < Instant::now() {
            next = Instant::now() + step;
        }
        let now = Instant::now();
        let long = clock.long(now);
        for l in lines.iter_mut() {
            let Some(from) = &l.from else { continue };
            while let Ok(h) = from.try_recv() {
                heard.push(h);
            }
            heard.drain(..).for_each(|h| l.take(&h, &clock));
            let late = if end { Duration::ZERO } else { Duration::from_millis(400) };
            l.fill(long.saturating_sub(late));
        }
        let until = mix(&mut lines);
        for (i, l) in lines.iter_mut().enumerate() {
            l.press(first + i, end, until, &mut out)?;
        }
        bytes += out.iter().map(|s| s.data.len() as u64).sum::<u64>();
        match &into {
            Into::File(p) => {
                if file.is_none()
                    && let Some(t) = tracks(&eye, &lines)
                {
                    file = Some(Writer::new(File::create(p)?, t, p.extension().is_some_and(|e| e == "mov"))?);
                }
                if let Some(f) = &mut file {
                    // Both kinds side by side, in the order of time.
                    for s in out.drain(..) {
                        f.push(s)?;
                    }
                }
            }
            Into::Last(keep) => {
                ring.extend(out.drain(..));
                let old = |s: &Sample| {
                    let rate = if s.track < first { TICKS } else { RATE } as u64;
                    Duration::from_millis(s.at * 1000 / rate) + *keep + Duration::from_secs(4) < long
                };
                while ring.front().is_some_and(old) {
                    bytes -= ring.pop_front().map_or(0, |s| s.data.len() as u64);
                }
            }
        }
        if let Some(good) = ended {
            if let Some(f) = file {
                f.finish()?;
            }
            if good && plan.last.is_none() {
                tell(&format!("done {}", plan.file.display()));
            } else {
                let _ = std::fs::remove_file(&plan.file);
                tell("gone");
            }
            return Ok(());
        }
        if now.duration_since(told) > Duration::from_millis(100) {
            told = now;
            let loud: String =
                lines.iter_mut().filter(|l| l.from.is_some()).map(|l| format!(" {}={}", l.name, std::mem::take(&mut l.loud) / 328)).collect();
            tell(&format!("at {} {bytes}{loud}", long.as_millis()));
        }
    }
}

fn tracks(eye: &Option<Box<dyn Eye>>, lines: &[Line]) -> Option<Vec<Track>> {
    let mut all = Vec::new();
    if let Some(e) = eye {
        all.push(e.track()?);
    }
    for l in lines {
        all.push(Track { name: l.name, ..l.press.track()? });
    }
    Some(all)
}

/// The last seconds, beginning at a picture that needs no other.
fn save(ring: &VecDeque<Sample>, tracks: Vec<Track>, to: &Path, seconds: u64) -> Result<()> {
    let film = !matches!(tracks[0].codec, Codec::Aac | Codec::Flac | Codec::Pcm);
    let rate = |t: usize| tracks[t].rate as u64;
    let end = ring.iter().map(|s| s.at * 1000 / rate(s.track)).max().ok_or("nothing yet")?;
    let from = end.saturating_sub(seconds * 1000);
    let from = if film {
        let keys = || ring.iter().filter(|s| s.track == 0 && s.key).map(|s| s.at * 1000 / rate(0));
        keys().filter(|t| *t <= from).max().or_else(|| keys().min()).ok_or("nothing yet")?
    } else {
        from
    };
    let mut w = Writer::new(File::create(to)?, tracks.clone(), to.extension().is_some_and(|e| e == "mov"))?;
    for s in ring.iter().filter(|s| s.at * 1000 / rate(s.track) >= from) {
        // Times begin anew; sound stays in step to a fraction of a block.
        let at = s.at - from * rate(s.track) / 1000;
        w.push(Sample { at, ..s.clone() })?;
    }
    w.finish()?;
    Ok(())
}
