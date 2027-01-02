//! The window in which a recording is looked at, cut and made into something else. Two other
//! processes do the work, see `cutting`.

use super::cutting::Order;
use super::*;
use jie_core::cutter::{Cutter, Out, STRIP, Want};
use jie_core::look::Dress;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout};

pub struct Cutting {
    pub win: Win<Cutter>,
    /// Messages of an earlier window carry another one.
    number: u32,
    child: Child,
    to: ChildStdin,
    file: PathBuf,
    about: About,
    /// Where it was recorded, to do it again.
    area: Option<Rect>,
    /// A picture was asked for and has not come yet; and another one is wanted after it.
    asked: bool,
    more: bool,
    maker: Option<(Child, ChildStdin)>,
    /// What to do once it is made.
    then: Want,
    /// Made before, and with which choices.
    made: Option<(jie_core::cutter::Choice, PathBuf)>,
    /// Pressed once already.
    sure: bool,
    /// Just recorded, and not in the history yet.
    new: bool,
    /// What the one before was made into, for something just recorded.
    wish: Option<Out>,
}

/// What the two processes say.
pub enum CutNews {
    /// Width, height, length, the two sounds, and whether it is HEVC.
    Film([u64; 6]),
    Outs(Vec<Out>),
    Pic(Option<u64>, Image),
    Small(usize, Image),
    At(u64),
    End,
    /// From the one that makes the new film.
    Work(u32, u64),
    Done(PathBuf),
    Gone,
    No(String),
}

fn pixels(from: &mut impl Read, w: i32, h: i32) -> Option<Image> {
    if w <= 0 || h <= 0 || w as i64 * h as i64 > 1 << 28 {
        return None;
    }
    let mut d = vec![0u8; w as usize * h as usize * 4];
    from.read_exact(&mut d).ok()?;
    let px = d.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
    Some(Image { w, h, px })
}

/// One line, and the picture that may follow it.
fn hear(from: &mut BufReader<ChildStdout>, making: bool) -> Option<CutNews> {
    loop {
        let mut l = String::new();
        if from.read_line(&mut l).ok()? == 0 {
            return None;
        }
        let l = l.trim_end();
        let (what, rest) = l.split_once(' ').unwrap_or((l, ""));
        let n: Vec<u64> = rest.split(' ').map_while(|n| n.parse().ok()).collect();
        return Some(match (what, &n[..]) {
            ("film", &[w, h, long, a, b, hevc]) => CutNews::Film([w, h, long, a, b, hevc]),
            ("pic", &[ms, w, h]) => CutNews::Pic(Some(ms), pixels(from, w as i32, h as i32)?),
            ("rough", &[w, h]) => CutNews::Pic(None, pixels(from, w as i32, h as i32)?),
            ("small", &[i, w, h]) => CutNews::Small(i as usize, pixels(from, w as i32, h as i32)?),
            ("at", &[n, bytes]) if making => CutNews::Work(n as u32, bytes),
            ("at", &[n]) => CutNews::At(n),
            ("end", _) => CutNews::End,
            ("done", _) => CutNews::Done(PathBuf::from(rest)),
            ("gone", _) => CutNews::Gone,
            ("no", _) => CutNews::No(rest.into()),
            // A process that fails says why without a word in front.
            _ if !l.is_empty() => CutNews::No(l.into()),
            _ => continue,
        });
    }
}

impl App {
    fn hear_cutter(&mut self, b: &dyn Backend, number: u32, from: ChildStdout, making: bool) {
        let (tx, wake) = (self.found.0.clone(), b.waker());
        self.spawn(move || {
            let mut from = BufReader::new(from);
            while let Some(n) = hear(&mut from, making) {
                if tx.send(Found::Cut(number, n)).is_err() {
                    return;
                }
                wake();
            }
        });
    }

    /// Is this a film that Jie can cut?
    pub(super) fn is_film(f: &Path) -> bool {
        let ext = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        ["mp4", "mov", "m4a"].contains(&ext.as_str())
    }

    pub(super) fn open_cutter(&mut self, b: &mut dyn Backend, file: PathBuf, about: About, area: Option<Rect>, fresh: bool) {
        self.close_cutter(b);
        self.apply_look();
        let bytes = std::fs::metadata(&file).map_or(0, |m| m.len());
        let at = area.map_or_else(|| b.pointer(), |r| r.center());
        let (screen, scale) = b.screen_at(at);
        let u = |v: f32| (v * scale) as i32;
        let (w, h) = (u(980.0).min(screen.w - u(24.0)), u(720.0).min(screen.h - u(24.0)));
        let r = rect(screen.center().x - w / 2, screen.center().y - h / 2, w, h);
        self.films += 1;
        let number = self.films;
        let started = apart::start(&["cut", &file.to_string_lossy()]).and_then(|mut c| {
            let (to, from) = (c.stdin.take().ok_or("no pipe")?, c.stdout.take().ok_or("no pipe")?);
            Ok((c, to, from))
        });
        let (child, to, from) = match started {
            Ok(s) => s,
            Err(e) => return self.tell(b, Icon::Close, &e.to_string()),
        };
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut view = Cutter::new(scale, (w, h), name, (0, 0), 1, [false; 2], false);
        view.bytes = bytes;
        view.can_share = b.can_share();
        view.again = area.is_some();
        view.look = self.config.look.clone();
        let Ok(id) = b.open(Role::Window, r) else { return };
        let win = Win { id, r, view, grab: None };
        self.cutting = Some(Cutting {
            win,
            number,
            child,
            to,
            file,
            about,
            area,
            asked: false,
            more: false,
            maker: None,
            then: Want::Save,
            made: None,
            sure: false,
            new: fresh,
            wish: fresh.then(|| Out::from_code(&self.config.film_out)).flatten(),
        });
        self.hear_cutter(b, number, from, false);
        let (tx, wake) = (self.found.0.clone(), b.waker());
        self.spawn(move || {
            let _ = tx.send(Found::Cut(number, CutNews::Outs(apart::outs())));
            wake();
        });
        self.paint_cutter(b);
    }

    pub(super) fn paint_cutter(&mut self, b: &mut dyn Backend) {
        if let Some(k) = &self.cutting {
            let (f, ring) = (self.fonts.clone(), self.ringed(k.win.id));
            b.paint(k.win.id, &[k.win.r], &mut |c| {
                k.win.view.paint(c, &f);
                ring(c);
            });
        }
    }

    pub(super) fn cut_news(&mut self, b: &mut dyn Backend, number: u32, n: CutNews) {
        let Some(k) = self.cutting.as_mut().filter(|k| k.number == number) else { return };
        let v = &mut k.win.view;
        match n {
            CutNews::Film([w, h, long, system, mic, hevc]) => {
                let mut new =
                    Cutter::new(v.scale, v.size, std::mem::take(&mut v.name), (w as i32, h as i32), long, [system != 0, mic != 0], hevc != 0);
                new.bytes = v.bytes;
                (new.can_share, new.again) = (v.can_share, v.again);
                new.look = v.look.clone();
                new.can = std::mem::take(&mut v.can);
                *v = new;
                if w > 0 {
                    let (sw, sh) = v.strip_size();
                    k.say(&format!("strip {STRIP} {sw} {sh}"));
                    k.view();
                }
                k.prefer();
            }
            CutNews::Outs(o) => {
                v.can = o;
                k.prefer();
            }
            CutNews::Pic(at, img) => {
                if at.is_some() {
                    k.asked = false;
                }
                let v = &mut k.win.view;
                // While something is pulled the place on the line stays with the pointer.
                let playing = v.playing;
                let first = (at.is_some() && std::mem::take(&mut k.new)).then(|| img.clone());
                v.show(at.filter(|_| playing), img);
                if at.is_some() && std::mem::take(&mut k.more) {
                    k.look();
                }
                if let Some(pic) = first {
                    let (v, file, about) = (&k.win.view, k.file.display().to_string(), k.about.clone());
                    let scale = (v.scale * 100.0) as u16;
                    let info = Info { id: history::new_id(), w: v.film.0, h: v.film.1, scale, film: file, long: v.long, ..Info::default() };
                    let info = Info { app: about.app.clone(), title: about.title.clone(), ..info };
                    let books = Arc::new(vec![Book { info, pic: pic.clone(), marks: String::new(), under: None }]);
                    self.keep(b, &Done { pic, pics: Vec::new(), glows: Vec::new(), books, about });
                }
            }
            CutNews::Small(i, img) => {
                if let Some(s) = v.strip.get_mut(i) {
                    *s = Some(img);
                }
            }
            CutNews::At(ms) => {
                if v.playing {
                    v.now = ms.min(v.long);
                }
            }
            CutNews::End => {
                v.playing = false;
                v.now = v.choice.to.saturating_sub(1);
            }
            CutNews::Work(n, bytes) => v.work = v.work.map(|_| (n, bytes)),
            CutNews::Done(f) => {
                let (choice, then) = (v.choice.clone(), k.then);
                v.work = None;
                k.maker = None;
                k.made = Some((choice, f));
                self.cutter_wants(b, then);
            }
            CutNews::Gone => {
                v.work = None;
                k.maker = None;
            }
            CutNews::No(text) => {
                v.work = None;
                k.maker = None;
                v.note = text;
            }
        }
        self.paint_cutter(b);
    }

    pub(super) fn cutter_input(&mut self, b: &mut dyn Backend, i: Input) {
        let f = self.fonts.clone();
        let Some(k) = &mut self.cutting else { return };
        if k.win.drag(b, &i) {
            return;
        }
        let i = shifted(i, pt(-k.win.r.x, -k.win.r.y));
        let want = k.win.view.input(&i, &f);
        b.cursor(k.win.id, k.win.view.cursor());
        match want {
            None => return,
            Some(Want::Move) => {
                if let Input::Down { at, .. } = i {
                    k.win.hold(b, at);
                }
                return;
            }
            Some(w) => self.cutter_wants(b, w),
        }
        self.paint_cutter(b);
    }

    fn cutter_wants(&mut self, b: &mut dyn Backend, w: Want) {
        let Some(k) = &mut self.cutting else { return };
        if !matches!(w, Want::Delete | Want::Repaint) {
            k.sure = false;
        }
        match w {
            Want::Repaint | Want::Move => {}
            Want::Close => self.close_cutter(b),
            Want::Look => {
                k.halt();
                k.look();
            }
            Want::View => {
                self.cutter_paper(b);
                if let Some(k) = &mut self.cutting {
                    k.view();
                }
            }
            Want::Play => k.play(),
            Want::Halt => k.halt(),
            Want::Folder => {
                if let Some(d) = k.file.parent() {
                    b.open_file(d);
                }
            }
            Want::Delete => {
                if !std::mem::replace(&mut k.sure, true) {
                    k.win.view.note = tr("再点一次就删掉，找不回来", "Press once more to delete it for good").into();
                    return;
                }
                let file = k.file.clone();
                self.close_cutter(b);
                let _ = std::fs::remove_file(file);
                self.tell(b, Icon::Trash, tr("删掉了", "Deleted"));
            }
            Want::Again => {
                let (file, area, about) = (k.file.clone(), k.area, k.about.clone());
                self.close_cutter(b);
                let _ = std::fs::remove_file(file);
                if let Some(a) = area {
                    self.begin_film(b, a, about, None);
                }
            }
            Want::Stop => {
                if let Some((_, to)) = &mut k.maker {
                    let _ = writeln!(to, "stop").and_then(|_| to.flush());
                }
            }
            Want::Save | Want::Copy | Want::Share | Want::Drag => {
                let Some(f) = self.cut_film(b, w) else { return };
                let Some(k) = &mut self.cutting else { return };
                match w {
                    Want::Copy => {
                        let ok = b.copy_file(&f);
                        self.copied |= ok.is_ok();
                        k.win.view.note = match ok {
                            Ok(()) => tr("复制好了，到聊天里粘贴就行", "Copied; paste it into a chat").into(),
                            Err(e) => format!("{} {e}", tr("复制失败：", "Copy failed:")),
                        };
                    }
                    Want::Share => b.share(k.win.id, &f),
                    Want::Drag => {
                        let small = k.win.view.picture().map(jie_core::shelf::small);
                        let small = small.unwrap_or_else(|| Image::filled(64, 48, 0xFF20_2428));
                        b.drag_out(k.win.id, &f, &small);
                    }
                    _ => {
                        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        self.close_cutter(b);
                        self.tell(b, Icon::Check, &format!("{} {name}", tr("已保存", "Saved")));
                    }
                }
            }
        }
    }

    /// The film as it is wanted: there already, or none for now because it has to be made.
    fn cut_film(&mut self, b: &mut dyn Backend, then: Want) -> Option<PathBuf> {
        self.cutter_paper(b);
        let k = self.cutting.as_mut()?;
        k.halt();
        let out = k.win.view.choice.out;
        let out = if out == k.win.view.own() || out.is_sound() { "" } else { out.code() };
        if self.config.film_out != out {
            self.config.film_out = out.into();
            store::save(&self.config);
        }
        let v = &k.win.view;
        if !v.is_changed() {
            return Some(k.file.clone());
        }
        // What was only copied or shared lies where it is thrown away some day.
        let keep = then == Want::Save;
        if let Some((_, f)) = k.made.as_ref().filter(|m| m.0 == v.choice && m.1.exists()) {
            if !keep || !f.starts_with(store::loose_dir()) {
                return Some(f.clone());
            }
            let to = store::free(&k.file.with_extension(""), v.choice.out.ext());
            return std::fs::rename(f, &to).or_else(|_| std::fs::copy(f, &to).map(drop)).is_ok().then_some(to);
        }
        let stem = if keep { k.file.with_extension("") } else { store::loose_dir().join(k.file.file_stem().unwrap_or_default()) };
        if let Some(d) = stem.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let to = store::free(&stem, v.choice.out.ext());
        let order = Order {
            choice: v.choice.clone(),
            look: v.look.clone(),
            scale: v.scale,
            tone: v.tone.unwrap_or(0xFF88_8888),
            paper: k.paper_file(b).map(|p| p.display().to_string()).unwrap_or_default(),
        };
        let mut args = vec!["make".to_string(), k.file.display().to_string(), to.display().to_string()];
        args.extend(order.to_args());
        let started = apart::start(&args.iter().map(String::as_str).collect::<Vec<_>>()).and_then(|mut c| {
            let (to, from) = (c.stdin.take().ok_or("no pipe")?, c.stdout.take().ok_or("no pipe")?);
            Ok((c, to, from))
        });
        match started {
            Ok((c, to, from)) => {
                (k.maker, k.then) = (Some((c, to)), then);
                k.win.view.work = Some((0, 0));
                let n = k.number;
                self.hear_cutter(b, n, from, true);
            }
            Err(e) => k.win.view.note = e.to_string(),
        }
        None
    }

    /// Load the picture that lies behind, if the look has one.
    fn cutter_paper(&mut self, b: &mut dyn Backend) {
        let Some(k) = &mut self.cutting else { return };
        if k.win.view.choice.dress == Dress::Back
            && k.win.view.paper.is_none()
            && let Some(p) = k.paper_file(b)
        {
            k.win.view.paper = apart::open(&p).ok().map(|i| Rc::new(Paper::new(i)));
        }
    }

    pub(super) fn close_cutter(&mut self, b: &mut dyn Backend) {
        let Some(mut k) = self.cutting.take() else { return };
        b.close(k.win.id);
        // Both end when nobody speaks to them any more.
        drop(k.to);
        if let Some((mut c, to)) = k.maker {
            drop(to);
            self.spawn(move || _ = c.wait());
        }
        self.spawn(move || _ = k.child.wait());
    }
}

impl Cutting {
    /// Begin with the format of last time, once it is known that it can be made.
    fn prefer(&mut self) {
        let v = &mut self.win.view;
        if v.film.0 > 0
            && !v.can.is_empty()
            && let Some(o) = self.wish.take().filter(|o| v.can.contains(o) && !o.is_sound())
        {
            v.choice.out = o;
        }
    }

    fn say(&mut self, words: &str) {
        let _ = writeln!(self.to, "{words}").and_then(|_| self.to.flush());
    }

    /// The size and the part may be others now.
    fn view(&mut self) {
        let ((w, h), r) = self.win.view.view();
        self.say(&format!("view {w} {h} {} {} {} {}", r.x, r.y, r.w, r.h));
        if self.win.view.playing {
            return;
        }
        self.look();
    }

    fn look(&mut self) {
        if self.asked {
            self.more = true;
            return;
        }
        if self.win.view.film.0 > 0 {
            self.asked = true;
            let now = self.win.view.now;
            self.say(&format!("look {now}"));
        }
    }

    fn play(&mut self) {
        let v = &mut self.win.view;
        v.playing = true;
        let c = &v.choice;
        let words = format!("play {} {} {} {} {}", v.now, c.to, c.speed, c.loud[0], c.loud[1]);
        self.say(&words);
    }

    fn halt(&mut self) {
        if std::mem::take(&mut self.win.view.playing) {
            self.say("halt");
        }
    }

    fn paper_file(&self, b: &mut dyn Backend) -> Option<PathBuf> {
        let look = &self.win.view.look;
        if self.win.view.choice.dress != Dress::Back {
            return None;
        }
        match look.ground {
            Ground::Wallpaper => b.wallpaper(),
            Ground::Picture if !look.picture.is_empty() => Some(PathBuf::from(&look.picture)),
            _ => None,
        }
    }
}
