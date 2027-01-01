//! Shared by X11 and Wayland: fonts, dialogs, text recognition, start-up.

use super::Result;
use crate::store::home;
use jie_core::codec::{Effort, encode_png};
use jie_core::geom::{Rect, rect};
use jie_core::image::Image;
use jie_core::input::Key;
use jie_core::text::Fonts;
use jie_core::ui::tr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Map a file into memory for good; pages load only when glyphs are used.
fn map_file(path: &str) -> Option<&'static [u8]> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len() as usize;
    unsafe {
        let p = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0);
        (p != libc::MAP_FAILED).then(|| std::slice::from_raw_parts(p as *const u8, len))
    }
}

/// Ask fontconfig once for text, CJK and emoji; fall back to usual places.
pub fn fonts() -> Fonts {
    let mut found: Vec<(String, u32)> = Vec::new();
    let add = |found: &mut Vec<(String, u32)>, file: &str, index: u32| {
        if !file.is_empty() && !found.iter().any(|f| f.0 == file && f.1 == index) {
            found.push((file.to_string(), index));
        }
    };
    let children: Vec<_> = ["sans-serif", "sans-serif:lang=zh-cn", "sans-serif:lang=ja", "sans-serif:lang=ko", "emoji"]
        .iter()
        .filter_map(|q| Command::new("fc-match").args(["-f", "%{file}\n%{index}", q]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok())
        .collect();
    for c in children {
        if let Ok(o) = c.wait_with_output()
            && let Ok(s) = String::from_utf8(o.stdout)
            && let Some((f, i)) = s.split_once('\n')
        {
            // High bits of the index select a named instance of a variable font.
            add(&mut found, f, i.trim().parse::<u32>().unwrap_or(0) & 0xFFFF);
        }
    }
    if found.is_empty() {
        for (f, i) in [
            ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 0),
            ("/usr/share/fonts/TTF/DejaVuSans.ttf", 0),
            ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 2),
            ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 2),
            ("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", 2),
        ] {
            if Path::new(f).exists() {
                add(&mut found, f, i);
            }
        }
    }
    Fonts::new(found.iter().filter_map(|(f, i)| Some((map_file(f)?, *i))))
}

pub fn pictures() -> Option<PathBuf> {
    let cfg = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from);
    let text = std::fs::read_to_string(cfg.join("user-dirs.dirs")).ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix("XDG_PICTURES_DIR="))?.trim_matches('"');
    Some(match line.strip_prefix("$HOME/") {
        Some(rest) => home().join(rest),
        None => PathBuf::from(line),
    })
}

pub fn is_dark() -> bool {
    if let Ok(t) = std::env::var("GTK_THEME") {
        return t.to_lowercase().contains("dark");
    }
    let out = Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "color-scheme"]).stderr(Stdio::null()).output();
    out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("dark"))
}

pub fn open_link(url: &str) {
    let _ = Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// Try the desktop's own file dialogs in turn.
pub fn ask_path(now: &Path, folder: bool) -> Option<PathBuf> {
    let now = now.display().to_string();
    let title = if folder { tr("选择文件夹", "Choose a folder") } else { tr("保存截图", "Save screenshot") };
    let z: Vec<String> = if folder {
        vec!["--file-selection".into(), "--directory".into(), format!("--filename={now}/"), format!("--title={title}")]
    } else {
        vec!["--file-selection".into(), "--save".into(), "--confirm-overwrite".into(), format!("--filename={now}"), format!("--title={title}")]
    };
    let k: Vec<String> =
        vec![if folder { "--getexistingdirectory" } else { "--getsavefilename" }.into(), now.clone(), "--title".into(), title.into()];
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.contains("KDE"));
    let order = if kde { [("kdialog", &k), ("zenity", &z)] } else { [("zenity", &z), ("kdialog", &k)] };
    for (prog, args) in order {
        if let Ok(o) = Command::new(prog).args(args).stderr(Stdio::null()).output() {
            let s = String::from_utf8_lossy(&o.stdout).trim_end_matches('\n').to_string();
            return (o.status.success() && !s.is_empty()).then(|| PathBuf::from(s));
        }
    }
    // No dialog program: keep the suggested place rather than lose the picture.
    (!folder).then(|| PathBuf::from(now))
}

pub fn autostart(on: bool) -> Result<()> {
    let cfg = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from);
    let file = cfg.join("autostart/jie.desktop");
    if !on {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(file.parent().unwrap())?;
    let exe = std::env::current_exe()?.display().to_string().replace('"', "\\\"");
    std::fs::write(&file, format!("[Desktop Entry]\nType=Application\nName=Jie\nName[zh_CN]=截\nExec=\"{exe}\"\nX-GNOME-Autostart-enabled=true\n"))?;
    Ok(())
}

/// Linux has no recognition of its own: use Tesseract when it is there.
pub fn read_text(img: &Image) -> Result<Vec<(Rect, String)>> {
    // Screen text is small for Tesseract; enlarging helps it a lot.
    let k = if img.h < 1600 { 2 } else { 1 };
    let png = encode_png(&img.resized(img.w * k, img.h * k), Effort::Instant)?;
    let missing = || -> Box<dyn std::error::Error + Send + Sync> {
        tr("识别文字要先装 tesseract，二维码不用装", "Install tesseract to read text; QR codes work without it").into()
    };
    let langs = Command::new("tesseract").arg("--list-langs").stderr(Stdio::null()).output().map_err(|_| missing())?;
    let have = String::from_utf8_lossy(&langs.stdout).into_owned();
    let want: Vec<&str> = ["chi_sim", "eng", "jpn", "chi_tra"].into_iter().filter(|l| have.lines().any(|h| h == *l)).take(2).collect();
    let lang = if want.is_empty() { "eng".into() } else { want.join("+") };
    let mut p = Command::new("tesseract")
        .args(["-", "-", "-l", &lang, "--psm", "3", "tsv"])
        .env("OMP_THREAD_LIMIT", "2")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| missing())?;
    p.stdin.take().ok_or("no stdin")?.write_all(&png)?;
    let out = p.wait_with_output()?;
    Ok(parse_tsv(&String::from_utf8_lossy(&out.stdout), k))
}

fn parse_tsv(tsv: &str, k: i32) -> Vec<(Rect, String)> {
    let mut lines: Vec<((i32, i32, i32), Rect, String)> = Vec::new();
    for row in tsv.lines().skip(1) {
        let c: Vec<&str> = row.split('\t').collect();
        if c.len() < 12 || c[0] != "5" || c[11].trim().is_empty() {
            continue;
        }
        let n = |i: usize| c[i].parse::<i32>().unwrap_or(0);
        if c[10].parse::<f32>().unwrap_or(0.0) < 30.0 {
            continue;
        }
        let key = (n(2), n(3), n(4));
        let r = rect(n(6) / k, n(7) / k, n(8) / k, n(9) / k);
        match lines.last_mut() {
            Some((k0, b, t)) if *k0 == key => {
                *b = b.union(&r);
                super::glue(t, c[11].trim());
            }
            _ => lines.push((key, r, c[11].trim().to_string())),
        }
    }
    // Words of one visual row can come as separate blocks: put them together again.
    lines.sort_by_key(|l| l.1.center().y);
    let mut rows: Vec<Vec<(Rect, String)>> = Vec::new();
    for (_, r, t) in lines {
        match rows.last_mut() {
            Some(row) if (row[0].0.center().y - r.center().y).abs() < row[0].0.h.min(r.h) / 2 => row.push((r, t)),
            _ => rows.push(vec![(r, t)]),
        }
    }
    let mut out: Vec<(Rect, String)> = Vec::new();
    for mut row in rows {
        row.sort_by_key(|l| l.0.x);
        let first = out.len();
        for (r, t) in row {
            match out.get_mut(first..).and_then(|o| o.last_mut()) {
                Some((b, s)) if r.x - b.right() < r.h * 2 => {
                    *b = b.union(&r);
                    s.push(' ');
                    s.push_str(&t);
                }
                _ => out.push((r, t)),
            }
        }
    }
    // Icons and lines read as stray dashes.
    out.retain(|l| l.1.chars().any(char::is_alphanumeric));
    out
}

/// One Jie per session: the socket of the running one, if any.
pub fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir());
    let who = unsafe { libc::getuid() };
    let seat = std::env::var("WAYLAND_DISPLAY").or_else(|_| std::env::var("DISPLAY")).unwrap_or_default().replace(['/', ':'], "-");
    dir.unwrap_or_else(std::env::temp_dir).join(format!("jie-{who}{seat}.sock"))
}

/// A key from the symbol on it, and the Latin letter it has on some layout.
pub fn key_from_syms(now: u32, latin: Option<u32>) -> Key {
    match now {
        0xFF1B => Key::Esc,
        0xFF0D | 0xFF8D => Key::Enter,
        0xFF09 | 0xFE20 => Key::Tab,
        0xFF08 => Key::Back,
        0xFFFF | 0xFF9F => Key::Delete,
        0xFF51 | 0xFF96 => Key::Left,
        0xFF52 | 0xFF97 => Key::Up,
        0xFF53 | 0xFF98 => Key::Right,
        0xFF54 | 0xFF99 => Key::Down,
        0xFF50 | 0xFF95 => Key::Home,
        0xFF57 | 0xFF9C => Key::End,
        0xFF55 | 0xFF9A => Key::PageUp,
        0xFF56 | 0xFF9B => Key::PageDown,
        0xFF61 => Key::Print,
        0xFFE1 | 0xFFE2 => Key::Shift,
        0x20 => Key::Space,
        0xFFBE..=0xFFD5 => Key::F((now - 0xFFBE + 1) as u8),
        _ => latin.and_then(char::from_u32).map_or(Key::Other, |c| Key::Char(c.to_ascii_lowercase())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tesseract_rows_become_lines() {
        let head = "level\tpage\tblock\tpar\tline\tword\tleft\ttop\twidth\theight\tconf\ttext\n";
        let row = |b: i32, w: i32, x: i32, y: i32, t: &str| format!("5\t1\t{b}\t1\t1\t{w}\t{x}\t{y}\t40\t20\t90\t{t}\n");
        let tsv = [head.to_string(), row(1, 1, 0, 0, "你"), row(1, 2, 44, 0, "好"), row(1, 3, 88, 0, "ok"), row(2, 1, 0, 50, "next")].concat();
        let l = parse_tsv(&tsv, 2);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].1, "你好 ok");
        assert_eq!(l[0].0, rect(0, 0, 64, 10));
    }
}

// ---- event loop parts both backends use ------------------------------------------

use super::Event;
use crate::app::{App, Ask};
use std::collections::VecDeque;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, Instant};

pub struct Hub {
    wake: (OwnedFd, OwnedFd),
    listener: Option<UnixListener>,
    timers: Vec<(Instant, u32)>,
    pub queue: VecDeque<Event>,
    pub quit: bool,
    /// Told to end from outside.
    pub ended: bool,
}

static BYE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// Asked to end from outside: leave the loop in an orderly way, so that what was copied
/// stays on the clipboard.
extern "C" fn bye(_: libc::c_int) {
    unsafe { libc::write(BYE.load(std::sync::atomic::Ordering::Relaxed), b"q".as_ptr().cast(), 1) };
}

impl Hub {
    pub fn new(listen: bool) -> Hub {
        let mut p = [0; 2];
        unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
        BYE.store(p[1], std::sync::atomic::Ordering::Relaxed);
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            unsafe { libc::signal(s, bye as *const () as libc::sighandler_t) };
        }
        let wake = unsafe { (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) };
        let listener = listen.then(|| {
            let path = socket_path();
            // Nobody answered on it, or we would not be here.
            let _ = std::fs::remove_file(&path);
            UnixListener::bind(path).ok().inspect(|l| {
                let _ = l.set_nonblocking(true);
            })
        });
        Hub { wake, listener: listener.flatten(), timers: Vec::new(), queue: VecDeque::new(), quit: false, ended: false }
    }

    /// No more commands from here on, and a signal ends the program at once.
    pub fn retire(&mut self) {
        if self.listener.take().is_some() {
            let _ = std::fs::remove_file(socket_path());
        }
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            unsafe { libc::signal(s, libc::SIG_DFL) };
        }
    }

    pub fn after(&mut self, ms: u32, token: u32) {
        self.timers.retain(|t| t.1 != token);
        self.timers.push((Instant::now() + Duration::from_millis(ms as u64), token));
    }

    pub fn waker(&self) -> Box<dyn Fn() + Send> {
        let fd = self.wake.1.as_raw_fd();
        Box::new(move || unsafe {
            libc::write(fd, b"!".as_ptr().cast(), 1);
        })
    }

    /// Sleep until the display, a command, a worker or a timer needs attention.
    /// Returns which of `fds` became readable.
    pub fn wait(&mut self, fds: &[RawFd]) -> Vec<bool> {
        let now = Instant::now();
        let ms = self.timers.iter().map(|t| t.0.saturating_duration_since(now).as_micros().div_ceil(1000) as i32).min().unwrap_or(-1);
        let ms = if self.queue.is_empty() { ms } else { 0 };
        let mut p: Vec<libc::pollfd> = fds.iter().map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
        p.push(libc::pollfd { fd: self.wake.0.as_raw_fd(), events: libc::POLLIN, revents: 0 });
        p.push(libc::pollfd { fd: self.listener.as_ref().map_or(-1, |l| l.as_raw_fd()), events: libc::POLLIN, revents: 0 });
        unsafe { libc::poll(p.as_mut_ptr(), p.len() as libc::nfds_t, ms) };
        let n = fds.len();
        if p[n].revents != 0 {
            let mut b = [0u8; 64];
            let got = unsafe { libc::read(p[n].fd, b.as_mut_ptr().cast(), b.len()) }.max(0) as usize;
            if b[..got].contains(&b'q') {
                (self.quit, self.ended) = (true, true);
            }
            self.queue.push_back(Event::Wake);
        }
        if p[n + 1].revents != 0
            && let Some(l) = &self.listener
            && let Ok((mut s, _)) = l.accept()
        {
            let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
            let mut text = String::new();
            let _ = s.read_to_string(&mut text);
            self.queue.push_back(Event::Command(text.split('\0').filter(|a| !a.is_empty()).map(String::from).collect()));
        }
        let now = Instant::now();
        let queue = &mut self.queue;
        self.timers.retain(|t| {
            let due = t.0 <= now;
            if due {
                queue.push_back(Event::Timer(t.1));
            }
            !due
        });
        p[..n].iter().map(|p| p.revents != 0).collect()
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        if self.listener.is_some() {
            let _ = std::fs::remove_file(socket_path());
        }
    }
}

pub fn send_to_running(args: &[String]) -> bool {
    let Ok(mut s) = UnixStream::connect(socket_path()) else { return false };
    s.write_all(args.join("\0").as_bytes()).is_ok()
}

/// Round the corners of a small window where the area `a` was just drawn. The line around it
/// follows; its colour is read from the middle of the top edge.
pub fn round_corners(px: &mut [u32], w: i32, h: i32, rad: f32, a: Rect) {
    let n = rad.ceil() as i32;
    if w < 2 * n || h < 2 * n {
        return;
    }
    let line = px[w as usize / 2];
    for y in (a.y..a.bottom()).filter(|y| *y < n || *y >= h - n) {
        for x in (a.x..a.right()).filter(|x| *x < n || *x >= w - n) {
            // Distance from the centre of the corner's arc.
            let off = |v: i32, len: i32| (rad - v as f32 - 0.5).max(v as f32 + 0.5 - (len as f32 - rad)).max(0.0);
            let d = off(x, w).hypot(off(y, h));
            let (all, inner) = ((rad - d + 0.5).clamp(0.0, 1.0), (rad - d - 0.5).clamp(0.0, 1.0));
            let p = &mut px[(y * w + x) as usize];
            let c = |s: u32| {
                let (fill, edge) = ((*p >> s & 255) as f32, (line >> s & 255) as f32);
                ((fill * inner + edge * (all - inner)) as u32) << s
            };
            *p = ((all * 255.0) as u32) << 24 | c(16) | c(8) | c(0);
        }
    }
}

/// Hand memory back to the system between screenshots.
pub fn rest() {
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::malloc_trim(0);
    }
}

pub fn run(ask: Ask, resident: bool) -> Result<()> {
    let listen = ask.out.is_none();
    // Pictures go straight back to the system when freed.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
    let config = crate::store::load();
    let app = App::new(config, fonts(), resident);
    if on_wayland() { super::wayland::run(app, ask, listen) } else { super::x11::run(app, ask, listen) }
}

fn on_wayland() -> bool {
    let set = |v: &str| std::env::var_os(v).is_some_and(|v| !v.is_empty());
    set("WAYLAND_DISPLAY") && !set("JIE_X11")
}

// ---- clipboard after exit ----------------------------------------------------------

/// What the clipboard offers, in the formats other programs ask for.
#[derive(Clone)]
pub enum Clip {
    Png(Vec<u8>),
    Text(String),
}

/// Start a copy of Jie whose only job is to keep answering for the clipboard.
pub fn leave_clipboard(c: &Clip) {
    let Ok(exe) = std::env::current_exe() else { return };
    let mut cmd = Command::new(exe);
    cmd.arg("--serve-clipboard").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    use std::os::unix::process::CommandExt;
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let Ok(mut p) = cmd.spawn() else { return };
    let (kind, data) = match c {
        Clip::Png(d) => (b'p', d.as_slice()),
        Clip::Text(t) => (b't', t.as_bytes()),
    };
    if let Some(mut i) = p.stdin.take() {
        let _ = i.write_all(&[kind]);
        let _ = i.write_all(data);
    }
    // Wait until it has taken over, or the clipboard would be empty for a moment.
    if let Some(mut o) = p.stdout.take() {
        let mut b = [0u8; 1];
        let _ = o.read(&mut b);
    }
}

pub fn serve_clipboard() {
    let mut d = Vec::new();
    if std::io::stdin().read_to_end(&mut d).is_err() || d.is_empty() {
        return;
    }
    let body = d.split_off(1);
    let clip = if d[0] == b'p' { Clip::Png(body) } else { Clip::Text(String::from_utf8_lossy(&body).into_owned()) };
    let ready = || {
        let _ = std::io::stdout().write_all(b"!");
        let _ = std::io::stdout().flush();
        unsafe { libc::close(1) };
    };
    if on_wayland() {
        let _ = super::wayland::serve(clip, ready);
    } else {
        super::x11::serve(clip, ready);
    }
}
