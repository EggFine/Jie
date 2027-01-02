//! Recording as its user sees it: the frame, the bar, what appears over the picture. The work
//! itself is done by another process, see `take`.

use super::*;
use crate::platform::Spec;
use jie_core::film::{self, Bar, BarCmd, LASTS, SPEEDS, Sketch, Stage};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin};
use std::time::{Duration, Instant};

/// How often to look after windows, rings and keys, in milliseconds.
const TICK: u32 = 33;

pub struct Filming {
    /// Messages of an earlier recorder carry another one.
    number: u32,
    pub area: Rect,
    about: About,
    /// The window that is recorded, and where the area begins in it.
    window: Option<(u64, Point)>,
    /// When it was seen moving, while the frame is out of the way for that.
    moving: Option<Instant>,
    marks: Vec<WinId>,
    pub bar: Option<(WinId, Rect)>,
    /// Where the bar was pulled to, by its middle, and what is being pulled.
    spot: Option<Point>,
    grab: Option<(Point, Rect)>,
    pub view: Bar,
    recorder: Option<(Child, ChildStdin)>,
    hands: Option<Child>,
    /// Hears how loud the microphone is before anything is recorded.
    ears: Option<(u32, Child)>,
    file: PathBuf,
    /// Seconds still to count, and since when.
    count: Option<(WinId, Rect, u8, Instant)>,
    /// Begin anew once the last one is gone.
    again: bool,
    ring: Option<Ring>,
    keys: Option<(WinId, Instant)>,
    board: Option<(WinId, Sketch)>,
    /// Where the pointer was last.
    hand: Option<Point>,
    pub camera: Option<Camera>,
    /// It had to end because the disk is nearly full.
    full: bool,
}

struct Ring {
    win: WinId,
    at: Point,
    other: bool,
    /// Since when nobody presses any more.
    gone: Option<Instant>,
}

/// The last while, kept in memory until someone wants it.
pub struct Replay {
    number: u32,
    child: Child,
    to: ChildStdin,
    about: About,
    size: (i32, i32),
}

impl Filming {
    pub fn bar_win(&self) -> Option<WinId> {
        self.bar.map(|b| b.0)
    }

    pub fn count_win(&self) -> Option<WinId> {
        self.count.map(|c| c.0)
    }

    pub fn board_win(&self) -> Option<WinId> {
        self.board.as_ref().map(|b| b.0)
    }

    fn whole(&self, screen: &Rect) -> bool {
        self.area.w >= screen.w && self.area.h >= screen.h
    }
}

fn strips(area: Rect, w: i32) -> [Rect; 4] {
    let o = area.grow(w);
    [rect(o.x, o.y, o.w, w), rect(o.x, area.bottom(), o.w, w), rect(o.x, area.y, w, area.h), rect(area.right(), area.y, w, area.h)]
}

impl App {
    pub(super) fn begin_film(&mut self, b: &mut dyn Backend, area: Rect, about: About, window: Option<WinInfo>) {
        if self.filming.is_some() {
            return;
        }
        let area = rect(area.x, area.y, area.w & !1, area.h & !1);
        if area.w < 32 || area.h < 32 {
            return self.tell(b, Icon::Close, tr("选大一点的区域再录", "Choose a larger area first"));
        }
        let scale = b.screen_at(area.center()).1;
        let view = Bar {
            scale,
            film: self.config.film.clone(),
            stage: Stage::Ready,
            area: (area.w, area.h),
            at: 0,
            bytes: 0,
            loud: [0; 2],
            drawing: None,
            hover: None,
        };
        let window = window.filter(|w| area.intersect(&w.rect.grow(1)) == area);
        let mut f = Filming {
            number: 0,
            area,
            about,
            window: window.map(|w| (w.id, pt(area.x - w.rect.x, area.y - w.rect.y))),
            moving: None,
            marks: Vec::new(),
            bar: None,
            spot: None,
            grab: None,
            view,
            recorder: None,
            hands: None,
            ears: None,
            file: PathBuf::new(),
            count: None,
            again: false,
            ring: None,
            keys: None,
            board: None,
            hand: None,
            camera: None,
            full: false,
        };
        for r in strips(area, (3.0 * scale) as i32) {
            if let Ok(id) = b.open(Role::Mark, r) {
                b.leave_out(id);
                b.paint(id, &[r], &mut |c| c.fill_rect(r, film::RED));
                f.marks.push(id);
            }
        }
        self.filming = Some(f);
        self.show_bar(b);
        if self.config.film.camera {
            self.open_camera(b);
        }
        self.listen_in(b);
        b.after(TICK, T_FILM);
    }

    /// Open the bar where it belongs, or put it there if it is open.
    pub(super) fn show_bar(&mut self, b: &mut dyn Backend) {
        let Some(f) = &mut self.filming else { return };
        let (w, h) = f.view.size();
        let (screen, scale) = b.screen_at(f.area.center());
        let gap = (12.0 * scale) as i32;
        let x = (f.area.center().x - w / 2).clamp(screen.x + gap, (screen.right() - w - gap).max(screen.x + gap));
        let y = if let Some(p) = f.spot {
            let (screen, _) = b.screen_at(p);
            let r = rect(p.x - w / 2, p.y - h / 2, w, h).clamp_into(&screen);
            return self.put_bar(b, r);
        } else if f.area.bottom() + gap + h <= screen.bottom() {
            f.area.bottom() + gap
        } else if f.area.y - gap - h >= screen.y {
            f.area.y - gap - h
        } else {
            screen.bottom() - h - gap * 2
        };
        self.put_bar(b, rect(x, y, w, h));
    }

    fn put_bar(&mut self, b: &mut dyn Backend, r: Rect) {
        let Some(f) = &mut self.filming else { return };
        match f.bar {
            Some((id, old)) => {
                if old != r {
                    f.bar = Some((id, r));
                    b.place(id, r);
                }
            }
            None => {
                if let Ok(id) = b.open(Role::Panel, r) {
                    b.leave_out(id);
                    f.bar = Some((id, r));
                    self.paint_bar(b);
                    // Until it records, the keys are for the bar.
                    if self.filming.as_ref().is_some_and(|f| f.view.stage == Stage::Ready) {
                        b.focus(id, true);
                    }
                    return;
                }
            }
        }
        self.paint_bar(b);
    }

    pub(super) fn paint_bar(&mut self, b: &mut dyn Backend) {
        if let Some(f) = &self.filming
            && let Some((id, r)) = f.bar
        {
            let (fonts, ring) = (self.fonts.clone(), self.ringed(id));
            b.paint(id, &[r], &mut |c| {
                f.view.paint(c, &fonts);
                ring(c);
            });
        }
    }

    pub(super) fn bar_input(&mut self, b: &mut dyn Backend, i: Input) {
        let Some(f) = &mut self.filming else { return };
        let Some((id, r)) = f.bar else { return };
        match i {
            Input::Move(p, _) => {
                if let Some((from, old)) = f.grab {
                    let d = p - from;
                    let (screen, _) = b.screen_at(p);
                    let to = old.offset(d.x, d.y).clamp_into(&screen);
                    // Not into the picture, where it cannot be left out of it.
                    if f.view.stage != Stage::Ready && to.intersects(&f.area) && !b.leave_out(id) {
                        return;
                    }
                    f.spot = Some(to.center());
                    return self.put_bar(b, to);
                }
                let h = f.view.at(p - pt(r.x, r.y));
                if h != f.view.hover {
                    f.view.hover = h;
                    b.cursor(id, if h.is_some() { Cursor::Hand } else { Cursor::Move });
                    self.paint_bar(b);
                }
            }
            Input::Down { at, button: Button::Left, .. } => {
                if let Some(c) = f.view.at(at - pt(r.x, r.y)) {
                    self.bar_do(b, c);
                } else {
                    f.grab = Some((at, r));
                }
            }
            Input::Up { button: Button::Left, .. } => f.grab = None,
            Input::Key(Key::Enter, _) if f.view.stage == Stage::Ready => self.bar_do(b, BarCmd::Start),
            Input::Key(Key::Esc, _) if f.view.stage == Stage::Ready => self.bar_do(b, BarCmd::Close),
            _ => {}
        }
    }

    pub(super) fn bar_left(&mut self, b: &mut dyn Backend) {
        if let Some(f) = &mut self.filming
            && f.view.hover.take().is_some()
        {
            self.paint_bar(b);
        }
    }

    fn bar_do(&mut self, b: &mut dyn Backend, c: BarCmd) {
        let Some(f) = &mut self.filming else { return };
        let o = &mut f.view.film;
        match c {
            BarCmd::System => o.system ^= true,
            BarCmd::Mic => o.mic ^= true,
            BarCmd::Camera => o.camera ^= true,
            BarCmd::Clicks => o.clicks ^= true,
            BarCmd::Keys => o.keys ^= true,
            BarCmd::Pointer => o.pointer ^= true,
            BarCmd::Speed => {
                let n = SPEEDS.iter().position(|s| *s == o.fps).unwrap_or(0);
                o.fps = SPEEDS[(n + 1) % SPEEDS.len()];
            }
            BarCmd::Start => return self.count_down(b),
            BarCmd::Close => return self.drop_film(b),
            BarCmd::Pause => return self.pause_film(b),
            BarCmd::Again => {
                f.again = true;
                f.view.stage = Stage::Ending;
                self.order("drop");
            }
            BarCmd::Stop => return self.stop_film(b),
            BarCmd::Draw => return self.draw_film(b),
            BarCmd::Pen(_) | BarCmd::Ink | BarCmd::Undo | BarCmd::Wipe => {
                let Some((win, s)) = &mut f.board else { return };
                let gone = match c {
                    BarCmd::Pen(n) => {
                        s.nib = n;
                        None
                    }
                    BarCmd::Ink => {
                        s.next_ink();
                        None
                    }
                    BarCmd::Undo => s.undo(),
                    _ => s.wipe(),
                };
                f.view.drawing = Some((s.nib, s.ink));
                if let Some(r) = gone {
                    let (win, r) = (*win, r.intersect(&f.area));
                    self.paint_board(b, win, r);
                }
            }
        }
        if let Some(f) = &self.filming {
            if f.view.stage == Stage::Ready {
                self.config.film = f.view.film.clone();
                store::save(&self.config);
            }
            self.paint_bar(b);
        }
        if c == BarCmd::Camera {
            if self.config.film.camera { self.open_camera(b) } else { self.close_camera(b) }
        }
        if c == BarCmd::Mic {
            self.listen_in(b);
        }
    }

    /// Hear the microphone while it is chosen and nothing runs yet, and only then.
    fn listen_in(&mut self, b: &mut dyn Backend) {
        let Some(f) = &mut self.filming else { return };
        let on = f.view.film.mic && f.view.stage == Stage::Ready;
        if on == f.ears.is_some() {
            return;
        }
        f.view.loud = [0; 2];
        if let Some((_, mut c)) = f.ears.take() {
            self.spawn(move || {
                drop(c.stdin.take());
                let _ = c.wait();
            });
            return;
        }
        self.films += 1;
        let number = self.films;
        if let Ok(mut c) = apart::start(&["listen"])
            && let Some(from) = c.stdout.take()
        {
            f.ears = Some((number, c));
            self.listen(b, number, from);
        }
    }

    /// A press on the seconds that are still to count: enough waiting.
    pub(super) fn count_input(&mut self, b: &mut dyn Backend, i: Input) {
        if matches!(i, Input::Down { button: Button::Left, .. }) {
            self.start_recorder(b);
        }
    }

    // ---- beginning and ending -----------------------------------------------------------------

    fn count_down(&mut self, b: &mut dyn Backend) {
        let Some(f) = &mut self.filming else { return };
        if f.count.is_some() || f.recorder.is_some() {
            return;
        }
        (f.view.stage, f.view.hover) = (Stage::Soon, None);
        if let Some(id) = f.bar_win() {
            self.walk = None;
            b.focus(id, false);
        }
        self.listen_in(b);
        let Some(f) = &mut self.filming else { return };
        let (screen, scale) = b.screen_at(f.area.center());
        let n = f.view.film.count;
        // Where the bar can neither lie outside the picture nor be left out of it, it goes
        // away, as long as there is another way to stop.
        let hide = f.bar.is_some_and(|(id, r)| r.intersects(&f.area) && !b.leave_out(id)) && self.resident;
        if hide && let Some((id, _)) = f.bar.take() {
            b.close(id);
        }
        let whole = f.whole(&screen);
        if whole {
            f.marks.drain(..).for_each(|m| b.close(m));
        }
        let n = if hide { n.max(3) } else { n };
        if hide {
            let key = self.config.keys[JOBS.iter().position(|j| *j == Job::Record).unwrap_or(0)].map(|k| k.show());
            let text = match key {
                Some(k) => fill(tr("按 {0}，或点托盘图标，就录完", "Press {0} or the tray icon to finish"), &[&k]),
                None => tr("点一下托盘图标就录完", "Click the tray icon to finish").to_string(),
            };
            self.tell(b, Icon::Film, &text);
        }
        if self.filming.as_ref().is_some_and(|f| f.bar.is_some()) {
            self.show_bar(b);
        }
        if n == 0 {
            return self.start_recorder(b);
        }
        let Some(f) = &mut self.filming else { return };
        let side = film::count_size(scale).min(f.area.w).min(f.area.h);
        let r = rect(f.area.center().x - side / 2, f.area.center().y - side / 2, side, side);
        match b.open(Role::Ghost, r) {
            Ok(id) => {
                b.click_through(id, false);
                b.cursor(id, Cursor::Hand);
                f.count = Some((id, r, n, Instant::now()));
                self.paint_count(b);
            }
            Err(_) => self.start_recorder(b),
        }
    }

    fn paint_count(&mut self, b: &mut dyn Backend) {
        if let Some((id, r, n, _)) = self.filming.as_ref().and_then(|f| f.count) {
            let (f, scale) = (self.fonts.clone(), r.w as f32 / film::count_size(1.0) as f32);
            b.paint(id, &[r], &mut |c| film::paint_count(c, &f, n, scale));
        }
    }

    fn start_recorder(&mut self, b: &mut dyn Backend) {
        let Some(f) = &mut self.filming else { return };
        if let Some((id, ..)) = f.count.take() {
            b.close(id);
        }
        let o = &f.view.film;
        let without = f.marks.iter().copied().chain(f.bar.map(|b| b.0)).collect();
        let spec = Spec { area: Some(f.area), fps: o.fps as u32, pointer: o.pointer, system: o.system, mic: o.mic, hevc: o.hevc, without };
        f.file = store::new_film(&self.config, &f.about, (f.area.w, f.area.h), "mp4");
        self.films += 1;
        f.number = self.films;
        let (clicks, keys) = (o.clicks, o.keys);
        let file = f.file.clone();
        let started = self.start_take(b, &spec, &file, None);
        let Some(f) = &mut self.filming else { return };
        match started {
            Ok(r) => {
                f.recorder = Some(r);
                (f.view.at, f.view.bytes) = (0, 0);
                if clicks || keys {
                    let hands = self.start_hands(b);
                    if let Some(f) = &mut self.filming {
                        f.hands = hands;
                    }
                }
                self.paint_bar(b);
            }
            Err(e) => {
                self.drop_film(b);
                self.tell(b, Icon::Close, &e.to_string());
            }
        }
    }

    /// Start the process that records, and listen to it.
    fn start_take(&mut self, b: &mut dyn Backend, spec: &Spec, file: &Path, last: Option<u8>) -> Result<(Child, ChildStdin)> {
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut args = vec!["take".to_string()];
        args.extend(spec.to_args());
        args.push(file.display().to_string());
        args.extend(last.map(|l| l.to_string()));
        let mut child = apart::start(&args.iter().map(String::as_str).collect::<Vec<_>>())?;
        let (to, from) = (child.stdin.take().ok_or("no pipe")?, child.stdout.take().ok_or("no pipe")?);
        self.listen(b, self.films, from);
        Ok((child, to))
    }

    fn listen(&mut self, b: &dyn Backend, number: u32, from: std::process::ChildStdout) {
        let (tx, wake) = (self.found.0.clone(), b.waker());
        self.spawn(move || {
            for l in BufReader::new(from).lines().map_while(|l| l.ok()) {
                if tx.send(Found::Film(number, l)).is_err() {
                    return;
                }
                wake();
            }
            let _ = tx.send(Found::Film(number, "end".into()));
            wake();
        });
    }

    fn start_hands(&mut self, b: &mut dyn Backend) -> Option<Child> {
        let mut c = apart::start(&["hands"]).ok()?;
        self.listen(b, self.films, c.stdout.take()?);
        Some(c)
    }

    /// Say something to the recorder.
    fn order(&mut self, words: &str) {
        if let Some((_, to)) = self.filming.as_mut().and_then(|f| f.recorder.as_mut()) {
            let _ = writeln!(to, "{words}").and_then(|_| to.flush());
        }
    }

    fn pause_film(&mut self, b: &mut dyn Backend) {
        let Some(f) = &mut self.filming else { return };
        let paused = f.view.stage == Stage::Paused;
        f.view.stage = if paused { Stage::Running } else { Stage::Paused };
        self.order(if paused { "go" } else { "pause" });
        self.paint_bar(b);
        self.show_clock(b);
    }

    /// What the tray says: for how long something is recorded, or that nothing is.
    pub(super) fn show_clock(&mut self, b: &mut dyn Backend) {
        let clock = self.filming.as_ref().and_then(|f| match f.view.stage {
            Stage::Running => Some(film::clock(f.view.at)),
            Stage::Paused => Some(format!("{} {}", film::clock(f.view.at), tr("暂停了", "paused"))),
            _ => None,
        });
        let now = (clock, self.replay.is_some());
        if self.resident && now != self.clock {
            b.filming(now.0.as_deref(), now.1);
            self.clock = now;
        }
    }

    /// The shortcut, the tray icon: whatever comes next.
    pub(super) fn next_film(&mut self, b: &mut dyn Backend) {
        match self.filming.as_ref().map(|f| f.view.stage) {
            Some(Stage::Ready) => self.count_down(b),
            Some(Stage::Running | Stage::Paused) => self.stop_film(b),
            Some(Stage::Soon) => self.drop_film(b),
            Some(Stage::Ending) | None => {}
        }
    }

    pub(super) fn is_filming(&self) -> bool {
        self.filming.as_ref().is_some_and(|f| matches!(f.view.stage, Stage::Running | Stage::Paused))
    }

    fn stop_film(&mut self, b: &mut dyn Backend) {
        let Some(f) = &mut self.filming else { return };
        (f.view.stage, f.view.hover) = (Stage::Ending, None);
        self.order("stop");
        self.clear_air(b);
        if self.filming.as_ref().is_some_and(|f| f.bar.is_some()) {
            self.show_bar(b);
        }
    }

    fn drop_film(&mut self, b: &mut dyn Backend) {
        if let Some(id) = self.filming.as_ref().and_then(|f| f.bar_win()) {
            b.focus(id, false);
        }
        self.order("drop");
        self.close_film(b);
    }

    /// Everything over the picture goes.
    fn clear_air(&mut self, b: &mut dyn Backend) {
        let Some(f) = &mut self.filming else { return };
        if let Some(mut h) = f.hands.take() {
            let _ = h.kill();
            let _ = h.wait();
        }
        let wins = [f.ring.take().map(|r| r.win), f.keys.take().map(|k| k.0), f.board.take().map(|d| d.0), f.count.take().map(|c| c.0)];
        wins.into_iter().flatten().for_each(|w| b.close(w));
        f.view.drawing = None;
    }

    fn close_film(&mut self, b: &mut dyn Backend) {
        self.clear_air(b);
        self.close_camera(b);
        if let Some(f) = &mut self.filming {
            f.view.stage = Stage::Ending;
            self.listen_in(b);
        }
        let Some(f) = self.filming.take() else { return };
        self.show_clock(b);
        f.marks.into_iter().chain(f.bar.map(|b| b.0)).for_each(|w| b.close(w));
        if let Some((mut child, to)) = f.recorder {
            drop(to);
            self.spawn(move || _ = child.wait());
        }
    }

    // ---- what the recorder says ----------------------------------------------------------------

    pub(super) fn film_news(&mut self, b: &mut dyn Backend, number: u32, line: &str) {
        let (what, rest) = line.split_once(' ').unwrap_or((line, ""));
        if self.replay.as_ref().is_some_and(|r| r.number == number) {
            return self.replay_news(b, what, rest);
        }
        if let Some(f) = self.filming.as_mut().filter(|f| f.ears.as_ref().is_some_and(|e| e.0 == number)) {
            match what {
                "loud" => f.view.loud[1] = rest.parse().unwrap_or(0),
                // Better now than after everything was said.
                "deaf" => {
                    let text = rest.to_string();
                    return self.tell(b, Icon::Mic, &text);
                }
                _ => return,
            }
            return self.paint_bar(b);
        }
        let Some(f) = self.filming.as_mut().filter(|f| f.number == number) else { return };
        let mut n = rest.split(' ').map_while(|n| n.parse::<i32>().ok());
        match what {
            "at" => {
                let mut w = rest.split(' ');
                let mut next = || w.next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
                (f.view.at, f.view.bytes) = (next(), next());
                for l in w {
                    if let Some((name, v)) = l.split_once('=') {
                        f.view.loud[(name == "mic") as usize] = v.parse().unwrap_or(0);
                    }
                }
                if f.view.stage == Stage::Soon && f.view.at > 0 {
                    f.view.stage = Stage::Running;
                }
                self.paint_bar(b);
                self.show_clock(b);
            }
            "done" => {
                let (file, about, area, full) = (PathBuf::from(rest), f.about.clone(), f.area, f.full);
                self.close_film(b);
                self.film_done(b, file, about, Some(area));
                if full {
                    let text = tr("磁盘快满了，录到这里就停了，已经存好", "The disk is nearly full: the recording stopped here and is saved");
                    self.tell(b, Icon::Film, text);
                }
            }
            "full" => {
                f.full = true;
                self.stop_film(b);
            }
            "note" => {
                let text = format!("{rest}{}", tr("，这次不录它", ": recording without it"));
                self.tell(b, Icon::Film, &text);
            }
            "gone" => {
                let again = std::mem::take(&mut f.again);
                f.recorder = None;
                if again {
                    self.clear_air(b);
                    self.count_down(b);
                }
            }
            "no" => {
                let text = rest.to_string();
                self.close_film(b);
                self.tell(b, Icon::Close, &text);
            }
            "end" if f.recorder.as_mut().is_some_and(|r| !matches!(r.0.try_wait(), Ok(None))) => {
                let (file, about, area) = (f.file.clone(), f.about.clone(), f.area);
                self.close_film(b);
                if file.exists() {
                    self.film_done(b, file, about, Some(area));
                    self.tell(b, Icon::Close, tr("录制意外停了，录到的部分已经存好", "The recording stopped by itself; what there was is saved"));
                } else {
                    self.tell(b, Icon::Close, tr("录制意外停了", "The recording stopped by itself"));
                }
            }
            "down" | "down-other" | "up" | "at-hand" => {
                if let (Some(x), Some(y)) = (n.next(), n.next()) {
                    f.hand = Some(pt(x, y));
                }
                let down = what.starts_with("down");
                if let Some(p) = f.hand
                    && (!down || f.view.film.clicks)
                {
                    self.ring_at(b, p, down.then_some(what == "down-other"));
                }
                if what == "up"
                    && let Some(r) = self.filming.as_mut().and_then(|f| f.ring.as_mut())
                {
                    r.gone = Some(Instant::now());
                }
            }
            "hand" => {
                if let (Some(x), Some(y)) = (n.next(), n.next()) {
                    f.hand = Some(pt(x, y));
                    if f.ring.as_ref().is_some_and(|r| r.gone.is_none()) {
                        self.ring_at(b, pt(x, y), None);
                    }
                }
            }
            // Clicks are shown where they can be; keys somebody has asked for.
            "blind" if f.view.film.keys => {
                let text = rest.to_string();
                self.tell(b, Icon::Close, &text);
            }
            "key" if f.view.film.keys => {
                let text = rest.to_string();
                self.show_keys(b, &text);
            }
            _ => {}
        }
    }

    fn film_done(&mut self, b: &mut dyn Backend, file: PathBuf, about: About, area: Option<Rect>) {
        self.open_cutter(b, file, about, area, true);
    }

    // ---- over the picture --------------------------------------------------------------------------

    /// A ring at the pointer: a new one, or the one there is, moved.
    fn ring_at(&mut self, b: &mut dyn Backend, at: Point, new: Option<bool>) {
        let Some(f) = &mut self.filming else { return };
        let scale = f.view.scale;
        let room = film::ring_room(scale);
        let r = rect(at.x - room, at.y - room, room * 2, room * 2);
        if let Some(other) = new {
            if f.view.drawing.is_some()
                || f.bar.is_some_and(|b| b.1.contains(at))
                || f.camera.as_ref().is_some_and(|c| c.rect().contains(at))
                || !f.area.contains(at)
            {
                return;
            }
            if let Some(old) = f.ring.take() {
                b.close(old.win);
            }
            let Ok(win) = b.open(Role::Ghost, r) else { return };
            f.ring = Some(Ring { win, at, other, gone: None });
        } else if let Some(k) = &mut f.ring {
            if k.at != at && k.gone.is_none() {
                k.at = at;
                b.place(k.win, r);
            }
        } else {
            return;
        }
        self.paint_ring(b);
    }

    fn paint_ring(&mut self, b: &mut dyn Backend) {
        let Some(f) = &self.filming else { return };
        let Some(k) = &f.ring else { return };
        let (at, other, scale, room) = (k.at, k.other, f.view.scale, film::ring_room(f.view.scale));
        let t = k.gone.filter(|_| !ui::still()).map_or(0.0, |g| g.elapsed().as_secs_f32() / 0.3).min(1.0);
        b.paint(k.win, &[rect(at.x - room, at.y - room, room * 2, room * 2)], &mut |c| film::ring(c, at, scale, t, other));
    }

    fn show_keys(&mut self, b: &mut dyn Backend, text: &str) {
        let fonts = self.fonts.clone();
        let Some(f) = &mut self.filming else { return };
        let scale = f.view.scale;
        let (w, h) = film::keys_size(&fonts, text, scale);
        let r = rect(f.area.center().x - w / 2, f.area.bottom() - h - (26.0 * scale) as i32, w, h);
        // A new window each time: its size changes, and it must not be seen changing.
        let Ok(win) = b.open(Role::Ghost, r) else { return };
        b.paint(win, &[r], &mut |c| film::paint_keys(c, &fonts, text, scale));
        if let Some((old, _)) = f.keys.replace((win, Instant::now())) {
            b.close(old);
        }
    }

    fn draw_film(&mut self, b: &mut dyn Backend) {
        let Some(f) = &mut self.filming else { return };
        match (&f.board, f.view.drawing) {
            (Some((win, s)), Some(_)) => {
                f.view.drawing = None;
                b.click_through(*win, true);
                if s.is_empty() {
                    b.close(*win);
                    f.board = None;
                }
            }
            (Some((win, s)), None) => {
                f.view.drawing = Some((s.nib, s.ink));
                b.click_through(*win, false);
                b.cursor(*win, Cursor::Cross);
            }
            (None, _) => {
                let s = Sketch::new(f.view.scale);
                let Ok(win) = b.open(Role::Ghost, f.area) else { return };
                b.click_through(win, false);
                b.cursor(win, Cursor::Cross);
                f.view.drawing = Some((s.nib, s.ink));
                f.board = Some((win, s));
            }
        }
        if let Some((win, _)) = f.board {
            let all = f.area;
            self.paint_board(b, win, all);
        }
        self.show_bar(b);
    }

    fn paint_board(&mut self, b: &mut dyn Backend, win: WinId, r: Rect) {
        let fonts = self.fonts.clone();
        if let Some(f) = &self.filming
            && let Some((_, s)) = &f.board
        {
            let holds = f.view.drawing.is_some();
            b.paint(win, &[r], &mut |c| s.paint(c, &fonts, holds));
        }
    }

    pub(super) fn board_input(&mut self, b: &mut dyn Backend, i: Input) {
        let Some(f) = &mut self.filming else { return };
        let Some((win, s)) = &mut f.board else { return };
        if let Some(r) = s.input(&i) {
            let (win, r) = (*win, r.intersect(&f.area));
            self.paint_board(b, win, r);
        }
    }

    // ---- as time goes by ----------------------------------------------------------------------------

    pub(super) fn film_tick(&mut self, b: &mut dyn Backend) {
        let Some(f) = &mut self.filming else { return };
        b.after(TICK, T_FILM);
        if let Some((_, _, n, since)) = &mut f.count
            && since.elapsed() >= Duration::from_secs(1)
        {
            *n -= 1;
            *since = Instant::now();
            let n = *n;
            if n == 0 {
                self.start_recorder(b);
            } else {
                self.paint_count(b);
            }
            return;
        }
        if let Some(k) = f.ring.as_ref().and_then(|r| r.gone) {
            if k.elapsed() > Duration::from_millis(300) {
                f.ring.take().into_iter().for_each(|r| b.close(r.win));
            } else {
                self.paint_ring(b);
            }
        }
        let Some(f) = &mut self.filming else { return };
        if f.keys.is_some_and(|k| k.1.elapsed() > Duration::from_millis(1400)) {
            f.keys.take().into_iter().for_each(|k| b.close(k.0));
        }
        self.follow_window(b);
    }

    fn follow_window(&mut self, b: &mut dyn Backend) {
        let Some(f) = &mut self.filming else { return };
        let Some((id, off)) = f.window else { return };
        let Some(r) = b.window(id) else { return };
        let to = pt(r.x + off.x, r.y + off.y);
        let still = to == pt(f.area.x, f.area.y);
        if still && f.moving.is_none_or(|m| m.elapsed() < Duration::from_millis(200)) {
            return;
        }
        let d = to - pt(f.area.x, f.area.y);
        f.area = f.area.offset(d.x, d.y);
        // Where the frame cannot be left out of the picture, it must not lag into it.
        let away = !still && f.marks.iter().any(|m| !b.leave_out(*m));
        f.moving = away.then(Instant::now);
        for (m, r) in f.marks.iter().zip(strips(f.area, (3.0 * f.view.scale) as i32)) {
            b.place(*m, if away { r.offset(-20_000, 0) } else { r });
        }
        if still {
            return;
        }
        if let Some((_, r, ..)) = &mut f.count {
            *r = r.offset(d.x, d.y);
        }
        for (w, r) in [f.count.map(|c| (c.0, c.1)), f.board.as_ref().map(|d| (d.0, f.area))].into_iter().flatten() {
            b.place(w, r);
        }
        self.move_camera(b, d);
        self.order(&format!("to {} {}", to.x, to.y));
        self.show_bar(b);
    }

    // ---- what has just happened -----------------------------------------------------------------------

    /// Begin to keep the last while; or save it.
    pub(super) fn replay(&mut self, b: &mut dyn Backend) {
        if let Some(r) = &mut self.replay {
            let to = store::new_film(&self.config, &r.about, r.size, "mp4");
            let secs = self.config.film.last.max(LASTS[1]);
            let _ = writeln!(r.to, "save {secs} {}", to.display()).and_then(|_| r.to.flush());
            return;
        }
        let p = b.pointer();
        let Ok(c) = b.capture(Skip::default()) else { return };
        let Some(s) = c.shots.iter().find(|s| s.rect.contains(p)).or(c.shots.first()) else { return };
        let area = rect(s.rect.x, s.rect.y, s.rect.w & !1, s.rect.h & !1);
        if self.config.film.last == 0 {
            self.config.film.last = LASTS[2];
            store::save(&self.config);
        }
        let o = &self.config.film;
        let spec =
            Spec { area: Some(area), fps: o.fps.min(30) as u32, pointer: o.pointer, system: o.system, mic: o.mic, hevc: o.hevc, without: Vec::new() };
        let (secs, size) = (o.last, (area.w, area.h));
        self.films += 1;
        let number = self.films;
        let never = store::loose_dir().join("last.mp4");
        match self.start_take(b, &spec, &never, Some(secs)) {
            Ok((child, to)) => {
                self.replay = Some(Replay { number, child, to, about: About::default(), size });
                self.show_clock(b);
                let key = self.config.keys[JOBS.iter().position(|j| *j == Job::Replay).unwrap_or(0)].map(|k| k.show());
                let text = match &key {
                    Some(k) => fill(tr("一直留着最近 {0} 秒，按 {1} 存下来", "The last {0} seconds are kept; {1} saves them"), &[&secs, k]),
                    None => fill(tr("一直留着最近 {0} 秒，从托盘菜单存下来", "The last {0} seconds are kept; the tray menu saves them"), &[&secs]),
                };
                self.tell(b, Icon::Film, &text);
            }
            Err(e) => self.tell(b, Icon::Close, &e.to_string()),
        }
    }

    pub(super) fn end_replay(&mut self, b: &mut dyn Backend) {
        if let Some(mut r) = self.replay.take() {
            let _ = writeln!(r.to, "drop").and_then(|_| r.to.flush());
            self.spawn(move || _ = r.child.wait());
            self.show_clock(b);
            self.tell(b, Icon::Check, tr("不再留着了，内存里的也丢掉了", "No longer kept, and what was is gone"));
        }
    }

    fn replay_news(&mut self, b: &mut dyn Backend, what: &str, rest: &str) {
        let Some(r) = &self.replay else { return };
        match what {
            "saved" => {
                let about = r.about.clone();
                self.film_done(b, PathBuf::from(rest), about, None);
            }
            "no" => self.tell(b, Icon::Close, rest),
            "end" => {
                self.replay = None;
                self.show_clock(b);
            }
            _ => {}
        }
    }
}
