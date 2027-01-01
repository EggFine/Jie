//! Where things live on disk, and what the system prefers.

use jie_core::config::Config;
use std::path::PathBuf;

pub fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map_or_else(std::env::temp_dir, PathBuf::from)
}

fn config_file() -> PathBuf {
    // A file beside the program makes it portable.
    if let Ok(exe) = std::env::current_exe() {
        let p = exe.with_file_name("jie.conf");
        if p.exists() {
            return p;
        }
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        Some(home().join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
    };
    base.unwrap_or_else(|| home().join(".config")).join("jie").join("jie.conf")
}

pub fn load() -> Config {
    std::fs::read_to_string(config_file()).map(|s| Config::parse(&s)).unwrap_or_default()
}

pub fn save(c: &Config) {
    let p = config_file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    // Write beside and rename, so a crash never leaves half a file.
    let tmp = p.with_extension("new");
    if std::fs::write(&tmp, c.store()).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

pub fn folder(c: &Config) -> PathBuf {
    if !c.folder.is_empty() {
        return PathBuf::from(&c.folder);
    }
    pictures().join(jie_core::ui::tr("截图", "Screenshots"))
}

fn pictures() -> PathBuf {
    #[cfg(target_os = "linux")]
    if let Some(p) = crate::platform::linux::pictures() {
        return p;
    }
    home().join("Pictures")
}

/// `2027-01-31 14.05.09.png`, with a number when that exists already.
pub fn new_file(c: &Config) -> PathBuf {
    let [y, mo, d, h, mi, s] = local_time();
    let dir = folder(c);
    let ext = if c.jpeg { "jpg" } else { "png" };
    let stem = format!("{y:04}-{mo:02}-{d:02} {h:02}.{mi:02}.{s:02}");
    (1..).map(|n| dir.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} {n}.{ext}") })).find(|p| !p.exists()).unwrap()
}

#[cfg(unix)]
fn local_time() -> [i32; 6] {
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        [tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec]
    }
}

#[cfg(windows)]
fn local_time() -> [i32; 6] {
    crate::platform::win::local_time()
}

pub fn system_is_chinese() -> bool {
    #[cfg(windows)]
    return crate::platform::win::language().starts_with("zh");
    #[cfg(target_os = "macos")]
    return crate::platform::mac::language().starts_with("zh");
    #[cfg(target_os = "linux")]
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty()))
        .is_some_and(|s| s.starts_with("zh"))
}

pub fn system_is_dark() -> bool {
    #[cfg(windows)]
    return crate::platform::win::is_dark();
    #[cfg(target_os = "macos")]
    return crate::platform::mac::is_dark();
    #[cfg(target_os = "linux")]
    crate::platform::linux::is_dark()
}
