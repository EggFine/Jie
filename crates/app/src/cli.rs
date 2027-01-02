//! Command line. Any command also works on an already running Jie.

use crate::app::Ask;
use jie_core::config::{JOBS, Job};
use std::path::PathBuf;

pub const HELP: &str = "\
截 Jie, a small screenshot tool

  jie                 run in the tray, or take a screenshot if already running
  jie shot            choose an area, draw on it, copy, save or pin
  jie window          choose among windows only
  jie last            the same area as last time
  jie screen          the whole screen
  jie scroll          long screenshot of a scrolling area
  jie record          record an area; once more to finish
  jie replay          keep the last seconds from now on; once more to save them
  jie forget          no longer keep the last seconds
  jie ocr [FILE...]   read text, QR and bar codes from an area, or from pictures
  jie translate [FILE...]
                      put an area, or pictures, into another language in place
  jie pin [FILE...]   float pictures, or the clipboard, above other windows
  jie edit FILE       draw on a picture, or cut a recording
  jie history         what you captured before
  jie settings        open the settings
  jie solid           make click-through pins clickable again
  jie unpin           close all pins
  jie quit            stop the running Jie

  -o, --out FILE      write the picture to FILE (png, jpg, webp, tiff, pdf; - for stdout)
  -d, --delay SECS    wait before capturing
  -h, --help          this text
  -V, --version       version
";

pub fn parse(args: &[String]) -> Result<Ask, String> {
    let mut a = Ask::default();
    if let [one] = args
        && let Some(words) = one.strip_prefix("jie:")
    {
        return address(words);
    }
    let mut it = args.iter();
    let mut pinning = false;
    while let Some(s) = it.next() {
        match s.as_str() {
            "open" => a.open = true,
            "shot" => a.job = Some(Job::Shot),
            "screen" => a.job = Some(Job::Screen),
            "scroll" => a.job = Some(Job::Scroll),
            "window" => a.job = Some(Job::Window),
            "last" => a.job = Some(Job::Last),
            "record" => a.job = Some(Job::Record),
            "replay" => a.job = Some(Job::Replay),
            // For the tray's menu.
            "later" => (a.job, a.later) = (Some(Job::Shot), true),
            "choose" => a.choose = true,
            "history" => a.job = Some(Job::History),
            "ocr" => {
                a.job = Some(Job::Ocr);
                pinning = true;
            }
            "translate" => {
                a.job = Some(Job::Translate);
                pinning = true;
            }
            "pin" => {
                a.job = Some(Job::PinClipboard);
                pinning = true;
            }
            "edit" => a.edit = true,
            "settings" => a.settings = true,
            "solid" => a.solid = true,
            "unpin" => a.unpin = true,
            "forget" => a.forget = true,
            "quit" => a.quit = true,
            "-o" | "--out" => a.out = Some(it.next().ok_or("--out needs a file name")?.into()),
            "-d" | "--delay" => {
                let n = it.next().and_then(|n| n.parse().ok()).filter(|n| *n <= 600);
                a.delay = n.ok_or("--delay needs a number of seconds, up to 600")?;
            }
            f if (pinning || a.edit) && !f.starts_with("--") => a.files.push(PathBuf::from(f)),
            f => return Err(format!("unknown argument: {f}")),
        }
    }
    if a.edit && a.files.is_empty() {
        return Err("edit needs a picture file".into());
    }
    Ok(a)
}

/// `jie://shot?delay=3`, from a web page or another program. Nothing in it can name a
/// file or end the program: anybody can write an address.
fn address(words: &str) -> Result<Ask, String> {
    let (what, more) = words.trim_start_matches('/').split_once('?').unwrap_or((words.trim_start_matches('/'), ""));
    let what = what.trim_end_matches('/');
    let mut a = Ask { settings: what == "settings", ..Ask::default() };
    if !a.settings {
        a.job = JOBS.into_iter().find(|j| j.word() == what);
        if a.job.is_none() {
            return Err(format!("no such address: jie://{what}"));
        }
    }
    for (k, v) in more.split('&').filter_map(|p| p.split_once('=')) {
        if k == "delay" {
            a.delay = v.parse::<u32>().unwrap_or(0).min(600);
        }
    }
    Ok(a)
}

/// Relative paths mean something only to the program they were given to.
pub fn absolute(mut args: Vec<String>) -> Vec<String> {
    let known = [
        "open",
        "shot",
        "window",
        "last",
        "screen",
        "scroll",
        "record",
        "replay",
        "forget",
        "ocr",
        "translate",
        "pin",
        "edit",
        "history",
        "settings",
        "solid",
        "unpin",
        "quit",
    ];
    let mut after_out = false;
    for a in &mut args {
        let is_file = after_out || !(a.starts_with('-') || a.starts_with("jie:") || known.contains(&a.as_str()) || a.parse::<u32>().is_ok());
        after_out = a == "-o" || a == "--out";
        if is_file
            && a != "-"
            && let Ok(p) = std::path::absolute(&*a)
        {
            *a = p.display().to_string();
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Result<Ask, String> {
        parse(&s.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn commands() {
        assert_eq!(p("shot -d 3 -o a.png").unwrap(), Ask { job: Some(Job::Shot), delay: 3, out: Some("a.png".into()), ..Ask::default() });
        assert_eq!(p("pin a.png b.png").unwrap().files.len(), 2);
        assert!(p("edit").is_err());
        assert!(p("shot --delay x").is_err());
        assert!(p("frobnicate").is_err());
        assert_eq!(p("").unwrap(), Ask::default());
        assert_eq!(p("ocr a.png").unwrap(), Ask { files: vec!["a.png".into()], ..Ask::job(Job::Ocr) });
        assert_eq!(p("jie://shot?delay=5&out=/etc/x").unwrap(), Ask { delay: 5, ..Ask::job(Job::Shot) });
        assert_eq!(p("jie://history/").unwrap(), Ask::job(Job::History));
        assert!(p("jie://quit").is_err() && p("jie://pin/etc/passwd").is_err());
    }
}
