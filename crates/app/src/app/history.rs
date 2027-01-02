//! The history on disk: one picture file each, and an index that can be made anew from them.

use crate::platform::Result;
use crate::store;
use jie_core::config::Config;
use jie_core::image::Image;
use jie_core::order;
use jie_core::shelf::{Book, Info, pack, peek, unpack};
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Mutex;

/// One at a time: pictures are packed on threads of their own.
static BUSY: Mutex<()> = Mutex::new(());

fn dir() -> PathBuf {
    store::data_dir().join("history")
}

fn index() -> PathBuf {
    dir().join("index")
}

pub fn file(id: u64) -> PathBuf {
    dir().join(format!("{id}.png"))
}

/// The next free number: the time in milliseconds.
pub fn new_id() -> u64 {
    static LAST: Mutex<u64> = Mutex::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    *last = now.max(*last + 1);
    *last
}

/// Everything there is, newest first.
pub fn list() -> Vec<Info> {
    let _one = BUSY.lock();
    read_list()
}

fn read_list() -> Vec<Info> {
    let Ok(there) = fs::read_dir(dir()) else { return Vec::new() };
    let mut ids: Vec<u64> = there.flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".png")?.parse().ok()).collect();
    order(&mut ids, |i| *i as i64);
    let text = fs::read_to_string(index()).unwrap_or_default();
    // A later line about the same picture replaces an earlier one.
    let mut known: Vec<Info> = text.lines().rev().filter_map(Info::from_line).collect();
    let lines = known.len();
    order(&mut known, |i| i.id as i64);
    known.dedup_by_key(|i| i.id);
    known.retain(|i| ids.binary_search(&i.id).is_ok());
    let missing: Vec<u64> = ids.into_iter().filter(|id| known.binary_search_by_key(id, |i| i.id).is_err()).collect();
    let stale = !missing.is_empty() || lines > known.len() + 50;
    for id in missing {
        let head = start_of(id, 16 << 10);
        let Some(mut i) = head.and_then(|d| peek(&d).0) else { continue };
        i.id = id;
        i.bytes = fs::metadata(file(id)).map_or(0, |m| m.len());
        known.push(i);
    }
    order(&mut known, |i| -(i.id as i64));
    if stale {
        write_list(&known);
    }
    known
}

fn write_list(all: &[Info]) {
    let text: String = all.iter().rev().map(|i| i.to_line() + "\n").collect();
    let new = dir().join("index.new");
    if fs::write(&new, text).is_ok() {
        let _ = fs::rename(new, index());
    }
}

fn start_of(id: u64, n: u64) -> Option<Vec<u8>> {
    let mut d = Vec::new();
    fs::File::open(file(id)).ok()?.take(n).read_to_end(&mut d).ok()?;
    Some(d)
}

/// Store a picture, and drop what is too old or too much.
pub fn add(book: &Book, c: &Config) -> Result<()> {
    let data = pack(&book.info, &book.pic, &book.marks, book.under.as_ref())?;
    let _one = BUSY.lock();
    fs::create_dir_all(dir())?;
    #[cfg(unix)]
    {
        // Nobody else's business on a shared computer.
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir(), fs::Permissions::from_mode(0o700));
    }
    let id = book.info.id;
    let new = dir().join(format!("{id}.new"));
    fs::write(&new, &data)?;
    fs::rename(new, file(id))?;
    let info = Info { bytes: data.len() as u64, ..book.info.clone() };
    fs::OpenOptions::new().create(true).append(true).open(index())?.write_all((info.to_line() + "\n").as_bytes())?;
    prune(c);
    Ok(())
}

pub fn prune_now(c: &Config) {
    let _one = BUSY.lock();
    prune(c);
}

fn prune(c: &Config) {
    let all = read_list();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let oldest = if c.keep_days == 0 { 0 } else { now.saturating_sub(c.keep_days as u64 * 86_400_000) };
    let most = if c.keep_mb == 0 { u64::MAX } else { (c.keep_mb as u64) << 20 };
    let mut sum = 0;
    let keep: Vec<Info> = all
        .iter()
        .enumerate()
        .filter(|(n, i)| {
            sum += i.bytes;
            // The newest one stays, however large.
            i.id >= oldest && (sum <= most || *n == 0)
        })
        .map(|i| i.1.clone())
        .collect();
    if keep.len() == all.len() {
        return;
    }
    for i in all.iter().filter(|i| !keep.iter().any(|k| k.id == i.id)) {
        let _ = fs::remove_file(file(i.id));
    }
    write_list(&keep);
}

pub fn load(id: u64) -> Result<Book> {
    let mut b = unpack(&fs::read(file(id))?)?;
    b.info.id = id;
    Ok(b)
}

/// The small picture, without reading the large one.
pub fn small(id: u64) -> Option<Image> {
    let head = start_of(id, 384 << 10)?;
    peek(&head).1.or_else(|| load(id).ok().map(|b| jie_core::shelf::small(&b.pic)))
}

pub fn remove(id: u64) {
    let _one = BUSY.lock();
    let _ = fs::remove_file(file(id));
}

pub fn clear() {
    let _one = BUSY.lock();
    for i in read_list() {
        let _ = fs::remove_file(file(i.id));
    }
    let _ = fs::remove_file(index());
}
