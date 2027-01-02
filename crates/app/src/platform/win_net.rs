//! Questions to a service over WinHTTP, with the proxy of the system.

use super::Result;
use jie_core::talk::errand::Got;
use jie_core::talk::model::{Request, host};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

struct Handle(*mut core::ffi::c_void);

impl Handle {
    fn new(h: *mut core::ffi::c_void) -> Result<Handle> {
        if h.is_null() { Err(windows::core::Error::from_thread().into()) } else { Ok(Handle(h)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// No way leads on from here to another place: a key goes where it was meant to go.
pub fn fetch(q: &Request, take: &mut dyn FnMut(u16, &[u8])) -> Result<Got> {
    let safe = q.url.starts_with("https://");
    let name = host(&q.url);
    let local = ["localhost", "127.", "[::1]"].iter().any(|h| name.starts_with(h));
    if !safe && !local {
        return Err("not encrypted".into());
    }
    let (server, port) = match name.rsplit_once(':').filter(|n| !n.1.contains(']')) {
        Some((h, p)) => (h, p.parse().map_err(|_| "a port is a number")?),
        None => (name, if safe { 443 } else { 80 }),
    };
    let path = q.url.split_once("://").and_then(|r| r.1.find('/').map(|i| &r.1[i..])).unwrap_or("/");
    unsafe {
        let way = if local { WINHTTP_ACCESS_TYPE_NO_PROXY } else { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY };
        let s = Handle::new(WinHttpOpen(w!("Jie"), way, PCWSTR::null(), PCWSTR::null(), 0))?;
        // Some think for long before they speak.
        WinHttpSetTimeouts(s.0, 15_000, 15_000, 60_000, 120_000)?;
        let c = Handle::new(WinHttpConnect(s.0, &HSTRING::from(server), port, 0))?;
        let verb = if q.body.is_some() { w!("POST") } else { w!("GET") };
        let flags = if safe { WINHTTP_FLAG_SECURE } else { Default::default() };
        let r = Handle::new(WinHttpOpenRequest(c.0, verb, &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
        let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_le_bytes();
        WinHttpSetOption(Some(r.0), WINHTTP_OPTION_REDIRECT_POLICY, Some(&never))?;
        for (k, v) in &q.headers {
            // A line break would begin a header of its own.
            let v: String = v.chars().filter(|c| !c.is_control()).collect();
            let line: Vec<u16> = format!("{k}: {v}").encode_utf16().collect();
            WinHttpAddRequestHeaders(r.0, &line, WINHTTP_ADDREQ_FLAG_ADD)?;
        }
        let body = q.body.as_deref().unwrap_or("").as_bytes();
        WinHttpSendRequest(r.0, None, (!body.is_empty()).then_some(body.as_ptr() as _), body.len() as u32, body.len() as u32, 0)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())?;
        let number = |what: u32| {
            let (mut n, mut size) = (0u32, 4u32);
            let what = what | WINHTTP_QUERY_FLAG_NUMBER;
            WinHttpQueryHeaders(r.0, what, PCWSTR::null(), Some(&mut n as *mut u32 as _), &mut size, std::ptr::null_mut()).ok().map(|_| n)
        };
        let status = number(WINHTTP_QUERY_STATUS_CODE).unwrap_or(0) as u16;
        let wait = number(WINHTTP_QUERY_RETRY_AFTER).map(|n| n as u64);
        let mut d = [0u8; 16384];
        loop {
            let mut n = 0;
            WinHttpReadData(r.0, d.as_mut_ptr() as _, d.len() as u32, &mut n)?;
            if n == 0 {
                break;
            }
            take(status, &d[..n as usize]);
        }
        Ok(Got { status, wait })
    }
}
