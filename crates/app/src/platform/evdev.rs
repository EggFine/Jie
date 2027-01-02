//! Mouse buttons and keys as the kernel sees them, for Wayland, where no program sees what goes
//! to another. Only who belongs to the group "input" may look there.

use crate::platform::wayland;
use crate::platform::xkb::Keyboard;
use crate::platform::{Hands, Held, Result};
use jie_core::input::{Key, Mods};
use jie_core::ui::tr;
use std::ffi::c_ulong;
use std::fs::File;
use std::os::fd::AsRawFd;

/// Which keys are down: one bit for each.
const DOWN: c_ulong = 0x8060_4518;
const BYTES: usize = 96;

pub struct Looker {
    all: Vec<File>,
    keys: Keyboard,
}

fn down(f: &File) -> Option<[u8; BYTES]> {
    let mut b = [0; BYTES];
    (unsafe { libc::ioctl(f.as_raw_fd(), DOWN as _, b.as_mut_ptr()) } >= 0).then_some(b)
}

pub fn hands() -> Result<Looker> {
    let all: Vec<File> = (0..64).filter_map(|n| File::open(format!("/dev/input/event{n}")).ok()).filter(|f| down(f).is_some()).collect();
    if all.is_empty() {
        return Err(tr(
            "Wayland 上要先让你看得见键盘：运行 sudo usermod -aG input $USER，再重新登录",
            "On Wayland, run sudo usermod -aG input $USER and log in again to show clicks and keys",
        )
        .into());
    }
    Ok(Looker { all, keys: wayland::keyboard().unwrap_or_else(|_| Keyboard::new()) })
}

impl Hands for Looker {
    fn look(&mut self) -> Held {
        let mut b = [0u8; BYTES];
        // Every keyboard and mouse at once.
        for d in self.all.iter().filter_map(down) {
            b.iter_mut().zip(d).for_each(|(a, d)| *a |= d);
        }
        let on = |k: usize| b[k / 8] >> (k % 8) & 1 == 1;
        let any = |k: &[usize]| k.iter().any(|k| on(*k));
        const HELD: [usize; 8] = [29, 97, 42, 54, 56, 100, 125, 126];
        let mods = Mods { ctrl: any(&HELD[..2]), shift: any(&HELD[2..4]), alt: any(&HELD[4..6]) };
        let plain = |k: &usize| on(*k) && !HELD.contains(k);
        let keys = (1..256).filter(plain).map(|k| self.keys.key(k as u32)).filter(|k| !matches!(k, Key::Shift | Key::Alt | Key::Other)).collect();
        Held { at: None, main: on(0x110), other: any(&[0x111, 0x112]), mods, meta: any(&HELD[6..]), keys }
    }
}
