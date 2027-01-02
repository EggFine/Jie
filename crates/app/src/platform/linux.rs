//! Shared by X11 and Wayland: fonts, dialogs, text recognition, start-up.

use super::Result;
use crate::store::home;
use jie_core::codec::{Effort, encode_png};
use jie_core::formats::Format;
use jie_core::geom::{Rect, rect};
use jie_core::image::Image;
use jie_core::input::Key;
use jie_core::text::{Fonts, System};
use jie_core::ui::{Lang, Taste, tr};
use jie_core::words::Row;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Map a file into memory for good; pages load only when glyphs are used.
pub fn map_file(path: &str) -> Option<&'static [u8]> {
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
    let mut ask = vec!["sans-serif", "sans-serif:lang=zh-cn", "sans-serif:lang=ja", "sans-serif:lang=ko", "emoji"];
    // The same letter looks a little different in each of them.
    match jie_core::ui::lang() {
        Lang::Hant => ask.insert(1, "sans-serif:lang=zh-tw"),
        Lang::Ja => ask.swap(1, 2),
        _ => {}
    }
    let children: Vec<_> = ask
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
    let system = System { more: Some(super::letters::more), shape: Some(super::letters::shape) };
    Fonts::with(found.iter().filter_map(|(f, i)| Some((map_file(f)?, *i))), system)
}

pub fn user_folder(what: &str) -> Option<PathBuf> {
    let cfg = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from);
    let text = std::fs::read_to_string(cfg.join("user-dirs.dirs")).ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix(&format!("XDG_{what}_DIR=")))?.trim_matches('"');
    Some(match line.strip_prefix("$HOME/") {
        Some(rest) => home().join(rest),
        None => PathBuf::from(line),
    })
}

pub fn taste() -> Taste {
    let mut t = super::dbus::taste().unwrap_or_else(|| {
        // No desktop that could be asked at once.
        let get = |of: &str, key: &str| answer("gsettings", &["get", of, key]).unwrap_or_default();
        Taste { dark: get("org.gnome.desktop.interface", "color-scheme").contains("dark"), ..Taste::default() }
    });
    if let Ok(name) = std::env::var("GTK_THEME") {
        t.dark = name.to_lowercase().contains("dark");
        t.strong |= name.contains("HighContrast");
    }
    t
}

pub fn open_link(url: &str) {
    let _ = Command::new("xdg-open").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// A path as part of an address.
pub fn escape(path: &str) -> String {
    path.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// What a program answers, without its last line break.
fn answer(prog: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(prog).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim_end().to_string())
}

fn on_path(prog: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(prog).is_file()))
}

/// Linux has no menu for sharing: the desktop asks which program should have it.
pub fn share(f: &Path) {
    if super::dbus::open_with(f).is_err() {
        open_link(&f.display().to_string());
    }
}

/// Every desktop keeps it somewhere else.
pub fn wallpaper() -> Option<PathBuf> {
    let desk = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    let file = |s: &str| {
        let s = s.trim().trim_matches(['\'', '"']);
        let p = PathBuf::from(super::dbus::unescape(s.strip_prefix("file://").unwrap_or(s)));
        p.is_file().then_some(p)
    };
    let setting = |schema: &str, key: &str| file(&answer("gsettings", &["get", schema, key])?);
    let cfg = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from);
    if desk.contains("kde") {
        // The last one written is the one in use.
        let text = std::fs::read_to_string(cfg.join("plasma-org.kde.plasma.desktop-appletsrc")).ok()?;
        let f = text.lines().rev().find_map(|l| l.strip_prefix("Image="))?;
        let p = PathBuf::from(f.strip_prefix("file://").unwrap_or(f));
        if p.is_file() {
            return Some(p);
        }
        // A package: the largest picture in it.
        let all = std::fs::read_dir(p.join("contents/images")).ok()?;
        return all.flatten().max_by_key(|e| e.metadata().map_or(0, |m| m.len())).map(|e| e.path());
    }
    if desk.contains("xfce") {
        let all = answer("xfconf-query", &["-c", "xfce4-desktop", "-p", "/backdrop", "-lv"])?;
        return all.lines().filter(|l| l.contains("last-image")).find_map(|l| file(l.split_once(' ')?.1));
    }
    let schema = [("cinnamon", "org.cinnamon.desktop.background"), ("mate", "org.mate.background"), ("gnome", "org.gnome.desktop.background")];
    if let Some((_, s)) = schema.iter().find(|s| desk.contains(s.0)) {
        if *s == "org.mate.background" {
            return setting(s, "picture-filename");
        }
        let dark = taste().dark.then(|| setting(s, "picture-uri-dark")).flatten();
        return dark.or_else(|| setting(s, "picture-uri"));
    }
    // Small desktops leave it to a program of its own, which names the file when it starts.
    for p in std::fs::read_dir("/proc").ok()?.flatten() {
        let Ok(line) = std::fs::read(p.path().join("cmdline")) else { continue };
        let args: Vec<String> = line.split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).into_owned()).collect();
        if args[0].rsplit('/').next().is_some_and(|n| matches!(n, "swaybg" | "wbg" | "feh" | "xwallpaper"))
            && let Some(f) = args[1..].iter().find_map(|a| file(a))
        {
            return Some(f);
        }
    }
    let text = std::fs::read_to_string(cfg.join("hypr/hyprpaper.conf")).or_else(|_| std::fs::read_to_string(home().join(".fehbg"))).ok()?;
    text.split(['\n', ',', ' ', '=']).rev().find_map(file)
}

/// "Open with", the file managers' menus and `jie://` addresses, all in the user's own folder.
pub fn file_menu(on: bool) -> Result<()> {
    let data = std::env::var_os("XDG_DATA_HOME").map_or_else(|| home().join(".local/share"), PathBuf::from);
    let name = tr("用 Jie 取字", "Copy text with Jie");
    let exe = std::env::current_exe()?.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Jie\nName[zh_CN]=截\nGenericName=Screenshot\nGenericName[zh_CN]=截图\nIcon=jie\n\
         Categories=Graphics;Utility;\nExec=\"{exe}\" edit %f\n\
         MimeType=image/png;image/jpeg;image/webp;image/tiff;image/bmp;image/gif;image/heif;image/avif;\nActions=read;pin;\n\n\
         [Desktop Action read]\nName=Copy text\nName[zh_CN]=取字\nExec=\"{exe}\" ocr %F\n\n\
         [Desktop Action pin]\nName=Pin to the screen\nName[zh_CN]=贴在屏幕上\nExec=\"{exe}\" pin %F\n"
    );
    let links = format!("[Desktop Entry]\nType=Application\nName=Jie\nNoDisplay=true\nExec=\"{exe}\" %u\nMimeType=x-scheme-handler/jie;\n");
    let kde = format!(
        "[Desktop Entry]\nType=Service\nMimeType=image/*;\nActions=read;\n\n\
         [Desktop Action read]\nName=Copy text with Jie\nName[zh_CN]=用 Jie 取字\nExec=\"{exe}\" ocr %F\n"
    );
    let script = format!("#!/bin/sh\nexec \"{exe}\" ocr \"$@\"\n");
    let svg = data.join("icons/hicolor/256x256/apps/jie.png");
    let png = encode_png(&jie_core::panels::logo_image(256), Effort::Small)?;
    let mut all: Vec<(PathBuf, Vec<u8>, bool)> = vec![
        (data.join("applications/io.github.eggfine.jie.desktop"), entry.into_bytes(), false),
        (data.join("applications/jie-links.desktop"), links.into_bytes(), false),
        (data.join("kio/servicemenus/jie.desktop"), kde.into_bytes(), true),
        (svg, png, false),
    ];
    for fm in ["nautilus", "nemo", "caja"] {
        if on_path(fm) || !on {
            all.push((data.join(fm).join("scripts").join(name), script.clone().into_bytes(), true));
        }
    }
    for (f, text, run) in all {
        if on {
            std::fs::create_dir_all(f.parent().unwrap())?;
            std::fs::write(&f, text)?;
            if run {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755))?;
            }
        } else if f.exists() {
            std::fs::remove_file(f)?;
        }
    }
    if on {
        answer("xdg-mime", &["default", "jie-links.desktop", "x-scheme-handler/jie"]);
    }
    answer("update-desktop-database", &[&data.join("applications").display().to_string()]);
    Ok(())
}

/// The picture library that comes with almost every desktop, if it is there.
pub fn decode(f: &Path) -> Result<Image> {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    type Ptr = *mut c_void;
    unsafe {
        let lib = libc::dlopen(c"libgdk_pixbuf-2.0.so.0".as_ptr(), libc::RTLD_NOW);
        if lib.is_null() {
            return Err(tr("打开这种图片要先装 gdk-pixbuf，PNG 不用", "Install gdk-pixbuf to open such pictures; PNG works without it").into());
        }
        let get = |name: &CStr| libc::dlsym(lib, name.as_ptr());
        macro_rules! func {
            ($name:literal, $t:ty) => {{
                let p = get($name);
                if p.is_null() {
                    return Err("gdk-pixbuf is too old".into());
                }
                std::mem::transmute::<Ptr, $t>(p)
            }};
        }
        let open = func!(c"gdk_pixbuf_new_from_file", extern "C" fn(*const c_char, *mut Ptr) -> Ptr);
        let upright = func!(c"gdk_pixbuf_apply_embedded_orientation", extern "C" fn(Ptr) -> Ptr);
        let int = [
            func!(c"gdk_pixbuf_get_width", extern "C" fn(Ptr) -> c_int),
            func!(c"gdk_pixbuf_get_height", extern "C" fn(Ptr) -> c_int),
            func!(c"gdk_pixbuf_get_rowstride", extern "C" fn(Ptr) -> c_int),
            func!(c"gdk_pixbuf_get_n_channels", extern "C" fn(Ptr) -> c_int),
        ];
        let pixels = func!(c"gdk_pixbuf_get_pixels", extern "C" fn(Ptr) -> *const u8);
        use std::os::unix::ffi::OsStrExt;
        let name = CString::new(f.as_os_str().as_bytes())?;
        let mut err: Ptr = std::ptr::null_mut();
        let p = open(name.as_ptr(), &mut err);
        if p.is_null() {
            return Err(tr("打不开这个文件", "This file cannot be opened").into());
        }
        let p = upright(p);
        let [w, h, stride, ch] = int.map(|g| g(p));
        let base = pixels(p);
        let mut img = Image::new(w, h);
        for y in 0..h {
            let row = std::slice::from_raw_parts(base.add((y * stride) as usize), (w * ch) as usize);
            for (d, s) in img.row_mut(y).iter_mut().zip(row.chunks_exact(ch as usize)) {
                *d = jie_core::canvas::premul(u32::from_be_bytes([if ch == 4 { s[3] } else { 255 }, s[0], s[1], s[2]]));
            }
        }
        // The process ends after this, so nothing is given back.
        Ok(img)
    }
}

const TOOLS: [(Format, &str); 2] = [(Format::Heic, "heif-enc"), (Format::Avif, "avifenc")];

/// Linux has no encoders of its own for these: use the tools that are installed.
pub fn can_encode() -> Vec<Format> {
    TOOLS.iter().filter(|t| on_path(t.1)).map(|t| t.0).collect()
}

pub fn encode(img: &Image, f: Format) -> Result<Vec<u8>> {
    let tool = TOOLS.iter().find(|t| t.0 == f).ok_or("no such format")?.1;
    let base = std::env::temp_dir().join(format!("jie-{}", std::process::id()));
    let (from, to) = (base.with_extension("png"), base.with_extension(f.ext()));
    std::fs::write(&from, encode_png(img, Effort::Instant)?)?;
    let mut c = Command::new(tool);
    match f {
        Format::Heic => c.args(["-q", "85", "-o"]).arg(&to).arg(&from),
        _ => c.args(["--speed", "8"]).arg(&from).arg(&to),
    };
    let ok = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let d = std::fs::read(&to);
    let _ = (std::fs::remove_file(from), std::fs::remove_file(to));
    if !ok?.success() {
        return Err(format!("{tool} did not manage it").into());
    }
    Ok(d?)
}

pub fn ask_picture() -> Option<PathBuf> {
    let title = tr("打开图片", "Open a picture");
    let at = user_folder("PICTURES").unwrap_or_else(home).display().to_string();
    let filter = "*.png *.jpg *.jpeg *.webp *.bmp *.gif *.tif *.tiff *.heic *.avif";
    let z = vec!["--file-selection".into(), format!("--filename={at}/"), format!("--title={title}"), format!("--file-filter={title} | {filter}")];
    let k = vec!["--getopenfilename".into(), at, filter.into(), "--title".into(), title.into()];
    ask(z, k).flatten()
}

/// Zenity or KDialog, whichever belongs here. None when there is neither.
fn ask(z: Vec<String>, k: Vec<String>) -> Option<Option<PathBuf>> {
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.contains("KDE"));
    let order = if kde { [("kdialog", &k), ("zenity", &z)] } else { [("zenity", &z), ("kdialog", &k)] };
    order.into_iter().find_map(|(prog, args)| {
        let o = Command::new(prog).args(args).stderr(Stdio::null()).output().ok()?;
        let s = String::from_utf8_lossy(&o.stdout).trim_end_matches('\n').to_string();
        Some((o.status.success() && !s.is_empty()).then(|| PathBuf::from(s)))
    })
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
    if let Some(a) = ask(z, k) {
        return a;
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

/// What tesseract calls the languages to look for, the reader's first.
fn readable() -> [&'static str; 4] {
    match jie_core::ui::lang() {
        Lang::Hant => ["chi_tra", "eng", "chi_sim", "jpn"],
        Lang::Ja => ["jpn", "eng", "chi_sim", "chi_tra"],
        _ => ["chi_sim", "eng", "jpn", "chi_tra"],
    }
}

/// What tesseract needs for the letters that the user reads.
pub fn lacks() -> Option<&'static str> {
    let langs = Command::new("tesseract").arg("--list-langs").stderr(Stdio::null()).output();
    // Without tesseract there is a message of its own.
    let have = String::from_utf8_lossy(&langs.ok()?.stdout).into_owned();
    Some(readable()[0]).filter(|l| !have.lines().any(|h| h == *l))
}

/// Linux has no recognition of its own: use Tesseract when it is there.
pub fn read_text(img: &Image, k: i32) -> Result<Vec<Row>> {
    let png = encode_png(&jie_core::clear::clear(img).resized(img.w * k, img.h * k), Effort::Instant)?;
    let missing = || -> Box<dyn std::error::Error + Send + Sync> {
        tr("识别文字要先装 tesseract，二维码不用装", "Install tesseract to read text; QR codes work without it").into()
    };
    let langs = Command::new("tesseract").arg("--list-langs").stderr(Stdio::null()).output().map_err(|_| missing())?;
    let have = String::from_utf8_lossy(&langs.stdout).into_owned();
    let want: Vec<&str> = readable().into_iter().filter(|l| have.lines().any(|h| h == *l)).take(2).collect();
    let lang = if want.is_empty() { "eng".into() } else { want.join("+") };
    // 4: rows over the whole width. Left to itself it takes single letters for dirt.
    let mut p = Command::new("tesseract")
        .args(["-", "-", "-l", &lang, "--psm", "4", "tsv"])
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

fn parse_tsv(tsv: &str, k: i32) -> Vec<Row> {
    let mut lines: Vec<((i32, i32, i32), Row)> = Vec::new();
    for row in tsv.lines().skip(1) {
        let c: Vec<&str> = row.split('\t').collect();
        if c.len() < 12 || c[0] != "5" || c[11].trim().is_empty() {
            continue;
        }
        let n = |i: usize| c[i].parse::<i32>().unwrap_or(0);
        // Dirt is short. A long word it is not sure of is a number or a key.
        let solid = c[11].chars().filter(|c| c.is_alphanumeric()).count();
        if c[10].parse::<f32>().unwrap_or(0.0) < 30.0 && solid < 4 {
            continue;
        }
        let key = (n(2), n(3), n(4));
        let word = Row::word(rect(n(6) / k, n(7) / k, n(8) / k, n(9) / k), c[11]);
        match lines.last_mut() {
            // It takes what stands side by side for one row, however far apart.
            Some((k0, row)) if *k0 == key && word.r.x - row.r.right() < row.r.h.max(word.r.h) * 3 / 2 => row.join(word),
            _ => lines.push((key, word)),
        }
    }
    lines.into_iter().map(|l| l.1).collect()
}

/// `org.gnome.Nautilus` and `google-chrome` as people say them.
pub fn app_name(class: &str) -> String {
    let last = class.rsplit('.').next().unwrap_or(class);
    last.split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        })
        .collect::<Vec<String>>()
        .join(" ")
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
        0xFFE9 | 0xFFEA => Key::Alt,
        0x20 => Key::Space,
        0xFFBE..=0xFFD5 => Key::F((now - 0xFFBE + 1) as u8),
        _ => latin.and_then(char::from_u32).map_or(Key::Other, |c| Key::Char(c.to_ascii_lowercase())),
    }
}

// ---- event loop parts both backends use ------------------------------------------

use super::Event;
use super::atspi::Reader;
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
    /// A screen reader, and whether one was looked for since something was opened.
    reader: (Option<Reader>, bool),
}

static BYE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// Asked to end from outside: leave the loop in an orderly way, so that what was copied
/// stays on the clipboard.
extern "C" fn bye(_: libc::c_int) {
    unsafe { libc::write(BYE.load(std::sync::atomic::Ordering::Relaxed), b"q".as_ptr().cast(), 1) };
}

impl Hub {
    /// Without commands and signals: another one has those.
    pub fn quiet() -> Hub {
        let mut p = [0; 2];
        unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
        let wake = unsafe { (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) };
        Hub { wake, listener: None, timers: Vec::new(), queue: VecDeque::new(), quit: false, ended: false, reader: (None, false) }
    }

    pub fn new(listen: bool) -> Hub {
        let mut hub = Hub::quiet();
        BYE.store(hub.wake.1.as_raw_fd(), std::sync::atomic::Ordering::Relaxed);
        for s in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            unsafe { libc::signal(s, bye as *const () as libc::sighandler_t) };
        }
        let listener = listen.then(|| {
            let path = socket_path();
            // Nobody answered on it, or we would not be here.
            let _ = std::fs::remove_file(&path);
            UnixListener::bind(path).ok().inspect(|l| {
                let _ = l.set_nonblocking(true);
            })
        });
        hub.listener = listener.flatten();
        hub
    }

    /// Looks for one the first time it is asked after a rest.
    pub fn reader(&mut self) -> Option<&mut Reader> {
        if !std::mem::replace(&mut self.reader.1, true) && self.reader.0.is_none() && Reader::wanted() {
            self.reader.0 = Reader::new();
        }
        self.reader.0.as_mut()
    }

    /// Nothing is open any more.
    pub fn rest(&mut self) {
        self.reader.1 = false;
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
        p.push(libc::pollfd { fd: self.reader.0.as_ref().map_or(-1, |r| r.fd()), events: libc::POLLIN, revents: 0 });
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
        if p[n + 2].revents != 0 && !self.reader.0.as_mut().is_some_and(|r| r.read(&mut self.queue)) {
            self.reader.0 = None;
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
    crate::store::speak(&config);
    let app = App::new(config, fonts(), resident);
    if on_wayland() { super::wayland::run(app, ask, listen) } else { super::x11::run(app, ask, listen) }
}

#[path = "linux_film.rs"]
pub mod film;

pub fn on_wayland() -> bool {
    let set = |v: &str| std::env::var_os(v).is_some_and(|v| !v.is_empty());
    set("WAYLAND_DISPLAY") && !set("JIE_X11")
}

// ---- clipboard after exit ----------------------------------------------------------

/// What the clipboard offers, in the formats other programs ask for.
#[derive(Clone)]
pub enum Clip {
    Png(Vec<u8>),
    Text(String),
    /// A file's address, as `file://`.
    File(String),
}

pub fn file_clip(f: &Path) -> Clip {
    Clip::File(format!("file://{}", escape(&f.display().to_string())))
}

/// What a program gets that asks for a file by one of these names: one address to a line, or
/// the same with the word that says it is to be copied, not moved.
pub fn file_words(uri: &str, gnome: bool) -> Vec<u8> {
    if gnome { format!("copy\n{uri}") } else { format!("{uri}\r\n") }.into_bytes()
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
        Clip::File(t) => (b'f', t.as_bytes()),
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
    let text = || String::from_utf8_lossy(&body).into_owned();
    let clip = match d[0] {
        b'p' => Clip::Png(body),
        b'f' => Clip::File(text()),
        _ => Clip::Text(text()),
    };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tesseract_rows_become_lines() {
        let head = "level\tpage\tblock\tpar\tline\tword\tleft\ttop\twidth\theight\tconf\ttext\n";
        let row = |b: i32, w: i32, x: i32, y: i32, t: &str| format!("5\t1\t{b}\t1\t1\t{w}\t{x}\t{y}\t40\t20\t90\t{t}\n");
        let tsv = [head.to_string(), row(1, 1, 0, 0, "你"), row(1, 2, 44, 0, "好"), row(1, 3, 88, 0, "ok"), row(2, 1, 0, 50, "next")].concat();
        let l = super::super::in_rows(parse_tsv(&tsv, 2));
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].text, "你好 ok");
        assert_eq!(l[0].r, rect(0, 0, 64, 10));
    }
}
