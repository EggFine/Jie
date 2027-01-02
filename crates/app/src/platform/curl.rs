//! Questions to a service over the system's own libcurl, which macOS always has and nearly
//! every Linux. Loaded only by the process that asks, never by the one that waits.

use super::Result;
use jie_core::talk::errand::Got;
use jie_core::talk::model::Request;
use jie_core::ui::tr;
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_void};
use std::sync::OnceLock;

type Easy = *mut c_void;
type List = *mut c_void;
type Write = extern "C" fn(*const u8, usize, usize, *mut c_void) -> usize;

struct Curl {
    init: unsafe extern "C" fn() -> Easy,
    set: unsafe extern "C" fn(Easy, c_int, ...) -> c_int,
    go: unsafe extern "C" fn(Easy) -> c_int,
    get: unsafe extern "C" fn(Easy, c_int, ...) -> c_int,
    end: unsafe extern "C" fn(Easy),
    add: unsafe extern "C" fn(List, *const c_char) -> List,
    free: unsafe extern "C" fn(List),
}

#[allow(clippy::missing_transmute_annotations)]
fn lib() -> Option<&'static Curl> {
    static LIB: OnceLock<Option<Curl>> = OnceLock::new();
    LIB.get_or_init(|| unsafe {
        let names: &[&CStr] =
            if cfg!(target_os = "macos") { &[c"/usr/lib/libcurl.4.dylib"] } else { &[c"libcurl.so.4", c"libcurl-gnutls.so.4", c"libcurl-nss.so.4"] };
        let h = names.iter().map(|n| libc::dlopen(n.as_ptr(), libc::RTLD_NOW)).find(|h| !h.is_null())?;
        macro_rules! part {
            ($name:literal) => {{
                let p = libc::dlsym(h, $name.as_ptr());
                if p.is_null() {
                    return None;
                }
                std::mem::transmute(p)
            }};
        }
        let all: unsafe extern "C" fn(c_long) -> c_int = part!(c"curl_global_init");
        all(3);
        Some(Curl {
            init: part!(c"curl_easy_init"),
            set: part!(c"curl_easy_setopt"),
            go: part!(c"curl_easy_perform"),
            get: part!(c"curl_easy_getinfo"),
            end: part!(c"curl_easy_cleanup"),
            add: part!(c"curl_slist_append"),
            free: part!(c"curl_slist_free_all"),
        })
    })
    .as_ref()
}

const URL: c_int = 10002;
const TO: c_int = 10001;
const PROXY: c_int = 10004;
const WRONG: c_int = 10010;
const BODY: c_int = 10015;
const AGENT: c_int = 10018;
const HEADERS: c_int = 10023;
const NO_PROXY: c_int = 10177;
const WRITE: c_int = 20011;
const SIZE: c_int = 30120;
const SLOW: c_int = 19;
const SLOW_FOR: c_int = 20;
const POST: c_int = 47;
const CONNECT_IN: c_int = 78;
const NO_SIGNAL: c_int = 99;
const KINDS: c_int = 181;
const STATUS: c_int = 0x20_0002;
const RETRY: c_int = 0x60_0000 + 57;

struct Sink<'a, 'b> {
    c: &'a Curl,
    h: Easy,
    take: &'a mut (dyn FnMut(u16, &[u8]) + 'b),
}

extern "C" fn arrived(d: *const u8, one: usize, n: usize, to: *mut c_void) -> usize {
    let sink = unsafe { &mut *(to as *mut Sink) };
    let mut status: c_long = 0;
    unsafe { (sink.c.get)(sink.h, STATUS, &mut status as *mut c_long) };
    (sink.take)(status as u16, unsafe { std::slice::from_raw_parts(d, one * n) });
    one * n
}

/// No way leads on from here to another place: a key goes where it was meant to go.
pub fn fetch(q: &Request, take: &mut dyn FnMut(u16, &[u8])) -> Result<Got> {
    let c = lib().ok_or(tr("要翻译先装 libcurl", "Install libcurl to translate"))?;
    let local = ["localhost", "127.", "[::1]"].iter().any(|h| jie_core::talk::model::host(&q.url).starts_with(h));
    let url = CString::new(q.url.as_str())?;
    let mut wrong = [0 as c_char; 256];
    unsafe {
        let h = (c.init)();
        if h.is_null() {
            return Err("libcurl does not start".into());
        }
        let mut list: List = std::ptr::null_mut();
        for (k, v) in &q.headers {
            // A line break would begin a header of its own.
            let v: String = v.chars().filter(|c| !c.is_control()).collect();
            list = (c.add)(list, CString::new(format!("{k}: {v}"))?.as_ptr());
        }
        list = (c.add)(list, c"Expect:".as_ptr());
        let mut sink = Sink { c, h, take };
        (c.set)(h, URL, url.as_ptr());
        (c.set)(h, HEADERS, list);
        (c.set)(h, AGENT, c"Jie".as_ptr());
        (c.set)(h, WRITE, arrived as Write);
        (c.set)(h, TO, &mut sink as *mut Sink as *mut c_void);
        (c.set)(h, WRONG, wrong.as_mut_ptr());
        (c.set)(h, NO_SIGNAL, 1 as c_long);
        (c.set)(h, CONNECT_IN, 15 as c_long);
        // Nothing at all for two minutes: some think for long before they speak.
        (c.set)(h, SLOW, 1 as c_long);
        (c.set)(h, SLOW_FOR, 120 as c_long);
        (c.set)(h, KINDS, if local { 3 } else { 2 } as c_long);
        let proxy = if local { None } else { proxy().and_then(|p| CString::new(p).ok()) };
        if local {
            (c.set)(h, NO_PROXY, c"*".as_ptr());
        } else if let Some(p) = &proxy {
            (c.set)(h, PROXY, p.as_ptr());
        }
        if let Some(b) = &q.body {
            (c.set)(h, POST, 1 as c_long);
            (c.set)(h, SIZE, b.len() as i64);
            (c.set)(h, BODY, b.as_ptr());
        }
        let r = (c.go)(h);
        let (mut status, mut retry): (c_long, i64) = (0, 0);
        (c.get)(h, STATUS, &mut status as *mut c_long);
        (c.get)(h, RETRY, &mut retry as *mut i64);
        (c.end)(h);
        (c.free)(list);
        if r != 0 {
            return Err(CStr::from_ptr(wrong.as_ptr()).to_string_lossy().into_owned().into());
        }
        Ok(Got { status: status as u16, wait: (retry > 0).then_some(retry as u64) })
    }
}

/// The proxy of the system, where its settings have one and no variable names another.
fn proxy() -> Option<String> {
    let named = ["https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()));
    if named { None } else { of_system() }
}

#[cfg(target_os = "macos")]
fn of_system() -> Option<String> {
    use objc2::rc::Retained;
    use objc2_foundation::{NSDictionary, NSNumber, NSObject, NSString};
    let all: Retained<NSDictionary<NSString, NSObject>> = unsafe {
        let lib = libc::dlopen(c"/System/Library/Frameworks/CFNetwork.framework/CFNetwork".as_ptr(), libc::RTLD_NOW);
        let f = libc::dlsym(lib, c"CFNetworkCopySystemProxySettings".as_ptr());
        if f.is_null() {
            return None;
        }
        let f: unsafe extern "C" fn() -> *mut NSDictionary<NSString, NSObject> = std::mem::transmute(f);
        Retained::from_raw(f())?
    };
    let get = |k: String| all.objectForKey(&NSString::from_str(&k));
    let int = |k: String| get(k).and_then(|v| v.downcast::<NSNumber>().ok()).map_or(0, |n| n.intValue());
    [("HTTPS", "http"), ("SOCKS", "socks5h")].iter().find_map(|(k, way)| {
        let on = int(format!("{k}Enable")) == 1;
        let host = get(format!("{k}Proxy"))?.downcast::<NSString>().ok()?;
        (on && host.length() > 0).then(|| format!("{way}://{host}:{}", int(format!("{k}Port"))))
    })
}

#[cfg(target_os = "linux")]
fn of_system() -> Option<String> {
    let get = |part: &str, key: &str| {
        let name = format!("org.gnome.system.proxy{part}");
        let o = std::process::Command::new("gsettings").args(["get", &name, key]).output().ok()?;
        Some(String::from_utf8_lossy(&o.stdout).trim().trim_matches('\'').to_string()).filter(|t| !t.is_empty() && t != "0")
    };
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.contains("KDE"));
    if !kde {
        if get("", "mode")? != "manual" {
            return None;
        }
        return [(".https", "http"), (".http", "http"), (".socks", "socks5h")]
            .iter()
            .find_map(|(part, way)| Some(format!("{way}://{}:{}", get(part, "host")?, get(part, "port")?)));
    }
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| Some(std::path::Path::new(&std::env::var_os("HOME")?).join(".config")))?;
    of_kde(&std::fs::read_to_string(dir.join("kioslaverc")).ok()?)
}

/// "httpsProxy=http://127.0.0.1 7897", below a type of 1.
#[cfg(target_os = "linux")]
fn of_kde(text: &str) -> Option<String> {
    let part = text.split("[Proxy Settings]").nth(1)?;
    let part = part.split("\n[").next()?;
    let get = |k: &str| part.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(str::trim).filter(|v| !v.is_empty());
    if get("ProxyType")? != "1" {
        return None;
    }
    let one = ["httpsProxy", "httpProxy", "socksProxy"].iter().find_map(|k| get(k))?;
    Some(one.trim_end_matches('/').replacen("socks://", "socks5h://", 1).replace(' ', ":"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write as _};

    #[test]
    fn asks_and_listens() {
        if lib().is_none() {
            return;
        }
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut heard = String::new();
            for answer in [
                "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n",
                "HTTP/1.1 429 No\r\nRetry-After: 7\r\nContent-Length: 2\r\n\r\nno",
                "HTTP/1.1 302 Go\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\n\r\n",
            ] {
                let (mut s, _) = l.accept().unwrap();
                let mut d = [0u8; 4096];
                let n = s.read(&mut d).unwrap();
                heard += &String::from_utf8_lossy(&d[..n]);
                s.write_all(answer.as_bytes()).unwrap();
            }
            heard
        });
        let q = Request {
            url: format!("http://127.0.0.1:{port}/v1/x"),
            headers: vec![("Authorization", "Bearer a\r\nb".into())],
            body: Some("{\"a\":1}".into()),
        };
        let mut all = Vec::new();
        let g = fetch(&q, &mut |s, d| all.push((s, String::from_utf8_lossy(d).into_owned()))).unwrap();
        assert_eq!(g.status, 200);
        assert_eq!(all.iter().map(|a| a.1.as_str()).collect::<String>(), "hello world");
        assert!(all.iter().all(|a| a.0 == 200));
        let g = fetch(&q, &mut |s, d| assert_eq!((s, d), (429, &b"no"[..]))).unwrap();
        assert_eq!((g.status, g.wait), (429, Some(7)));
        // It stays where it was sent.
        assert_eq!(fetch(&q, &mut |_, _| {}).unwrap().status, 302);
        let heard = server.join().unwrap();
        assert!(
            heard.starts_with("POST /v1/x HTTP/1.1\r\n") && heard.contains("Authorization: Bearer ab\r\n") && heard.ends_with("{\"a\":1}"),
            "{heard}"
        );
        // Nothing unencrypted to anybody else.
        let q = Request { url: "http://example.org/".into(), headers: vec![], body: None };
        assert!(fetch(&q, &mut |_, _| {}).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_proxy_of_kde() {
        let t = "[A]\nb=c\n[Proxy Settings]\nProxyType=1\nhttpsProxy=http://127.0.0.1 7897\n\n[B]\nProxyType=0\n";
        assert_eq!(of_kde(t).as_deref(), Some("http://127.0.0.1:7897"));
        assert_eq!(of_kde(&t.replacen("ProxyType=1", "ProxyType=0", 1)), None);
    }
}
