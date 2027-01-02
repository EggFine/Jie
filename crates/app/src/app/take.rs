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
        vec![format!("{} {} {} {}", a.x, a.y, a.w, a.h), self.fps.to_string(), format!("-{flags}")]
    }

    fn from_args(area: &str, fps: &str, flags: &str) -> Spec {
        let n: Vec<i32> = area.split(' ').filter_map(|n| n.parse().ok()).collect();
        let a = if let [x, y, w, h] = n[..] { rect(x, y, w & !1, h & !1) } else { rect(0, 0, 0, 0) };
        let has = |c| flags.contains(c);
        Spec {
            area: (a.w > 0 && a.h > 0).then_some(a),
            fps: fps.parse().unwrap_or(30).clamp(1, 120),
            pointer: has('p'),
            system: has('s'),
            mic: has('m'),
            hevc: has('h'),
        }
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
        let mut o = std::io::stdout().lock();
        let _ = writeln!(o, "{s}");
        let _ = o.flush();
    };
    let mut go = || -> Result<()> {
        // Sound first: it takes longer to begin, and what comes too early is left out.
        let mut sounds = Vec::new();
        for (on, name, mic) in [(spec.system, "system", false), (spec.mic, "mic", true)] {
            if on {
                sounds.push((name, film::ear(mic)?, film::press()?));
            }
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
