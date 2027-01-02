//! Pictures floating above other windows, and the menus.

use super::*;

impl App {
    pub(super) fn pin(&mut self, b: &mut dyn Backend, img: Image, at: Option<Rect>) {
        let p = b.pointer();
        let (screen, _) = b.screen_at(at.map_or(p, |r| r.center()));
        let mut zoom = 1.0f32;
        let r = match at {
            // A picture with a backdrop is larger than the area it came from.
            Some(a) => rect(a.center().x - img.w / 2, a.center().y - img.h / 2, img.w, img.h),
            None => {
                let fit = (screen.w as f32 * 0.9 / img.w as f32).min(screen.h as f32 * 0.9 / img.h as f32);
                zoom = fit.min(1.0);
                let (w, h) = ((img.w as f32 * zoom) as i32, (img.h as f32 * zoom) as i32);
                rect(p.x - w / 2, p.y - h / 2, w.max(1), h.max(1)).clamp_into(&screen)
            }
        };
        let shown = img.resized(r.w, r.h);
        match b.open(Role::Pin, r) {
            Ok(win) => {
                b.cursor(win, Cursor::Move);
                self.pins.push(Pin {
                    win,
                    img,
                    r,
                    zoom,
                    opacity: 1.0,
                    through: false,
                    hover: r.contains(b.pointer()),
                    grab: None,
                    shown,
                    other: None,
                    told: None,
                });
                self.paint_pin(b, self.pins.len() - 1);
            }
            Err(e) => self.tell(b, Icon::Close, &format!("{} {e}", tr("贴图失败：", "Could not pin:"))),
        }
    }

    pub(super) fn pin_clipboard(&mut self, b: &mut dyn Backend) {
        if let Some(img) = b.paste_image() {
            return self.pin(b, img, None);
        }
        match b.paste_text() {
            Some(t) if !t.trim().is_empty() => {
                let p = b.pointer();
                let scale = b.screen_at(p).1;
                let img = text_card(&self.fonts, t.trim_end(), scale);
                self.pin(b, img, None);
            }
            _ => self.tell(b, Icon::Pin, tr("剪贴板里没有图片或文字", "The clipboard holds no picture or text")),
        }
    }

    pub(super) fn paint_pin(&mut self, b: &mut dyn Backend, n: usize) {
        let p = &self.pins[n];
        let (r, hover, img) = (p.r, p.hover, &p.shown);
        b.paint(p.win, &[r], &mut |c: &mut Canvas| {
            if img.px.first().is_some_and(|p| p >> 24 == 255) {
                c.blit(img, pt(r.x, r.y));
            } else {
                c.clear(r, 0xFFFFFFFF);
                c.blend(img, pt(r.x, r.y), 255);
            }
            c.frame(r, 1, if hover { ACCENT } else { 0x66808080 });
        });
    }

    pub(super) fn pin_input(&mut self, b: &mut dyn Backend, n: usize, i: Input) {
        let p = &mut self.pins[n];
        match i {
            Input::Move(at, _) => {
                if let Some((from, r)) = p.grab {
                    let to = r.offset(at.x - from.x, at.y - from.y);
                    if to != p.r {
                        p.r = to;
                        b.place(p.win, to);
                    }
                } else if !p.hover {
                    p.hover = true;
                    self.paint_pin(b, n);
                }
            }
            Input::Down { at, button: Button::Left, clicks, .. } => {
                if clicks >= 2 {
                    return self.pin_do(b, n, Do::PinClose);
                }
                if !b.drag(p.win) {
                    p.grab = Some((at, p.r));
                }
            }
            Input::Up { button: Button::Left, .. } => p.grab = None,
            Input::Down { at, button: Button::Right, .. } => self.pin_menu(b, n, at),
            Input::Down { button: Button::Middle, .. } => self.pin_do(b, n, Do::PinClose),
            Input::Wheel { at, steps, mods } => {
                if mods.ctrl {
                    p.opacity = (p.opacity + steps.signum() * 0.1).clamp(0.2, 1.0);
                    return b.opacity(p.win, p.opacity);
                }
                let min = 24.0 / p.img.w.min(p.img.h).max(1) as f32;
                let z = (p.zoom * 1.1f32.powf(steps)).clamp(min.min(1.0), 8.0);
                // Stop at real size on the way past.
                let z = if (p.zoom < 0.99 && z > 1.0) || (p.zoom > 1.01 && z < 1.0) || (z - 1.0).abs() < 0.04 { 1.0 } else { z };
                self.pin_zoom(b, n, z, at);
            }
            Input::Key(k, m) => {
                let what = match k {
                    Key::Esc | Key::Delete => Do::PinClose,
                    Key::Char('c') => Do::PinCopy,
                    Key::Char('s') => Do::PinSave,
                    Key::Char('e') | Key::Space => Do::PinEdit,
                    Key::Char('t') => Do::PinTalk,
                    Key::Char('1') => Do::PinTurn,
                    Key::Char('2') => Do::PinFlip,
                    Key::Char('0') => Do::PinSize,
                    Key::Left | Key::Right | Key::Up | Key::Down => {
                        let d = if m.shift { 10 } else { 1 };
                        let (x, y) = match k {
                            Key::Left => (-d, 0),
                            Key::Right => (d, 0),
                            Key::Up => (0, -d),
                            _ => (0, d),
                        };
                        p.r = p.r.offset(x, y);
                        return b.place(p.win, p.r);
                    }
                    _ => return,
                };
                self.pin_do(b, n, what);
            }
            _ => {}
        }
    }

    pub(super) fn pin_zoom(&mut self, b: &mut dyn Backend, n: usize, z: f32, at: Point) {
        let p = &mut self.pins[n];
        let (w, h) = (((p.img.w as f32 * z).round() as i32).max(1), ((p.img.h as f32 * z).round() as i32).max(1));
        // Keep the spot under the pointer where it is.
        let fx = (at.x - p.r.x) as f32 / p.r.w as f32;
        let fy = (at.y - p.r.y) as f32 / p.r.h as f32;
        p.r = rect(at.x - (fx * w as f32) as i32, at.y - (fy * h as f32) as i32, w, h);
        p.zoom = z;
        p.shown = if z >= 3.0 { p.img.resized_nearest(w, h) } else { p.img.resized(w, h) };
        b.place(p.win, p.r);
        self.paint_pin(b, n);
    }

    fn pin_do(&mut self, b: &mut dyn Backend, n: usize, what: Do) {
        let p = &mut self.pins[n];
        match what {
            Do::PinClose => {
                let p = self.pins.remove(n);
                b.close(p.win);
            }
            Do::PinCopy => {
                let img = p.img.clone();
                if b.copy_image(&img).is_ok() {
                    self.copied = true;
                    self.tell(b, Icon::Check, tr("已复制", "Copied"));
                }
            }
            Do::PinSave => {
                let img = p.img.clone();
                self.save(b, &img, &About::default());
            }
            Do::PinEdit => {
                let p = self.pins.remove(n);
                b.close(p.win);
                self.open_board(b, p.img, None, false);
            }
            Do::PinRead => {
                let img = p.img.clone();
                self.open_board(b, img, None, false);
                self.carry_out(b, Action::Ocr);
            }
            Do::PinTalk => self.pin_translate(b, n),
            Do::PinTurn | Do::PinFlip => {
                let turned = |i: &Image| if what == Do::PinTurn { i.rotate_cw() } else { i.flip_h() };
                p.img = turned(&p.img);
                p.other = p.other.as_ref().map(turned);
                p.told = None;
                let c = p.r.center();
                let z = p.zoom;
                if what == Do::PinTurn {
                    p.r = rect(c.x - p.r.h / 2, c.y - p.r.w / 2, p.r.h, p.r.w);
                }
                self.pin_zoom(b, n, z, c);
            }
            Do::PinSize => {
                let c = p.r.center();
                self.pin_zoom(b, n, 1.0, c);
            }
            Do::PinThrough => {
                p.through = true;
                let w = p.win;
                b.click_through(w, true);
                let way = if self.resident {
                    tr("要再点它，从托盘菜单里恢复", "Use the tray menu to click it again")
                } else {
                    tr("要再点它，运行 jie solid", "Run jie solid to click it again")
                };
                self.tell(b, Icon::Pin, way);
            }
            _ => {}
        }
    }

    pub(super) fn close_pins(&mut self, b: &mut dyn Backend) {
        for p in std::mem::take(&mut self.pins) {
            b.close(p.win);
        }
    }

    pub(super) fn solid_pins(&mut self, b: &mut dyn Backend) {
        for p in self.pins.iter_mut().filter(|p| p.through) {
            p.through = false;
            b.click_through(p.win, false);
        }
    }

    // ---- menus ---------------------------------------------------------------------------------------

    fn pin_menu(&mut self, b: &mut dyn Backend, n: usize, at: Point) {
        let scale = b.screen_at(at).1;
        let p = &self.pins[n];
        let mut m = Menu::new(scale);
        m.add(Icon::Copy, tr("复制", "Copy"), "C", Do::PinCopy);
        m.add(Icon::Save, tr("保存", "Save"), "S", Do::PinSave);
        m.add(Icon::Pen, tr("标注", "Draw on it"), "E", Do::PinEdit);
        m.add(Icon::Ocr, tr("识别文字和二维码", "Read text and QR codes"), "", Do::PinRead);
        // Which of the two is shown cannot be told from the picture, so the word names both.
        let word = if p.other.is_some() { tr("原文和译文切换", "Original or translation") } else { tr("翻译", "Translate") };
        m.add(Icon::Translate, word, "T", Do::PinTalk);
        m.add(Icon::Turn, tr("右转 90 度", "Turn right"), "1", Do::PinTurn).split = true;
        m.add(Icon::Flip, tr("左右翻转", "Mirror"), "2", Do::PinFlip);
        let zoom = format!("{} {}%", tr("恢复原大小，现在", "Actual size, now"), (p.zoom * 100.0).round());
        m.add(Icon::Actual, &zoom, "0", Do::PinSize);
        m.add(Icon::Through, tr("鼠标穿透", "Let clicks through"), "", Do::PinThrough);
        m.add(Icon::Close, tr("关闭", "Close"), "Esc", Do::PinClose).split = true;
        let win = p.win;
        self.open_popup(b, m, at, Some(win));
    }

    pub(super) fn tray_menu(&mut self, b: &mut dyn Backend, at: Point) {
        self.apply_look();
        let scale = b.screen_at(at).1;
        let key = |i: usize| self.config.keys[i].map_or(String::new(), |k| k.show());
        let mut m = Menu::new(scale);
        m.add(Icon::Camera, tr("截图", "Screenshot"), &key(0), Do::Job(Job::Shot));
        let secs = self.config.delay;
        let late = if tr("zh", "") == "zh" { format!("{secs} 秒后截图") } else { format!("Screenshot in {secs} seconds") };
        m.add(Icon::Clock, &late, "", Do::LateShot);
        m.add(Icon::Desktop, tr("整个屏幕", "Whole screen"), &key(4), Do::Job(Job::Screen));
        m.add(Icon::Scroll, tr("长截图", "Scrolling capture"), &key(2), Do::Job(Job::Scroll));
        m.add(Icon::Ocr, tr("识别文字", "Read text"), &key(3), Do::Job(Job::Ocr));
        m.add(Icon::Translate, tr("翻译", "Translate"), &key(10), Do::Job(Job::Translate));
        let filming = self.filming.is_some();
        m.add(Icon::Film, if filming { tr("录完", "Finish recording") } else { tr("录屏", "Record") }, &key(8), Do::Job(Job::Record));
        if self.replay.is_some() {
            m.add(Icon::Save, tr("存下刚过去的一段", "Save what just happened"), &key(9), Do::Job(Job::Replay));
            m.add(Icon::Stop, tr("不再留着刚过去的", "Stop keeping the last while"), "", Do::EndReplay);
        } else {
            m.add(Icon::Clock, tr("随时能存刚过去的一段", "Keep the last while"), &key(9), Do::Job(Job::Replay));
        }
        m.add(Icon::History, tr("历史", "History"), &key(7), Do::Job(Job::History)).split = true;
        m.add(Icon::Picture, tr("打开图片", "Open a picture"), "", Do::Open);
        m.add(Icon::Pin, tr("贴剪贴板", "Pin the clipboard"), &key(1), Do::Job(Job::PinClipboard));
        let mut split = true;
        if self.pins.iter().any(|p| p.through) {
            m.add(Icon::Through, tr("让贴图能点", "Make pins clickable"), "", Do::SolidPins).split = split;
            split = false;
        }
        if !self.pins.is_empty() {
            m.add(Icon::Trash, tr("关掉所有贴图", "Close all pins"), "", Do::ClosePins).split = split;
        }
        m.add(Icon::Sliders, tr("设置", "Settings"), "", Do::Settings).split = true;
        m.add(Icon::Power, tr("退出", "Quit"), "", Do::Quit);
        self.open_popup(b, m, at, None);
    }

    fn open_popup(&mut self, b: &mut dyn Backend, menu: Menu<Do>, at: Point, pin: Option<WinId>) {
        self.close_popup(b);
        let (w, h) = menu.size(&self.fonts);
        let screen = b.screen_at(at).0;
        let x = if at.x + w <= screen.right() { at.x } else { at.x - w };
        let y = if at.y + h <= screen.bottom() { at.y } else { at.y - h };
        let r = rect(x, y, w, h).clamp_into(&screen);
        if let Ok(win) = b.open(Role::Menu, r) {
            b.cursor(win, Cursor::Hand);
            self.popup = Some(Popup { win, r, menu, pin });
            self.paint_popup(b);
        }
    }

    fn paint_popup(&mut self, b: &mut dyn Backend) {
        if let Some(p) = &self.popup {
            let f = self.fonts.clone();
            b.paint(p.win, &[p.r], &mut |c| p.menu.paint(c, &f));
        }
    }

    pub(super) fn close_popup(&mut self, b: &mut dyn Backend) {
        if let Some(p) = self.popup.take() {
            b.close(p.win);
        }
    }

    pub(super) fn popup_input(&mut self, b: &mut dyn Backend, i: Input) {
        let Some(p) = &mut self.popup else { return };
        let n = p.menu.items.len();
        let mut pick = None;
        match i {
            Input::Move(at, _) => {
                let h = if p.r.contains(at) { p.menu.at(at - pt(p.r.x, p.r.y)) } else { None };
                if h != p.menu.hover {
                    p.menu.hover = h;
                    self.paint_popup(b);
                }
                return;
            }
            Input::Up { at, .. } if p.r.contains(at) => pick = p.menu.at(at - pt(p.r.x, p.r.y)),
            Input::Down { at, .. } if p.r.contains(at) => return,
            Input::Down { .. } => {}
            Input::Key(Key::Down | Key::Up, _) => {
                let d = if matches!(i, Input::Key(Key::Down, _)) { 1 } else { n - 1 };
                p.menu.hover = Some(p.menu.hover.map_or(if d == 1 { 0 } else { n - 1 }, |h| (h + d) % n));
                return self.paint_popup(b);
            }
            Input::Key(Key::Enter, _) => pick = p.menu.hover,
            Input::Key(Key::Esc, _) => {}
            _ => return,
        }
        let what = pick.map(|i| (p.menu.items[i].what, p.pin));
        self.close_popup(b);
        let Some((what, pin)) = what else { return };
        match what {
            Do::Job(j) => self.ask(b, Ask::job(j)),
            Do::EndReplay => self.end_replay(b),
            Do::LateShot => self.ask(b, Ask { later: true, ..Ask::job(Job::Shot) }),
            Do::Open => self.ask(b, Ask { choose: true, ..Ask::default() }),
            Do::Settings => self.open_settings(b, Page::Keys),
            Do::Quit => self.quit(b),
            Do::SolidPins => self.solid_pins(b),
            Do::ClosePins => self.close_pins(b),
            _ => {
                if let Some(n) = self.pins.iter().position(|p| Some(p.win) == pin) {
                    self.pin_do(b, n, what);
                }
            }
        }
    }
}

/// Clipboard text as a note to pin; a colour value becomes a colour card.
fn text_card(f: &Fonts, text: &str, s: f32) -> Image {
    let t = ui::theme();
    let px = 15.0 * s;
    let pad = (16.0 * s) as i32;
    let one = text.trim();
    let color = one.strip_prefix('#').filter(|h| h.len() == 6).and_then(|h| u32::from_str_radix(h, 16).ok()).map(|c| c | 0xFF000000);
    if let Some(c) = color {
        let (w, h) = ((150.0 * s) as i32, (120.0 * s) as i32);
        let mut img = Image::filled(w, h, c);
        f.put_centered(&mut Canvas::on(&mut img, pt(0, 0)), &hex(c), rect(0, 0, w, h), px, ui::contrast(c));
        return img;
    }
    let text: String = text.replace('\t', "    ").chars().take(6000).collect();
    let mut lines = f.wrap(&text, px, Some(640.0 * s));
    lines.truncate(80);
    let (base, lh) = f.metrics(px);
    let w = lines.iter().fold(0.0f32, |a, l| a.max(l.width)).ceil() as i32 + 2 * pad;
    let h = lines.len() as i32 * lh as i32 + 2 * pad;
    let mut img = Image::filled(w, h, t.panel);
    let mut c = Canvas::on(&mut img, pt(0, 0));
    for (i, l) in lines.iter().enumerate() {
        f.draw(&mut c, l, pad as f32, pad + i as i32 * lh as i32 + base as i32, px, t.text);
    }
    img
}
