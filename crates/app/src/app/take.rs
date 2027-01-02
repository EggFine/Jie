//! The process that records, and how the other one talks to it: both by lines of text.

use crate::platform::{Result, Spec, film};
use jie_core::geom::rect;
use jie_film::take::{self, Plan};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc::channel;

impl Spec {
    pub fn to_args(&self) -> Vec<String> {
        let a = self.area.unwrap_or_default();
        let flags: String =
            [(self.pointer, 'p'), (self.system, 's'), (self.mic, 'm'), (self.hevc, 'h')].iter().filter(|f| f.0).map(|f| f.1).collect();
        let out: String = self.without.iter().map(|w| format!(",{w}")).collect();
        vec![format!("{} {} {} {}", a.x, a.y, a.w, a.h), self.fps.to_string(), format!("-{flags}{out}")]
    }

    fn from_args(area: &str, fps: &str, flags: &str) -> Spec {
        let n: Vec<i32> = area.split(' ').filter_map(|n| n.parse().ok()).collect();
        let a = if let [x, y, w, h] = n[..] { rect(x, y, w & !1, h & !1) } else { rect(0, 0, 0, 0) };
        let mut parts = flags.split(',');
        let flags = parts.next().unwrap_or("");
        let has = |c| flags.contains(c);
        Spec {
            area: (a.w > 0 && a.h > 0).then_some(a),
            fps: fps.parse().unwrap_or(30).clamp(1, 120),
            pointer: has('p'),
            system: has('s'),
            mic: has('m'),
            hevc: has('h'),
            without: parts.filter_map(|w| w.parse().ok()).collect(),
        }
    }
}

/// Beeps twice a second, for machines without sound. Two of these beep together.
#[cfg(debug_assertions)]
fn tone() -> std::sync::mpsc::Receiver<take::Heard> {
    use std::time::{Duration, Instant};
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let start = *START.get_or_init(Instant::now);
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for n in (0u64..).step_by(480) {
            let when = start + Duration::from_micros(n * 1_000_000 / 48_000);
            std::thread::sleep((when + Duration::from_millis(10)).saturating_duration_since(Instant::now()));
            let at = |i: u64| if (n + i) % 24_000 < 1_440 { ((i as f32 * 0.1309).sin() * 12_000.0) as i16 } else { 0 };
            if tx.send(take::Heard { when, sound: (0..480).flat_map(|i| [at(i); 2]).collect() }).is_err() {
                return;
            }
        }
    });
    rx
}

/// Sound goes in as it is where the system has no encoder at hand; once there is time, it
/// gets the form that every player knows.
fn finish(f: &std::path::Path) {
    let part = f.with_extension("part");
    let go = || -> Result<bool> {
        let mut film = jie_film::read::Film::open(std::fs::File::open(f)?)?;
        jie_film::make::known_sound(&mut film, &crate::platform::Lent, &part)
    };
    match go() {
        Ok(true) => drop(std::fs::rename(&part, f)),
        // What was recorded stays as it is.
        _ => drop(std::fs::remove_file(&part)),
    }
}

/// `take AREA FPS FLAGS FILE [LAST-SECONDS]`
pub fn serve(words: &[&str]) -> Result<()> {
    let [area, fps, flags, file, last @ ..] = words else { return Err("nothing to record".into()) };
    let spec = Spec::from_args(area, fps, flags);
    let plan = Plan { file: PathBuf::from(file), last: last.first().and_then(|s| s.parse().ok()), fps: spec.fps };
    let (tx, orders) = channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(|l| l.ok()) {
            if tx.send(l).is_err() {
                return;
            }
        }
    });
    let mut tell = |s: &str| {
        if let Some(("done" | "saved", f)) = s.split_once(' ') {
            finish(std::path::Path::new(f));
        }
        let mut o = std::io::stdout().lock();
        let _ = writeln!(o, "{s}");
        let _ = o.flush();
    };
    let mut go = || -> Result<()> {
        // Sound first: it takes longer to begin, and what comes too early is left out.
        let mut sounds = Vec::new();
        for (on, name, mic) in [(spec.system, "system", false), (spec.mic, "mic", true)] {
            if !on {
                continue;
            }
            match film::ear(mic) {
                Ok(e) => sounds.push((name, Some(e), film::press()?)),
                // Without a loudspeaker there is nothing to hear: the picture is worth having.
                Err(e) if !mic && (spec.area.is_some() || spec.mic) => tell(&format!("note {e}")),
                Err(e) => return Err(e),
            }
        }
        if sounds.len() == 2 {
            // Most players know only the first: that one has both. The others are for cutting.
            sounds.insert(0, ("mix", None, film::press()?));
        }
        #[cfg(debug_assertions)]
        if std::env::var_os("JIE_TONE").is_some() {
            let whole = Box::new(take::Lossless::new());
            sounds = vec![("system", Some(tone()), film::press()?), ("mic", Some(tone()), whole)];
        }
        let eye = spec.area.map(|r| film::eye(&spec, r)).transpose()?;
        if eye.is_none() && sounds.is_empty() {
            return Err("nothing to record".into());
        }
        take::run(&plan, eye, sounds, &orders, &mut tell)
    };
    let done = go();
    if let Err(e) = done {
        tell(&format!("no {}", e.to_string().replace('\n', " ")));
        std::process::exit(1);
    }
    Ok(())
}

/// `hands`: says in lines what mouse and keyboard do, for rings and names of keys.
pub fn watch_hands() -> Result<()> {
    use jie_core::config::Hotkey;
    use jie_core::film::press_name;
    use jie_core::input::{Key, Mods};
    use std::time::{Duration, Instant};
    let mut eyes = match film::hands() {
        Ok(h) => h,
        Err(e) => {
            println!("blind {e}");
            return Ok(());
        }
    };
    // Ends with whoever listens.
    std::thread::spawn(|| {
        let mut l = String::new();
        while std::io::stdin().read_line(&mut l).is_ok_and(|n| n > 0) {}
        std::process::exit(0);
    });
    let mut out = std::io::stdout().lock();
    let mut old = eyes.look();
    let (mut typed, mut since) = (String::new(), Instant::now());
    loop {
        std::thread::sleep(Duration::from_millis(12));
        let now = eyes.look();
        let (was, is) = (old.main || old.other, now.main || now.other);
        let at = now.at.map_or(String::new(), |p| format!(" {} {}", p.x, p.y));
        if is && !was {
            writeln!(out, "{} {at}", if now.other { "down-other" } else { "down" })?;
        } else if was && !is {
            writeln!(out, "up {at}")?;
        } else if is && now.at != old.at {
            writeln!(out, "at-hand {at}")?;
        }
        for k in now.keys.iter().filter(|k| !old.keys.contains(k)) {
            let plain = !now.mods.ctrl && !now.mods.alt && !now.meta;
            let letter = match k {
                Key::Char(c) if plain => Some(if now.mods.shift { c.to_ascii_uppercase() } else { *c }),
                Key::Space if plain => Some(' '),
                _ => None,
            };
            let text = match letter {
                // What somebody types is shown only when it is surely no password.
                Some(_) if eyes.secret() != Some(false) => continue,
                Some(c) => {
                    if since.elapsed() > Duration::from_millis(1200) {
                        typed.clear();
                    }
                    typed.push(c);
                    if typed.chars().count() > 24 {
                        typed.remove(0);
                    }
                    typed.trim_start().to_string()
                }
                None => {
                    typed.clear();
                    press_name(&Hotkey {
                        mods: if plain { Mods { shift: now.mods.shift, ..Mods::default() } } else { now.mods },
                        meta: now.meta,
                        key: *k,
                    })
                }
            };
            since = Instant::now();
            if !text.is_empty() {
                writeln!(out, "key {text}")?;
            }
        }
        out.flush()?;
        old = now;
    }
}
