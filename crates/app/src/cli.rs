//! Command line. Any command also works on an already running Jie.

use crate::app::Ask;
use jie_core::config::Job;
use std::path::PathBuf;

pub const HELP: &str = "\
截 Jie, a small screenshot tool

  jie                 run in the tray, or take a screenshot if already running
  jie shot            choose an area, draw on it, copy, save or pin
  jie screen          the whole screen
  jie scroll          long screenshot of a scrolling area
  jie ocr             read text and QR codes from an area
  jie pin [FILE...]   float pictures, or the clipboard, above other windows
  jie edit FILE       draw on a PNG file
  jie settings        open the settings
  jie solid           make click-through pins clickable again
  jie unpin           close all pins
  jie quit            stop the running Jie

  -o, --out FILE      write the picture to FILE (.png or .jpg, - for stdout)
  -d, --delay SECS    wait before capturing
  -h, --help          this text
  -V, --version       version
";

pub fn parse(args: &[String]) -> Result<Ask, String> {
    let mut a = Ask::default();
    let mut it = args.iter();
    let mut pinning = false;
    while let Some(s) = it.next() {
        match s.as_str() {
            "open" => a.open = true,
            "shot" => a.job = Some(Job::Shot),
            "screen" => a.job = Some(Job::Screen),
            "scroll" => a.job = Some(Job::Scroll),
            "ocr" => a.job = Some(Job::Ocr),
            "pin" => {
                a.job = Some(Job::PinClipboard);
                pinning = true;
            }
            "edit" => a.edit = true,
            "settings" => a.settings = true,
            "solid" => a.solid = true,
            "unpin" => a.unpin = true,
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
        return Err("edit needs a PNG file".into());
    }
    Ok(a)
}

/// Relative paths mean something only to the program they were given to.
pub fn absolute(mut args: Vec<String>) -> Vec<String> {
    let known = ["shot", "screen", "scroll", "ocr", "pin", "edit", "settings", "solid", "unpin", "quit"];
    let mut after_out = false;
    for a in &mut args {
        let is_file = after_out || !(a.starts_with('-') || known.contains(&a.as_str()) || a.parse::<u32>().is_ok());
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
    }
}
