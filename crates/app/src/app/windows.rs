//! The settings and the history: windows that stay until they are closed.

use super::*;
use jie_core::gallery::{Deed, Want};

impl App {
    // ---- settings ------------------------------------------------------------------------

    pub fn open_settings(&mut self, b: &mut dyn Backend, page: Page) {
        // Asked for again: it may be buried under other windows, so it comes up afresh.
        self.close_settings(b);
        self.apply_look();
        let p = b.pointer();
        let (screen, scale) = b.screen_at(p);
        let failed = self.bind_keys(b);
        let mut s = Settings::new(scale, self.config.clone(), page);
        s.folder = store::folder(&self.config).display().to_string();
        s.by_desktop = b.desktop_has_keys();
        s.locked = b.locked();
        s.lamps = crate::platform::lamps();
        let (tx, wake) = (self.found.0.clone(), b.waker());
        self.spawn(move || {
            let _ = tx.send(Found::Formats(apart::can_encode()));
            wake();
        });
        let all = history::list();
        s.stored = (all.len(), all.iter().map(|i| i.bytes).sum());
        for f in failed {
            if let Some(t) = s.taken.get_mut(f as usize) {
                *t = true;
            }
        }
        let (w, h) = s.size();
        let r = rect(screen.center().x - w / 2, screen.center().y - h / 2, w, h).clamp_into(&screen);
        if let Ok(id) = b.open(Role::Window, r) {
            self.settings = Some(Win { id, r, view: s, grab: None });
            self.settings_paper(b, false);
            if page == Page::Talk {
                self.talk_page(b);
            }
            self.paint_settings(b);
        }
    }

    pub(super) fn formats_known(&mut self, b: &mut dyn Backend, more: Vec<Format>) {
        let Some(s) = &mut self.settings else { return };
        s.view.formats.retain(|f| !f.is_borrowed());
        s.view.formats.extend(more);
        jie_core::order(&mut s.view.formats, |f| *f as i64);
        self.paint_settings(b);
    }

    pub(super) fn paint_settings(&mut self, b: &mut dyn Backend) {
        if let Some(s) = &self.settings {
            let (f, ring) = (self.fonts.clone(), self.ringed(s.id));
            b.paint(s.id, &[s.r], &mut |c| {
                s.view.paint(c, &f);
                ring(c);
            });
        }
    }

    fn settings_changed(&mut self, b: &mut dyn Backend) {
        let Some(s) = &self.settings else { return };
        let old = std::mem::replace(&mut self.config, s.view.config.clone());
        // What the other windows wrote in the meantime stays.
        (self.config.last_area, self.config.prefs) = (old.last_area, old.prefs.clone());
        store::save(&self.config);
        self.apply_look();
        let mut wrong = None;
        if old.autostart != self.config.autostart {
            wrong = b.autostart(self.config.autostart).err();
        }
        if old.print_key != self.config.print_key {
            wrong = b.print_key(self.config.print_key).err().or(wrong);
        }
        if old.file_menu != self.config.file_menu {
            wrong = b.file_menu(self.config.file_menu).err().or(wrong);
        }
        let failed = self.bind_keys(b);
        if let Some(s) = &mut self.settings {
            if let Some(e) = wrong {
                s.view.note = e.to_string();
            }
            s.view.folder = store::folder(&self.config).display().to_string();
            s.view.taken = std::array::from_fn(|i| failed.contains(&(i as u32)));
        }
        if (&old.talks.setup.service, &old.talks.setup.base, old.talks.on)
            != (&self.config.talks.setup.service, &self.config.talks.setup.base, self.config.talks.on)
        {
            self.talk_page(b);
        }
        self.paint_settings(b);
    }

    pub(super) fn settings_input(&mut self, b: &mut dyn Backend, i: Input) {
        let f = self.fonts.clone();
        let Some(s) = &mut self.settings else { return };
        if s.drag(b, &i) {
            return;
        }
        let i = shifted(i, pt(-s.r.x, -s.r.y));
        let wish = s.view.input(&i, &f);
        b.cursor(s.id, s.view.cursor());
        b.text_input(s.id, s.view.caret(&f).map(|c| c.offset(s.r.x, s.r.y)));
        if let Some(w) = wish {
            if let (Wish::Drag, Input::Down { at, .. }) = (w, i) {
                return s.hold(b, at);
            }
            self.grant(b, w);
        }
    }

    pub(super) fn grant(&mut self, b: &mut dyn Backend, w: Wish) {
        let Some(s) = &mut self.settings else { return };
        match w {
            Wish::Close => return self.close_settings(b),
            Wish::Changed => return self.settings_changed(b),
            Wish::Talk => self.talk_page(b),
            Wish::Models => self.ask_models(b),
            Wish::KeepKey => {
                let key = s.view.take_key();
                self.keep_typed_key(b, key);
            }
            Wish::DropKey => self.drop_key(b),
            Wish::TryTalk => self.try_talk(b),
            Wish::Repaint | Wish::Drag => {}
            // Quiet, so that pressing one can be recorded.
            Wish::Listen => drop(b.hotkeys(&[])),
            Wish::Folder => {
                if let Some(p) = b.ask_folder(&store::folder(&self.config)) {
                    s.view.config.folder = p.display().to_string();
                }
                return self.settings_changed(b);
            }
            Wish::OpenFolder => {
                let d = store::folder(&self.config);
                let _ = std::fs::create_dir_all(&d);
                b.open_file(&d);
            }
            Wish::Paper => {
                self.settings_paper(b, true);
                return self.settings_changed(b);
            }
            Wish::OpenHistory => {
                self.close_settings(b);
                return self.open_gallery(b);
            }
            Wish::ClearHistory => {
                history::clear();
                s.view.stored = (0, 0);
            }
            Wish::Try => {
                self.close_settings(b);
                return self.ask(b, Ask::job(Job::Shot));
            }
            Wish::Allow => b.unlock(),
            Wish::Copy | Wish::Cut => {
                if let Some(t) = s.view.chosen().filter(|t| !t.is_empty()) {
                    let _ = b.copy_text(t);
                    if w == Wish::Cut && s.view.cut() == Wish::Changed {
                        return self.settings_changed(b);
                    }
                }
            }
            Wish::Paste => {
                if let Some(t) = b.paste_text() {
                    self.settings_input(b, Input::Text(t));
                }
            }
        }
        // Its size may be another one now.
        if let Some(s) = &mut self.settings {
            let (w, h) = s.view.size();
            if (w, h) != (s.r.w, s.r.h) {
                let c = s.r.center();
                s.r = rect(c.x - w / 2, c.y - h / 2, w, h).clamp_into(&b.screen_at(c).0);
                b.place(s.id, s.r);
            }
        }
        self.paint_settings(b);
    }

    /// Load the picture behind the sample.
    fn settings_paper(&mut self, b: &mut dyn Backend, pick: bool) {
        let Some(s) = &mut self.settings else { return };
        let look = &mut s.view.config.look;
        let file = match look.ground {
            Ground::Wallpaper => b.wallpaper(),
            Ground::Picture if pick || look.picture.is_empty() => b.ask_picture(),
            Ground::Picture => Some(PathBuf::from(&look.picture)),
            _ => return,
        };
        let paper = file.as_deref().and_then(|f| apart::open(f).ok());
        match (paper, file) {
            (Some(p), Some(f)) => {
                if look.ground == Ground::Picture {
                    look.picture = f.display().to_string();
                }
                s.view.paper = Some(Rc::new(Paper::new(p)));
            }
            _ => look.ground = Ground::Auto,
        }
    }

    pub(super) fn close_settings(&mut self, b: &mut dyn Backend) {
        if let Some(mut s) = self.settings.take() {
            // Typed, and then the window was closed: it was meant to be kept.
            let key = s.view.take_key();
            self.keep_typed_key(b, key);
            b.close(s.id);
            self.bind_keys(b);
        }
    }

    // ---- history -------------------------------------------------------------------------

    fn by_day() -> Vec<(Info, String, String)> {
        let now = store::local_time();
        let yesterday = store::time_of(history::new_id().saturating_sub(86_400_000));
        let day = |t: &[i32; 6]| {
            if t[..3] == now[..3] {
                tr("今天", "Today").to_string()
            } else if t[..3] == yesterday[..3] {
                tr("昨天", "Yesterday").to_string()
            } else if jie_core::ui::lang() == jie_core::ui::Lang::En {
                format!("{}-{:02}-{:02}", t[0], t[1], t[2])
            } else if t[0] == now[0] {
                fill(tr("{0} 月 {1} 日", ""), &[&t[1], &t[2]])
            } else {
                fill(tr("{0} 年 {1} 月 {2} 日", ""), &[&t[0], &t[1], &t[2]])
            }
        };
        let one = |i: Info| {
            let t = store::time_of(i.id);
            (i, day(&t), format!("{:02}:{:02}", t[3], t[4]))
        };
        // A recording that somebody moved or deleted is not there to be opened.
        history::list().into_iter().filter(|i| i.film.is_empty() || Path::new(&i.film).exists()).map(one).collect()
    }

    pub(super) fn open_gallery(&mut self, b: &mut dyn Backend) {
        self.close_gallery(b);
        self.close_corner(b);
        self.apply_look();
        let p = b.pointer();
        let (screen, scale) = b.screen_at(p);
        let u = |v: f32| (v * scale) as i32;
        let (w, h) = (u(1100.0).min(screen.w - u(40.0)), u(740.0).min(screen.h - u(40.0)));
        let r = rect(screen.center().x - w / 2, screen.center().y - h / 2, w, h);
        let mut view = Gallery::new(scale, (w, h), Self::by_day());
        view.can_share = b.can_share();
        if !self.config.history && view.all.is_empty() {
            view.note = tr("历史是关着的，可以在设置里打开", "The history is off; turn it on in the settings").into();
        }
        if let Ok(id) = b.open(Role::Window, r) {
            let caret = view.caret(&self.fonts).offset(r.x, r.y);
            self.gallery = Some(Win { id, r, view, grab: None });
            b.text_input(id, Some(caret));
            self.paint_gallery(b);
        }
    }

    pub(super) fn paint_gallery(&mut self, b: &mut dyn Backend) {
        let Some(id) = self.gallery.as_ref().map(|g| g.id) else { return };
        let (f, ring) = (self.fonts.clone(), self.ringed(id));
        let Some(g) = &mut self.gallery else { return };
        let need = g.view.needs();
        b.paint(id, &[g.r], &mut |c| {
            g.view.paint(c, &f);
            ring(c);
        });
        if need.is_empty() {
            return;
        }
        g.view.small.extend(need.iter().map(|id| (*id, None)));
        let (tx, wake) = (self.found.0.clone(), b.waker());
        self.spawn(move || {
            for id in need {
                if tx.send(Found::Small(id, history::small(id))).is_err() {
                    return;
                }
                wake();
            }
        });
    }

    pub(super) fn small_ready(&mut self, b: &mut dyn Backend, id: u64, img: Option<Image>) {
        if let Some(g) = &mut self.gallery
            && let Some(s) = g.view.small.get_mut(&id)
        {
            *s = img;
            self.paint_gallery(b);
        }
    }

    /// Something was added while the window is open.
    pub(super) fn refill_gallery(&mut self, b: &mut dyn Backend) {
        if let Some(g) = &mut self.gallery {
            g.view.refill(Self::by_day());
            self.paint_gallery(b);
        }
    }

    pub(super) fn gallery_input(&mut self, b: &mut dyn Backend, i: Input) {
        let f = self.fonts.clone();
        let Some(g) = &mut self.gallery else { return };
        if g.drag(b, &i) {
            return;
        }
        let i = shifted(i, pt(-g.r.x, -g.r.y));
        let want = g.view.input(&i, &f);
        b.cursor(g.id, g.view.cursor());
        b.text_input(g.id, Some(g.view.caret(&f).offset(g.r.x, g.r.y)));
        match want {
            None => return,
            Some(Want::Close) => return self.close_gallery(b),
            Some(Want::Repaint) => {}
            Some(Want::Move) => {
                if let Input::Down { at, .. } = i {
                    g.hold(b, at);
                }
                return;
            }
            Some(Want::CopyText | Want::CutText) => {
                let _ = b.copy_text(g.view.chosen());
                if want == Some(Want::CutText) {
                    g.view.cut();
                }
            }
            Some(Want::PasteText) => {
                if let Some(t) = b.paste_text() {
                    return self.gallery_input(b, Input::Text(t));
                }
            }
            Some(Want::Drag(id)) if g.view.film(id).is_some() => {
                let (win, film) = (g.id, g.view.film(id).unwrap_or_default());
                let small = g.view.small.get(&id).cloned().flatten().unwrap_or_else(|| Image::filled(64, 48, 0xFF20_2428));
                b.drag_out(win, &film, &small);
                return;
            }
            Some(Want::Drag(id)) => {
                let win = g.id;
                if let Ok(book) = history::load(id)
                    && let (img, about) = self.dressed(&book)
                    && let Ok(f) = self.file_for_others(&img, None, &about)
                {
                    b.drag_out(win, &f, &jie_core::shelf::small(&book.pic));
                }
                return;
            }
            Some(Want::Do(id, d)) => return self.gallery_do(b, id, d),
        }
        self.paint_gallery(b);
    }

    /// A picture of the history as it would be saved now.
    fn dressed(&self, k: &Book) -> (Image, About) {
        let about = About { app: k.info.app.clone(), title: k.info.title.clone(), scale: k.info.scale as f32 / 100.0 };
        let look = &self.config.look;
        let file = (look.dress == Dress::Back && look.ground == Ground::Picture).then(|| apart::open(Path::new(&look.picture)).ok()).flatten();
        let paper = file.map(Paper::new);
        (look.apply(&k.pic, about.scale, None, paper.as_ref(), &self.fonts), about)
    }

    fn gallery_do(&mut self, b: &mut dyn Backend, id: u64, d: Deed) {
        if d == Deed::Delete {
            history::remove(id);
            if let Some(g) = &mut self.gallery {
                g.view.remove(id);
            }
            return self.paint_gallery(b);
        }
        if let Some(f) = self.gallery.as_ref().and_then(|g| g.view.film(id)) {
            match d {
                Deed::Edit => {
                    self.close_gallery(b);
                    self.open_cutter(b, f, About::default(), None, false);
                }
                Deed::Copy => {
                    let ok = b.copy_file(&f).is_ok();
                    self.copied |= ok;
                    self.gallery_note(b, if ok { tr("已复制", "Copied") } else { tr("复制失败", "Copy failed") });
                }
                Deed::Save => f.parent().into_iter().for_each(|d| b.open_file(d)),
                Deed::Share => {
                    if let Some(g) = &self.gallery {
                        b.share(g.id, &f);
                    }
                }
                Deed::Pin | Deed::Delete => {}
            }
            return;
        }
        let book = match history::load(id) {
            Ok(k) => k,
            Err(e) => return self.gallery_note(b, &e.to_string()),
        };
        match d {
            Deed::Edit => {
                self.close_gallery(b);
                self.open_book(b, &book);
            }
            Deed::Pin => {
                let (img, _) = self.dressed(&book);
                self.close_gallery(b);
                self.pin(b, img, None);
            }
            Deed::Copy => {
                let (img, _) = self.dressed(&book);
                let ok = b.copy_image(&img).is_ok();
                self.copied |= ok;
                self.gallery_note(b, if ok { tr("已复制", "Copied") } else { tr("复制失败", "Copy failed") });
            }
            Deed::Save => {
                let (img, about) = self.dressed(&book);
                let path = store::new_file(&self.config, &about, &img);
                let text = match self.write(&path, &img, None, about.scale) {
                    Ok(()) => format!("{} {}", tr("已保存", "Saved"), path.display()),
                    Err(e) => format!("{} {e}", tr("保存失败：", "Could not save:")),
                };
                self.gallery_note(b, &text);
            }
            Deed::Share => {
                let (img, about) = self.dressed(&book);
                if let (Ok(f), Some(g)) = (self.file_for_others(&img, None, &about), &self.gallery) {
                    b.share(g.id, &f);
                }
            }
            Deed::Delete => {}
        }
    }

    fn gallery_note(&mut self, b: &mut dyn Backend, text: &str) {
        if let Some(g) = &mut self.gallery {
            g.view.note = text.into();
            self.paint_gallery(b);
        }
    }

    pub(super) fn close_gallery(&mut self, b: &mut dyn Backend) {
        if let Some(g) = self.gallery.take() {
            b.close(g.id);
        }
    }
}

impl<T> Win<T> {
    /// Take hold of the window at `at`, counted from its corner.
    pub(super) fn hold(&mut self, b: &mut dyn Backend, at: Point) {
        if !b.drag(self.id) {
            self.grab = Some((at + pt(self.r.x, self.r.y), self.r));
        }
    }

    /// Follow the pointer while held; true if the input was for that.
    pub(super) fn drag(&mut self, b: &mut dyn Backend, i: &Input) -> bool {
        match (i, self.grab) {
            (Input::Move(p, _), Some((from, start))) => {
                self.r = start.offset(p.x - from.x, p.y - from.y);
                b.place(self.id, self.r);
                true
            }
            (Input::Up { .. }, Some(_)) => {
                self.grab = None;
                true
            }
            _ => false,
        }
    }
}
