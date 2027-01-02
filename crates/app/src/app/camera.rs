//! The small window with the camera, which is filmed like everything else on the screen. The
//! camera runs in a process of its own, so that the system sees it off as soon as it is.

use super::*;
use crate::platform::{Lens, film};
use jie_core::film::{Bubble, Glass, SIDES};
use std::io::{BufRead, Write};
use std::process::{Child, ChildStdin};
use std::sync::Mutex;
use std::time::Duration;

// ---- the process ---------------------------------------------------------------------------

/// A picture of our own, to try things out where there is no camera.
#[cfg(debug_assertions)]
struct Nobody(std::time::Instant);

#[cfg(debug_assertions)]
impl Lens for Nobody {
    fn look(&mut self) -> Result<Image> {
        std::thread::sleep(Duration::from_millis(33));
        let t = self.0.elapsed().as_secs_f32();
        let mut i = Image::filled(640, 480, 0xFF3E_5C76);
        let mut c = Canvas::on(&mut i, pt(0, 0));
        let x = 320.0 + (t * 2.0).sin() * 40.0;
        c.circle(x, 470.0, 170.0, 0xFF74_8CAB);
        c.circle(x, 210.0, 100.0, 0xFFF0_D5B8);
        c.circle(x - 60.0, 195.0, 12.0, 0xFF1D_2D44);
        c.circle(x + 40.0, 195.0, 12.0, 0xFF1D_2D44);
        c.fill_rect(rect(20, 20, 80, 30), 0xFFE5_484D);
        Ok(i)
    }
}

/// `lens SIDE SQUARE MIRROR SCALE`: pictures, ready to be shown, until nobody listens any
/// more. New orders of the same kind come in as lines.
pub fn serve(words: &[&str]) -> Result<()> {
    fn read(w: &[&str]) -> Option<(i32, bool, bool, f32)> {
        let [side, square, mirror, scale] = w else { return None };
        Some((side.parse().ok().filter(|s| (16..4000).contains(s))?, *square == "1", *mirror == "1", scale.parse().ok()?))
    }
    let now = Arc::new(Mutex::new(read(words).ok_or("no such window")?));
    let next = now.clone();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(|l| l.ok()) {
            if let Some(n) = read(&l.split(' ').collect::<Vec<_>>()) {
                *next.lock().unwrap() = n;
            }
        }
        std::process::exit(0);
    });
    #[cfg(debug_assertions)]
    let nobody = std::env::var_os("JIE_TONE").map(|_| Box::new(Nobody(std::time::Instant::now())) as Box<dyn Lens>);
    #[cfg(not(debug_assertions))]
    let nobody: Option<Box<dyn Lens>> = None;
    let mut lens = nobody.map_or_else(film::lens, Ok)?;
    let (mut made, mut glass) = ((0, false, 0.0), Glass::new(16, false, 1.0));
    let mut out = std::io::stdout().lock();
    loop {
        let pic = lens.look()?;
        let (side, square, mirror, scale) = *now.lock().unwrap();
        if made != (side, square, scale) {
            (made, glass) = ((side, square, scale), Glass::new(side, square, scale));
        }
        apart::send(&glass.show(&pic, mirror), &mut out)?;
        out.flush()?;
    }
}

// ---- the window ----------------------------------------------------------------------------

pub struct Camera {
    number: u32,
    child: Child,
    to: ChildStdin,
    win: Option<WinId>,
    r: Rect,
    /// The newest picture, and the one that is shown.
    next: Arc<Mutex<Option<Image>>>,
    pic: Option<Image>,
    grab: Option<(Point, Rect)>,
}

pub enum LensNews {
    /// There is a new picture to fetch.
    Pic,
    /// It has ended, perhaps with a reason.
    End(String),
}

impl Camera {
    pub fn win(&self) -> Option<WinId> {
        self.win
    }

    pub fn rect(&self) -> Rect {
        self.r
    }
}

fn order(b: &Bubble, side: i32, scale: f32) -> String {
    format!("{side} {} {} {scale}", b.square as u8, b.mirror as u8)
}

impl App {
    pub(super) fn open_camera(&mut self, b: &mut dyn Backend) {
        let Some(f) = self.filming.as_mut().filter(|f| f.camera.is_none()) else { return };
        let (look, scale) = (f.view.film.bubble, f.view.scale);
        let r = look.rect(f.area, scale);
        let words = order(&look, r.w, scale);
        let started = apart::start(&[&["lens"], &words.split(' ').collect::<Vec<_>>()[..]].concat());
        let Ok(mut child) = started else { return };
        let (Some(to), Some(mut from)) = (child.stdin.take(), child.stdout.take()) else { return };
        self.films += 1;
        let (number, next) = (self.films, Arc::new(Mutex::new(None)));
        f.camera = Some(Camera { number, child, to, win: None, r, next: next.clone(), pic: None, grab: None });
        let (tx, wake) = (self.found.0.clone(), b.waker());
        self.spawn(move || {
            // What went wrong is said where pictures would be.
            let mut first = [0u8; 8];
            let mut said = Vec::new();
            loop {
                let mut n = 0;
                while n < 8 {
                    match from.read(&mut first[n..]) {
                        Ok(k) if k > 0 => n += k,
                        _ => break,
                    }
                }
                let small = |i: usize| u32::from_le_bytes([first[i], first[i + 1], first[i + 2], first[i + 3]]) < 1 << 14;
                if n < 8 || !small(0) || !small(4) {
                    said.extend(&first[..n]);
                    let _ = from.read_to_end(&mut said);
                    break;
                }
                let Ok(img) = apart::take(&mut (&first[..]).chain(&mut from)) else { break };
                // Whoever is slow sees only the newest.
                let new = next.lock().unwrap().replace(img).is_none();
                if new {
                    if tx.send(Found::Lens(number, LensNews::Pic)).is_err() {
                        return;
                    }
                    wake();
                }
            }
            let _ = tx.send(Found::Lens(number, LensNews::End(String::from_utf8_lossy(&said).trim().into())));
            wake();
        });
    }

    pub(super) fn close_camera(&mut self, b: &mut dyn Backend) {
        if let Some(c) = self.filming.as_mut().and_then(|f| f.camera.take()) {
            self.end_camera(b, c);
        }
    }

    pub(super) fn end_camera(&mut self, b: &mut dyn Backend, c: Camera) {
        c.win.into_iter().for_each(|w| b.close(w));
        drop(c.to);
        let mut child = c.child;
        self.spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let _ = child.kill();
            let _ = child.wait();
        });
    }

    pub(super) fn lens_news(&mut self, b: &mut dyn Backend, number: u32, n: LensNews) {
        let Some(c) = self.filming.as_mut().and_then(|f| f.camera.as_mut()).filter(|c| c.number == number) else { return };
        match n {
            LensNews::Pic => {
                let Some(pic) = c.next.lock().unwrap().take() else { return };
                c.pic = Some(pic);
                if c.win.is_none()
                    && let Ok(w) = b.open(Role::Ghost, c.r)
                {
                    b.click_through(w, false);
                    b.cursor(w, Cursor::Move);
                    c.win = Some(w);
                    if !std::mem::replace(&mut self.config.seen_camera, true) {
                        store::save(&self.config);
                        let text = tr(
                            "摄像头小窗：拖动换位置，滚轮改大小，双击变方，右键左右翻转",
                            "Camera: drag to move, wheel to resize, double-click for a square, right-click to flip",
                        );
                        self.tell(b, Icon::Webcam, text);
                    }
                }
                self.paint_camera(b);
            }
            LensNews::End(why) => {
                self.close_camera(b);
                let why = if why.is_empty() { tr("摄像头停了", "The camera stopped").into() } else { why };
                self.tell(b, Icon::Close, &why);
                if let Some(f) = self.filming.as_mut() {
                    f.view.film.camera = false;
                }
                self.show_bar(b);
            }
        }
    }

    fn paint_camera(&mut self, b: &mut dyn Backend) {
        let Some(c) = self.filming.as_ref().and_then(|f| f.camera.as_ref()) else { return };
        let (Some(w), Some(pic)) = (c.win, &c.pic) else { return };
        let fits = (pic.w, pic.h) == (c.r.w, c.r.h);
        let pic = if fits { None } else { Some(pic.resized(c.r.w, c.r.h)) }.map_or(std::borrow::Cow::Borrowed(pic), std::borrow::Cow::Owned);
        let r = c.r;
        b.paint(w, &[r], &mut |c| c.blit(&pic, pt(r.x, r.y)));
    }

    /// The area has moved, and the window in it.
    pub(super) fn move_camera(&mut self, b: &mut dyn Backend, d: Point) {
        if let Some(c) = self.filming.as_mut().and_then(|f| f.camera.as_mut()) {
            c.r = c.r.offset(d.x, d.y);
            c.win.into_iter().for_each(|w| b.place(w, c.r));
        }
    }

    pub(super) fn camera_input(&mut self, b: &mut dyn Backend, i: Input) {
        let Some(f) = &mut self.filming else { return };
        let Some(c) = &mut f.camera else { return };
        let Some(win) = c.win else { return };
        let (look, scale, area) = (&mut f.view.film.bubble, f.view.scale, f.area);
        let old = (c.r, look.square, look.mirror);
        match i {
            Input::Down { at, button: Button::Left, clicks, .. } => {
                if clicks == 2 {
                    look.square ^= true;
                } else {
                    c.grab = Some((at, c.r));
                }
            }
            Input::Down { button: Button::Right, .. } => look.mirror ^= true,
            Input::Move(p, _) => {
                let Some((from, r)) = c.grab else { return };
                let d = p - from;
                let x = (r.x + d.x).clamp(area.x, area.right() - r.w);
                let y = (r.y + d.y).clamp(area.y, area.bottom() - r.h);
                if (x, y) != (c.r.x, c.r.y) {
                    c.r = rect(x, y, r.w, r.h);
                    b.place(win, c.r);
                }
                return;
            }
            Input::Up { button: Button::Left, .. } => {
                if c.grab.take().is_none() {
                    return;
                }
                look.moved(c.r, area);
            }
            Input::Wheel { steps, .. } => {
                look.side = (look.side as i32 + (steps * 16.0) as i32).clamp(SIDES.0 as i32, SIDES.1 as i32) as u16;
                let side = look.rect(area, scale).w;
                let m = c.r.center();
                let x = (m.x - side / 2).clamp(area.x, area.right() - side);
                let y = (m.y - side / 2).clamp(area.y, area.bottom() - side);
                c.r = rect(x, y, side, side);
                look.moved(c.r, area);
            }
            _ => return,
        }
        if (c.r, look.square, look.mirror) != old {
            let _ = writeln!(c.to, "{}", order(look, c.r.w, scale)).and_then(|_| c.to.flush());
            if c.r != old.0 {
                b.place(win, c.r);
                self.paint_camera(b);
            }
        }
        if let Some(f) = &self.filming {
            self.config.film.bubble = f.view.film.bubble;
            store::save(&self.config);
        }
    }
}
