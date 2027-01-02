//! Asking a program of this computer: Codex, Qwen Code and others that the user has
//! installed and signed in to. They work in an empty folder that is gone afterwards.

use crate::platform::Result;
use crate::store::home;
use jie_core::talk::errand::Got;
use jie_core::talk::json::{obj, s};
use jie_core::talk::model::{PICTURE, Request};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// Where programs are. A desktop doesn't tell its programs all that a terminal knows, so
/// the usual places are looked through as well.
fn places() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::env::var_os("PATH").map_or(Vec::new(), |p| std::env::split_paths(&p).collect());
    let h = home();
    if cfg!(windows) {
        all.extend(std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("npm")));
        all.extend(std::env::var_os("LOCALAPPDATA").map(|a| PathBuf::from(a).join("pnpm")));
    } else {
        all.extend(["/opt/homebrew/bin", "/usr/local/bin", "/home/linuxbrew/.linuxbrew/bin"].map(PathBuf::from));
        all.extend([".npm-global/bin", ".local/share/pnpm", "Library/pnpm", "bin"].map(|p| h.join(p)));
        // Node versions side by side: the newest first.
        if let Ok(d) = std::fs::read_dir(h.join(".nvm/versions/node")) {
            let number = |p: &Path| -> Vec<u32> {
                p.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()).split(['v', '.']).filter_map(|n| n.parse().ok()).collect()
            };
            let mut v: Vec<PathBuf> = d.flatten().map(|e| e.path()).collect();
            v.sort_by_key(|p| std::cmp::Reverse(number(p)));
            all.extend(v.into_iter().map(|p| p.join("bin")));
        }
    }
    all.extend([".local/bin", ".bun/bin", ".cargo/bin", ".volta/bin"].map(|p| h.join(p)));
    all.retain(|p| p.is_absolute());
    all
}

pub fn find(name: &str) -> Option<PathBuf> {
    let ends: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    places().iter().flat_map(|p| ends.iter().map(move |e| p.join(format!("{name}{e}")))).find(|p| p.is_file())
}

/// Programs that are at work and their folders, to be cleared away when nobody waits for
/// them any more.
static AT_WORK: Mutex<Vec<(u32, PathBuf)>> = Mutex::new(Vec::new());

/// Stop them and what they started.
pub fn stop() {
    for (id, room) in AT_WORK.lock().unwrap().drain(..) {
        #[cfg(unix)]
        unsafe {
            libc::kill(-(id as i32), libc::SIGKILL);
        }
        #[cfg(windows)]
        let _ = quiet(Command::new("taskkill").args(["/F", "/T", "/PID", &id.to_string()])).status();
        clear(&room);
    }
}

/// No console of its own.
fn quiet(c: &mut Command) -> &mut Command {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(c, 0x0800_0000);
    c
}

/// A folder with nothing in it but the picture, gone when this is.
struct Room(PathBuf);

impl Room {
    fn new(picture: Option<&[u8]>) -> Result<Room> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let at = std::env::temp_dir().join(format!("jie-{}-{n}-{now:x}", std::process::id()));
        #[allow(unused_mut)]
        let mut d = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut d, 0o700);
        // Not one that is there already: it would be somebody else's.
        d.create(&at)?;
        let room = Room(at);
        if let Some(p) = picture {
            std::fs::write(room.0.join(PICTURE), p)?;
        }
        Ok(room)
    }
}

fn clear(room: &Path) {
    let _ = std::fs::remove_file(room.join(PICTURE));
    // Whatever else is in it is not ours, and then it stays.
    let _ = std::fs::remove_dir(room);
}

impl Drop for Room {
    fn drop(&mut self) {
        clear(&self.0);
    }
}

/// Put a question to a program, as the network would be asked.
pub fn ask(q: &Request, picture: Option<&[u8]>, take: &mut dyn FnMut(u16, &[u8])) -> Result<Got> {
    let program = find(&q.url).ok_or("not found")?;
    let room = Room::new(picture)?;
    let mut c = Command::new(&program);
    c.args(q.headers.iter().map(|h| &h.1)).current_dir(&room.0);
    // What it is made with often lies beside it.
    let path = program.parent().map(Path::to_path_buf).into_iter().chain(places());
    if let Ok(p) = std::env::join_paths(path) {
        c.env("PATH", p);
    }
    c.env("DSH_PERMISSION_MODE", "read-only").env("NO_COLOR", "1");
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let mut c = quiet(&mut c).spawn()?;
    let (to, mut out, mut err) = (c.stdin.take(), c.stdout.take().ok_or("no pipe")?, c.stderr.take().ok_or("no pipe")?);
    let id = c.id();
    AT_WORK.lock().unwrap().push((id, room.0.clone()));
    let body = q.body.clone().unwrap_or_default();
    std::thread::spawn(move || to.map(|mut t| t.write_all(body.as_bytes())));
    let complaints = std::thread::spawn(move || {
        let mut all = Vec::new();
        let _ = err.read_to_end(&mut all);
        String::from_utf8_lossy(&all).into_owned()
    });
    let (mut buf, mut came) = ([0u8; 8192], false);
    loop {
        let n = out.read(&mut buf)?;
        if n == 0 {
            break;
        }
        came = true;
        take(200, &buf[..n]);
    }
    let well = c.wait()?.success();
    AT_WORK.lock().unwrap().retain(|x| x.0 != id);
    let said = complaints.join().unwrap_or_default();
    drop(room);
    if well && came {
        return Ok(Got { status: 200, wait: None });
    }
    // Its last words say what is wrong.
    let last = said.lines().rev().map(str::trim).find(|l| l.len() > 3).unwrap_or("").to_string();
    let low = said.to_lowercase();
    let out = ["log in", "login", "sign in", "authenticat", "unauthorized", "401", "api key"].iter().any(|w| low.contains(w));
    let status = if out { 401 } else { 400 };
    take(status, obj([("error", obj([("message", s(last))]))]).write().as_bytes());
    Ok(Got { status, wait: None })
}
