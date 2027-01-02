//! Where things live on disk, and what the system prefers.

use jie_core::config::{Config, name_file};
use jie_core::image::Image;
use jie_core::ui::{Lang, Taste, set_lang, tr, tr_in};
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
    named(pictures(), ("截图", "Screenshots"))
}

/// The folder keeps the name it was made with when the language changes.
fn named(at: PathBuf, (zh, en): (&'static str, &'static str)) -> PathBuf {
    let all = Lang::ALL.map(|l| at.join(tr_in(l, zh, en)));
    let own = at.join(tr(zh, en));
    if own.exists() { own } else { all.into_iter().find(|f| f.exists()).unwrap_or(own) }
}

fn pictures() -> PathBuf {
    #[cfg(target_os = "linux")]
    if let Some(p) = crate::platform::linux::user_folder("PICTURES") {
        return p;
    }
    home().join("Pictures")
}

/// What a picture shows, for its name and for the history.
#[derive(Clone, Default, Debug)]
pub struct About {
    pub app: String,
    pub title: String,
    /// Pixels to a point on the screen it came from.
    pub scale: f32,
}

/// `2027-01-31 14.05.09.png`, with a number when that exists already.
pub fn new_file(c: &Config, a: &About, img: &Image) -> PathBuf {
    free(&folder(c).join(name_file(&c.name, local_time(), &a.app, &a.title, (img.w, img.h))), c.format.ext())
}

/// Where recordings go: with the pictures if those have a folder of their own.
pub fn film_folder(c: &Config) -> PathBuf {
    if !c.folder.is_empty() {
        return PathBuf::from(&c.folder);
    }
    #[cfg(target_os = "linux")]
    let videos = crate::platform::linux::user_folder("VIDEOS").unwrap_or_else(|| home().join("Videos"));
    #[cfg(not(target_os = "linux"))]
    let videos = home().join(if cfg!(windows) { "Videos" } else { "Movies" });
    named(videos, ("录屏", "Recordings"))
}

pub fn new_film(c: &Config, a: &About, size: (i32, i32), ext: &str) -> PathBuf {
    free(&film_folder(c).join(name_file(&c.name, local_time(), &a.app, &a.title, size)), ext)
}

/// A name that nothing has yet.
pub fn free(stem: &std::path::Path, ext: &str) -> PathBuf {
    let stem = stem.display();
    (1..).map(|n| PathBuf::from(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} {n}.{ext}") })).find(|p| !p.exists()).unwrap()
}

/// Where the history lives.
pub fn data_dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        Some(home().join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
    };
    base.unwrap_or_else(|| home().join(".local/share")).join("jie")
}

/// Pictures on their way to another program.
pub fn loose_dir() -> PathBuf {
    std::env::temp_dir().join("jie-out")
}

/// Whoever took one of them has read it by the next day.
pub fn sweep() {
    for e in std::fs::read_dir(loose_dir()).into_iter().flatten().flatten() {
        let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a.as_secs() > 86_400) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub fn local_time() -> [i32; 6] {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    time_of(now)
}

/// Year, month, day, hour, minute and second here, for milliseconds since 1970.
#[cfg(unix)]
pub fn time_of(ms: u64) -> [i32; 6] {
    unsafe {
        let t = (ms / 1000) as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        [tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec]
    }
}

#[cfg(windows)]
pub fn time_of(ms: u64) -> [i32; 6] {
    crate::platform::win::time_of(ms)
}

fn system_language() -> String {
    #[cfg(windows)]
    return crate::platform::win::language();
    #[cfg(target_os = "macos")]
    return crate::platform::mac::language();
    #[cfg(target_os = "linux")]
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.is_empty())).unwrap_or_default()
}

/// The language that the user chose, or that of the system. Fonts go by it.
pub fn speak(c: &Config) {
    set_lang(c.language.or_else(|| Lang::read(&system_language())).unwrap_or(Lang::En));
}

/// How the system is set up to look.
pub fn taste() -> Taste {
    #[cfg(windows)]
    return crate::platform::win::taste();
    #[cfg(target_os = "macos")]
    return crate::platform::mac::taste();
    #[cfg(target_os = "linux")]
    crate::platform::linux::taste()
}
