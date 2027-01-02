//! The Wayland wire format: numbered objects, messages in 32-bit words, file descriptors on
//! the side. Small enough to do without a library.

use super::Result;
use std::collections::{HashMap, VecDeque};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

/// What an object is, to read its events by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Display,
    Registry,
    Callback,
    Buffer,
    Output,
    XdgOutput,
    Seat,
    Pointer,
    Relative,
    Keyboard,
    WmBase,
    XdgSurface,
    Toplevel,
    Popup,
    Layer,
    Frame,
    CopySession,
    CopyFrame,
    TextInput,
    Device,
    Offer,
    Source,
    /// What a file is carried by while it is dragged.
    Carry,
    /// Says nothing we listen to.
    Quiet,
}

pub enum Arg<'a> {
    U(u32),
    I(i32),
    F(f64),
    S(&'a str),
    Fd(OwnedFd),
}

pub struct Ev {
    pub id: u32,
    pub op: u16,
    body: Vec<u8>,
    at: usize,
}

impl Ev {
    pub fn u(&mut self) -> u32 {
        let v = self.body.get(self.at..self.at + 4).map_or(0, |b| u32::from_ne_bytes(b.try_into().unwrap()));
        self.at += 4;
        v
    }

    pub fn i(&mut self) -> i32 {
        self.u() as i32
    }

    pub fn f(&mut self) -> f64 {
        self.i() as f64 / 256.0
    }

    pub fn s(&mut self) -> Option<String> {
        let n = self.u() as usize;
        if n == 0 {
            return None;
        }
        let t = self.body.get(self.at..self.at + n - 1).map(|b| String::from_utf8_lossy(b).into_owned());
        self.at += n.div_ceil(4) * 4;
        t
    }
}

pub struct Wire {
    sock: UnixStream,
    out: Vec<u8>,
    out_fds: Vec<OwnedFd>,
    buf: Vec<u8>,
    fds: VecDeque<OwnedFd>,
    top: u32,
    free: Vec<u32>,
    kinds: HashMap<u32, Kind>,
}

impl Wire {
    pub fn connect() -> Result<Wire> {
        let name = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY").ok_or("no Wayland display")?);
        let path = if name.is_absolute() { name } else { PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").ok_or("no runtime folder")?).join(name) };
        let sock = UnixStream::connect(path)?;
        let kinds = HashMap::from([(1, Kind::Display)]);
        Ok(Wire { sock, out: Vec::new(), out_fds: Vec::new(), buf: Vec::new(), fds: VecDeque::new(), top: 1, free: Vec::new(), kinds })
    }

    pub fn fd(&self) -> RawFd {
        self.sock.as_raw_fd()
    }

    pub fn object(&mut self, k: Kind) -> u32 {
        let id = self.free.pop().unwrap_or_else(|| {
            self.top += 1;
            self.top
        });
        self.kinds.insert(id, k);
        id
    }

    /// Objects the server made have their own range of numbers.
    pub fn adopt(&mut self, id: u32, k: Kind) {
        self.kinds.insert(id, k);
    }

    /// Destroy an object by its request `op`. Events already on their way are not for us.
    pub fn end(&mut self, id: u32, op: u16) {
        self.send(id, op, []);
        self.kinds.insert(id, Kind::Quiet);
    }

    pub fn kind(&self, id: u32) -> Option<Kind> {
        self.kinds.get(&id).copied()
    }

    pub fn forget(&mut self, id: u32) {
        if self.kinds.remove(&id).is_some() && id < 0xFF00_0000 {
            self.free.push(id);
        }
    }

    pub fn send(&mut self, id: u32, op: u16, args: impl IntoIterator<Item = Arg<'static>>) {
        self.send_with(id, op, args)
    }

    pub fn send_with<'a>(&mut self, id: u32, op: u16, args: impl IntoIterator<Item = Arg<'a>>) {
        #[cfg(debug_assertions)]
        if std::env::var_os("WAYLAND_DEBUG").is_some() {
            eprintln!("-> {:?}#{id}.{op}", self.kinds.get(&id));
        }
        let start = self.out.len();
        self.out.extend(id.to_ne_bytes());
        self.out.extend([0; 4]);
        for a in args {
            match a {
                Arg::U(v) => self.out.extend(v.to_ne_bytes()),
                Arg::I(v) => self.out.extend(v.to_ne_bytes()),
                Arg::F(v) => self.out.extend(((v * 256.0).round() as i32).to_ne_bytes()),
                Arg::S(s) => {
                    self.out.extend((s.len() as u32 + 1).to_ne_bytes());
                    self.out.extend(s.as_bytes());
                    self.out.push(0);
                    while !(self.out.len() - start).is_multiple_of(4) {
                        self.out.push(0);
                    }
                }
                Arg::Fd(f) => self.out_fds.push(f),
            }
        }
        let head = ((self.out.len() - start) as u32) << 16 | op as u32;
        self.out[start + 4..start + 8].copy_from_slice(&head.to_ne_bytes());
        // File descriptors travel with their own message, a few at a time.
        if !self.out_fds.is_empty() || self.out.len() > 32 * 1024 {
            let _ = self.flush();
        }
    }

    pub fn flush(&mut self) -> Result<()> {
        let mut at = 0;
        while at < self.out.len() {
            let n = self.send_part(at)?;
            self.out_fds.clear();
            at += n;
        }
        self.out.clear();
        Ok(())
    }

    fn send_part(&self, at: usize) -> Result<usize> {
        let fds: Vec<RawFd> = self.out_fds.iter().map(|f| f.as_raw_fd()).collect();
        send_fds(self.sock.as_raw_fd(), &self.out[at..], &fds)
    }

    /// Take what has arrived; waits for something when `wait` is set.
    pub fn read(&mut self, wait: bool) -> Result<()> {
        let mut data = [0u8; 16 * 1024];
        loop {
            let flags = if wait && self.buf.is_empty() { 0 } else { libc::MSG_DONTWAIT };
            let n = match read_fds(self.sock.as_raw_fd(), &mut data, flags, &mut self.fds) {
                Ok(0) => return Err("the desktop closed the connection".into()),
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            };
            self.buf.extend(&data[..n]);
            if n < data.len() {
                return Ok(());
            }
        }
    }

    pub fn next(&mut self) -> Option<Ev> {
        let word = |i: usize| self.buf.get(i..i + 4).map(|b| u32::from_ne_bytes(b.try_into().unwrap()));
        let (id, head) = (word(0)?, word(4)?);
        let size = (head >> 16) as usize;
        if size < 8 || self.buf.len() < size {
            return None;
        }
        let body = self.buf[8..size].to_vec();
        self.buf.drain(..size);
        Some(Ev { id, op: head as u16, body, at: 0 })
    }

    pub fn take_fd(&mut self) -> Option<OwnedFd> {
        self.fds.pop_front()
    }
}

/// Read from a socket, with the open files that travel along.
pub fn read_fds(sock: RawFd, data: &mut [u8], flags: i32, fds: &mut VecDeque<OwnedFd>) -> std::io::Result<usize> {
    let mut ctl = [0u64; 32];
    let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
    unsafe {
        let mut m: libc::msghdr = std::mem::zeroed();
        m.msg_iov = &mut iov;
        m.msg_iovlen = 1;
        m.msg_control = ctl.as_mut_ptr().cast();
        m.msg_controllen = size_of_val(&ctl) as _;
        let n = libc::recvmsg(sock, &mut m, libc::MSG_CMSG_CLOEXEC | flags);
        if n < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut c = libc::CMSG_FIRSTHDR(&m);
        while n > 0 && !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let count = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<RawFd>();
                let p = libc::CMSG_DATA(c).cast::<RawFd>();
                for i in 0..count {
                    fds.push_back(OwnedFd::from_raw_fd(p.add(i).read_unaligned()));
                }
            }
            c = libc::CMSG_NXTHDR(&m, c);
        }
        Ok(n as usize)
    }
}

/// Write to a socket, open files travelling along. Returns how much went.
pub fn send_fds(sock: RawFd, data: &[u8], fds: &[RawFd]) -> Result<usize> {
    let mut iov = libc::iovec { iov_base: data.as_ptr() as *mut _, iov_len: data.len() };
    let mut ctl = [0u64; 16];
    unsafe {
        let mut m: libc::msghdr = std::mem::zeroed();
        m.msg_iov = &mut iov;
        m.msg_iovlen = 1;
        if !fds.is_empty() {
            let bytes = size_of_val(fds) as u32;
            m.msg_control = ctl.as_mut_ptr().cast();
            m.msg_controllen = libc::CMSG_SPACE(bytes) as _;
            let c = libc::CMSG_FIRSTHDR(&m);
            (*c).cmsg_level = libc::SOL_SOCKET;
            (*c).cmsg_type = libc::SCM_RIGHTS;
            (*c).cmsg_len = libc::CMSG_LEN(bytes) as _;
            std::ptr::copy_nonoverlapping(fds.as_ptr(), libc::CMSG_DATA(c).cast::<RawFd>(), fds.len());
        }
        let n = libc::sendmsg(sock, &m, libc::MSG_NOSIGNAL);
        if n <= 0 { Err(std::io::Error::last_os_error().into()) } else { Ok(n as usize) }
    }
}

/// Memory a compositor can look into.
pub struct Shared {
    pub ptr: *mut u32,
    pub bytes: usize,
}

impl Shared {
    pub fn new(bytes: usize) -> Result<(Shared, OwnedFd)> {
        unsafe {
            let fd = libc::memfd_create(c"jie".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let fd = OwnedFd::from_raw_fd(fd);
            if libc::ftruncate(fd.as_raw_fd(), bytes as libc::off_t) != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let p = libc::mmap(std::ptr::null_mut(), bytes, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd.as_raw_fd(), 0);
            if p == libc::MAP_FAILED {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok((Shared { ptr: p.cast(), bytes }, fd))
        }
    }

    #[allow(clippy::mut_from_ref)]
    pub fn px(&self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.bytes / 4) }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr.cast(), self.bytes);
        }
    }
}
