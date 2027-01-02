//! The bars below the chosen area: where they go, what is on them.

use super::*;
use crate::look::BLENDS;

type Group = Vec<(Cmd, Face, bool, String)>;

impl Editor {
    // ---- layout ------------------------------------------------------------------------

    pub(super) fn sel_side(&self, p: Point) -> Option<u8> {
        let s = self.scale();
        let out = self.sel.grow((7.0 * s) as i32);
        let inn = self.sel.grow(-(4.0 * s) as i32);
        if !out.contains(p) || (inn.contains(p) && !inn.is_empty()) {
            return None;
        }
        let near = |a: i32, b: i32| (a - b).abs() as f32 <= 11.0 * s;
        let mut side = 0;
        if near(p.x, self.sel.x) {
            side |= 1;
        } else if near(p.x, self.sel.right()) {
            side |= 4;
        }
        if near(p.y, self.sel.y) {
            side |= 2;
        } else if near(p.y, self.sel.bottom()) {
            side |= 8;
        }
        (side != 0).then_some(side)
    }

    pub(super) fn shows_tools(&self) -> bool {
        !self.choosing
            && self.quick.is_none()
            && self.ruler.is_none()
            && !matches!(self.drag, Drag::SelMove { .. } | Drag::SelEdge { .. } | Drag::Region { .. } | Drag::Draw { .. })
    }

    /// Main bar, then the property bar if the tool has properties.
    pub(super) fn bars(&self) -> Vec<Rect> {
        let mut v: Vec<Rect> = Vec::new();
        for b in self.layout().0 {
            v.push(b);
        }
        v
    }

    pub(super) fn layout(&self) -> (Vec<Rect>, Vec<Btn>) {
        if !self.shows_tools() {
            return (Vec::new(), Vec::new());
        }
        let s = self.scale();
        let u = |v: f32| (v * s).round() as i32;
        let (cell, pad, gap, sep) = (u(34.0), u(5.0), u(2.0), u(11.0));
        let mon = self.screen_at(pt(self.sel.right() - 1, self.sel.bottom() - 1));

        #[allow(clippy::type_complexity)]
        let mut main: Vec<Vec<(Cmd, Icon, bool, bool, String)>> = vec![Vec::new(); 4];
        for (i, t) in TOOLS.iter().enumerate() {
            main[0].push((Cmd::Tool(*t), t.icon(), self.tool == Some(*t), false, format!("{}  {}", t.name(), (i + 1) % 10)));
        }
        main[1].push((Cmd::Undo, Icon::Undo, false, self.undo.is_empty(), format!("{}  {CTRL}Z", tr("撤销", "Undo"))));
        main[1].push((Cmd::Redo, Icon::Redo, false, self.redo.is_empty(), format!("{}  {CTRL}Y", tr("重做", "Redo"))));
        if self.view.is_none() {
            main[2].push((Cmd::Scroll, Icon::Scroll, false, false, format!("{}  {CTRL}L", tr("长截图", "Scrolling capture"))));
            main[2].push((Cmd::Record, Icon::Film, false, false, format!("{}  V", tr("录屏", "Record"))));
        }
        main[2].push((
            Cmd::Ocr,
            Icon::Ocr,
            self.reading.is_some(),
            false,
            format!("{}  O", tr("识别文字、二维码和条码", "Read text, QR codes and bar codes")),
        ));
        let talks = self.talk.is_some();
        let tip = if talks { tr("原文和译文切换", "Original or translation") } else { tr("原地翻译", "Translate in place") };
        main[2].push((Cmd::Translate, Icon::Translate, talks, false, format!("{tip}  T")));
        main[2].push((Cmd::Pin, Icon::Pin, false, false, format!("{}  {PIN}", tr("贴在屏幕上", "Pin to screen"))));
        if self.view.is_some() {
            main[2].push((Cmd::Turn, Icon::Turn, false, false, tr("右转 90 度", "Turn right").into()));
            main[2].push((Cmd::Flip, Icon::Flip, false, false, tr("左右翻转", "Mirror").into()));
        }
        let dressed = self.styling || !self.look.is_plain();
        main[2].push((Cmd::Looks, Icon::Backdrop, dressed, false, format!("{}  F", tr("圆角、阴影和背景", "Corners, shadow and backdrop"))));
        main[3].push((Cmd::Close, Icon::Close, false, false, format!("{}  Esc", tr("退出", "Cancel"))));
        main[3].push((Cmd::Save, Icon::Save, false, false, format!("{}  {CTRL}S", tr("保存", "Save"))));
        main[3].push((Cmd::Done, Icon::Check, false, false, format!("{}  Enter", tr("复制并完成", "Copy and finish"))));

        let n: i32 = main.iter().map(|g| g.len() as i32).sum();
        let bar_w = pad * 2 + n * cell + (n - 1) * gap + 3 * sep;
        let bar_h = cell + pad * 2;
        let props = self.props();
        let props_h = u(38.0);
        let props_w =
            if props.is_empty() { 0 } else { pad * 2 + props.iter().flatten().map(|b| u(b.1.width())).sum::<i32>() + (props.len() as i32 - 1) * sep };

        // Room is reserved for both bars, so nothing jumps when a tool opens.
        let m = u(8.0);
        let need = bar_h + u(6.0) + props_h + m;
        let (bar_y, props_y) = if self.sel.bottom() + m + need <= mon.bottom() {
            (self.sel.bottom() + m, self.sel.bottom() + m + bar_h + u(6.0))
        } else if self.sel.y - m - need >= mon.y {
            (self.sel.y - m - bar_h, self.sel.y - m - bar_h - u(6.0) - props_h)
        } else {
            let y = self.sel.bottom().min(mon.bottom()) - m - bar_h;
            (y, y - u(6.0) - props_h)
        };
        let place = |w: i32, y: i32, h: i32| rect((self.sel.right() - w).clamp(mon.x + m, (mon.right() - m - w).max(mon.x + m)), y, w, h);
        let bar = place(bar_w, bar_y, bar_h);
        let mut rects = vec![bar];
        let mut btns = Vec::new();
        let mut x = bar.x + pad;
        for (gi, g) in main.into_iter().enumerate() {
            if gi > 0 {
                x += sep - gap;
            }
            for (cmd, ic, on, off, tip) in g {
                btns.push(Btn { r: rect(x, bar.y + pad, cell, cell), cmd, face: Face::Icon(ic), on, off, tip });
                x += cell + gap;
            }
        }
        if !props.is_empty() {
            let r = place(props_w, props_y, props_h);
            rects.push(r);
            let mut x = r.x + pad;
            for (gi, g) in props.into_iter().enumerate() {
                if gi > 0 {
                    x += sep;
                }
                for (cmd, face, on, tip) in g {
                    let w = u(face.width());
                    btns.push(Btn { r: rect(x, r.y, w, r.h), cmd, face, on, off: false, tip });
                    x += w;
                }
            }
        }
        (rects, btns)
    }

    /// Groups of property buttons for the current tool.
    pub(super) fn props(&self) -> Vec<Group> {
        let Some(t) = self.current_tool() else {
            return if self.styling { self.look_props() } else { self.talk_props() };
        };
        let mut v = Vec::new();
        let p = &self.prefs;
        if let Some(sizes) = t.sizes() {
            let now = p.sizes[t as usize];
            let near = sizes.iter().enumerate().min_by(|a, b| (a.1 - now).abs().total_cmp(&(b.1 - now).abs())).unwrap().0;
            v.push(
                sizes
                    .iter()
                    .enumerate()
                    .map(|(i, &z)| {
                        let tip = format!("{} {}  {}", tr("粗细", "Size"), if i == near { now } else { z }, tr("滚轮微调", "wheel adjusts"));
                        (Cmd::Size(z), Face::Dot([5.0, 9.0, 14.0][i]), i == near, tip)
                    })
                    .collect(),
            );
        }
        let pair = |a: (Cmd, Icon, bool, &str), b: (Cmd, Icon, bool, &str)| {
            vec![(a.0, Face::Icon(a.1), a.2, a.3.to_string()), (b.0, Face::Icon(b.1), b.2, b.3.to_string())]
        };
        match t {
            Tool::Rect | Tool::Ellipse => v.push(pair(
                (Cmd::Fill(false), Icon::Outline, !p.filled, tr("空心", "Outline")),
                (Cmd::Fill(true), Icon::Solid, p.filled, tr("实心", "Filled")),
            )),
            Tool::Arrow => v.push(vec![
                (Cmd::Line(0), Face::Icon(Icon::Arrow), p.line == 0, tr("箭头，拖中间的点能弄弯", "Arrow; its middle handle bends it").into()),
                (Cmd::Line(1), Face::Icon(Icon::Curve), p.line == 1, tr("弯箭头", "Curved arrow").into()),
                (Cmd::Line(2), Face::Icon(Icon::Line), p.line == 2, tr("直线", "Line").into()),
            ]),
            Tool::Marker => {
                v.push(vec![(Cmd::Snap, Face::Icon(Icon::Snap), p.snap, tr("自动贴齐一行文字", "Straightens along a row of text").into())])
            }
            Tool::Text => v.push(vec![
                (Cmd::Text(TextLook::Plain), Face::Icon(Icon::TextPlain), p.look == TextLook::Plain, tr("普通", "Plain").into()),
                (Cmd::Text(TextLook::Outlined), Face::Icon(Icon::TextOutline), p.look == TextLook::Outlined, tr("描边", "Outlined").into()),
                (Cmd::Text(TextLook::Filled), Face::Icon(Icon::TextFilled), p.look == TextLook::Filled, tr("底色", "On colour").into()),
            ]),
            Tool::Hide => {
                v.push(vec![(
                    Cmd::Cover,
                    Face::Icon(Icon::Shield),
                    false,
                    format!(
                        "{}  A",
                        tr(
                            "自动找出邮箱、电话、卡号、证件号和密钥，全部盖住",
                            "Find addresses, phone, card and ID numbers and keys, and cover them all"
                        )
                    ),
                )]);
                v.push(pair(
                    (Cmd::Brush(false), Icon::Boxed, !p.brush, tr("框选", "Box")),
                    (Cmd::Brush(true), Icon::Brush, p.brush, tr("涂抹", "Brush")),
                ));
                v.push(vec![
                    (
                        Cmd::How(Hide::Pixels),
                        Face::Icon(Icon::Mosaic),
                        p.how == Hide::Pixels,
                        tr("马赛克，还原不了", "Mosaic, cannot be undone by others").into(),
                    ),
                    (
                        Cmd::How(Hide::Blur),
                        Face::Icon(Icon::Blur),
                        p.how == Hide::Blur,
                        tr("模糊，还原不了", "Blur, cannot be undone by others").into(),
                    ),
                    (Cmd::How(Hide::Solid), Face::Icon(Icon::Solid), p.how == Hide::Solid, tr("纯色盖住", "Solid cover").into()),
                ]);
            }
            _ => {}
        }
        if !matches!(t, Tool::Spotlight) && (t != Tool::Hide || p.how == Hide::Solid) {
            let now = p.colors[t.palette()];
            let mut c: Vec<_> =
                SWATCHES.iter().enumerate().map(|(i, &c)| (Cmd::Color(c), Face::Swatch(c), now == c, ui::swatch_name(i).into())).collect();
            if !SWATCHES.contains(&now) {
                c.push((Cmd::Color(now), Face::Swatch(now), true, hex(now)));
            }
            c.push((Cmd::Pick, Face::Icon(Icon::Dropper), self.picking, tr("从屏幕上取色", "Pick from screen").into()));
            v.push(c);
        }
        if self.active.is_some() && self.typing.is_none() {
            v.push(vec![(Cmd::Delete, Face::Icon(Icon::Trash), false, format!("{}  Del", tr("删除", "Delete")))]);
        }
        v
    }

    /// The row about the finished picture.
    fn look_props(&self) -> Vec<Group> {
        let l = &self.look;
        let dress = |d, ic, tip: &str| (Cmd::Dress(d), Face::Icon(ic), l.dress == d, tip.to_string());
        let mut v = vec![vec![
            dress(Dress::Plain, Icon::Outline, tr("原图，什么都不加", "As it is")),
            dress(Dress::Clear, Icon::Round, tr("圆角和阴影，四周透明", "Round corners and a shadow, nothing behind")),
            dress(Dress::Back, Icon::Backdrop, tr("放在背景上", "On a backdrop")),
        ]];
        if l.is_plain() {
            return v;
        }
        let sizes = [(20, 5.0), (40, 9.0), (72, 14.0)];
        let near = sizes.iter().min_by_key(|s| (s.0 as i32 - l.pad as i32).abs()).unwrap().0;
        let tip = |z| format!("{} {}  {}", tr("留白", "Room"), if z == near { l.pad } else { z }, tr("滚轮微调", "wheel adjusts"));
        v.push(sizes.iter().map(|&(z, d)| (Cmd::Pad(z), Face::Dot(d), z == near, tip(z))).collect());
        if l.dress == Dress::Back {
            let tone = self.tone();
            let on = |g| l.ground == g;
            let mut g: Group = vec![(
                Cmd::Ground(Ground::Auto),
                Face::Blend(tone.0, tone.1),
                on(Ground::Auto),
                tr("跟图片的颜色走", "Goes with the picture").into(),
            )];
            for (i, b) in BLENDS.iter().enumerate() {
                let to = Ground::Blend(i as u8);
                g.push((Cmd::Ground(to), Face::Blend(b.2, b.3), on(to), tr(b.0, b.1).into()));
            }
            for c in [0xFFFFFFFF, 0xFF1F2328] {
                g.push((Cmd::Ground(Ground::Color(c)), Face::Swatch(c), on(Ground::Color(c)), hex(c)));
            }
            if let Ground::Color(c) = l.ground
                && !matches!(c, 0xFFFFFFFF | 0xFF1F2328)
            {
                g.push((Cmd::Ground(l.ground), Face::Swatch(c), true, hex(c)));
            }
            v.push(g);
            v.push(vec![
                (Cmd::Ground(Ground::Wallpaper), Face::Icon(Icon::Desktop), on(Ground::Wallpaper), tr("桌面壁纸", "The desktop's picture").into()),
                (
                    Cmd::Ground(Ground::Picture),
                    Face::Icon(Icon::Picture),
                    on(Ground::Picture),
                    tr("自己的图片，再点一下换一张", "A picture of yours; press again for another").into(),
                ),
                (Cmd::Ratio, Face::Ratio(l.ratio), l.ratio > 0, format!("{} {}", tr("比例", "Shape"), l.ratio_name())),
            ]);
        }
        v
    }

    pub(super) fn button_at(&self, p: Point) -> Option<Btn> {
        if let Some(b) = self.talk_buttons().into_iter().find(|b| b.r.contains(p)) {
            return Some(b);
        }
        if let Some(b) = self.reading_buttons().into_iter().find(|b| b.r.contains(p)) {
            return Some(b);
        }
        self.layout().1.into_iter().find(|b| b.r.contains(p))
    }

    pub(super) fn lens_rect(&self) -> Option<Rect> {
        let dragging = matches!(self.drag, Drag::Region { .. } | Drag::SelEdge { .. } | Drag::Press(_));
        if !(self.choosing || dragging || self.picking) || self.help {
            return None;
        }
        let shot = self.shot_at(self.pointer);
        let u = |v: f32| (v * shot.scale).round() as i32;
        let (w, h) = (self.lens_cell(shot.scale) * 17, self.lens_cell(shot.scale) * 11 + u(50.0));
        let (dx, dy) = (u(18.0), u(22.0));
        let p = self.pointer;
        let screen = self.screen_at(p);
        let x = if p.x + dx + w < screen.right() { p.x + dx } else { p.x - dx - w };
        let y = if p.y + dy + h < screen.bottom() { p.y + dy } else { p.y - dy - h };
        Some(rect(x, y, w, h))
    }

    pub(super) fn lens_cell(&self, s: f32) -> i32 {
        ((9.0 * s).round() as i32).max(5)
    }

    pub(super) fn label(&self) -> (String, Rect) {
        let s = self.scale();
        let (w, h) = self.out.unwrap_or((self.sel.w, self.sel.h));
        let text = match &self.sizing {
            Some(t) if t.is_empty() => tr("输入宽×高，按 Enter", "Type width × height, Enter").into(),
            Some(t) => format!("{t}▏"),
            None => format!("{w} × {h}"),
        };
        let w = self.fonts.width(&text, 12.5 * s) as i32 + (16.0 * s) as i32;
        let h = (24.0 * s) as i32;
        let mon = self.screen_at(pt(self.sel.x, self.sel.y));
        let gap = (6.0 * s) as i32;
        let above = self.sel.y - gap - h;
        let y = if above >= mon.y { above } else { self.sel.y + gap };
        let x = if above >= mon.y { self.sel.x } else { self.sel.x + gap };
        (text, rect(x, y, w, h).clamp_into(&mon))
    }

    pub(super) fn tip(&self) -> Option<(String, Rect)> {
        let (rects, btns) = self.layout();
        let b = btns.iter().find(|b| Some(b.cmd) == self.hover && b.r.contains(self.pointer))?;
        if b.tip.is_empty() || self.tongue_list().is_some() {
            return None;
        }
        let s = self.scale();
        let w = self.fonts.width(&b.tip, 12.5 * s) as i32 + (18.0 * s) as i32;
        let h = (27.0 * s) as i32;
        let mon = self.screen_at(b.r.center());
        // Beside the pair of bars, never over them.
        let all = rects.iter().fold(Rect::EMPTY, |a, r| a.union(r));
        let gap = (7.0 * s) as i32;
        let y = if all.bottom() + gap + h <= mon.bottom() { all.bottom() + gap } else { all.y - gap - h };
        Some((b.tip.clone(), rect(b.r.center().x - w / 2, y, w, h).clamp_into(&mon.grow(-(4.0 * s) as i32))))
    }

    pub(super) fn toast_rect(&self, text: &str) -> Rect {
        let s = self.scale();
        let w = self.fonts.width(text, 15.0 * s) as i32 + (36.0 * s) as i32;
        let h = (44.0 * s) as i32;
        let mon = self.screen_at(if self.choosing { self.pointer } else { self.sel.center() });
        rect(mon.center().x - w / 2, mon.y + mon.h / 6, w, h)
    }

    pub(super) fn paint_bars(&self, c: &mut Canvas, s: f32) {
        let (rects, btns) = self.layout();
        let t = theme();
        for r in &rects {
            if c.sees(panel_bounds(*r, s)) {
                panel(c, *r, 11.0 * s, s);
            }
        }
        let mut last: Option<&Btn> = None;
        for b in &btns {
            // A hairline where a group ends.
            if let Some(l) = last
                && l.r.y == b.r.y
                && b.r.x - l.r.right() > (4.0 * s) as i32
            {
                let x = (l.r.right() + b.r.x) / 2;
                let m = b.r.h / 4;
                c.fill_rect(rect(x, b.r.y + m, (1.0 * s).max(1.0) as i32, b.r.h - 2 * m), t.line);
            }
            last = Some(b);
            if !c.sees(b.r) {
                continue;
            }
            let hot = self.hover == Some(b.cmd) && !b.off;
            match b.face {
                Face::Icon(ic) => {
                    let side = b.r.w.min(b.r.h);
                    let box_ = rect(b.r.x + (b.r.w - side) / 2, b.r.y + (b.r.h - side) / 2, side, side);
                    let inner = if b.r.h > b.r.w { box_.grow(-(1.0 * s) as i32) } else { box_ };
                    let size = ((if side as f32 > 32.0 * s { 20.0 } else { 18.0 }) * s).round() as i32;
                    let ink = if b.cmd == Cmd::Done {
                        c.fill_rrect(inner, 8.0 * s, if hot { mix(t.accent, t.text, 30) } else { t.accent });
                        t.on_accent
                    } else if b.on {
                        c.fill_rrect(inner, 8.0 * s, t.soft_accent);
                        t.accent
                    } else {
                        if hot {
                            c.fill_rrect(inner, 8.0 * s, t.hover);
                        }
                        if b.off {
                            with_alpha(t.faint, 110)
                        } else if b.cmd == Cmd::Close {
                            0xFFE5484D
                        } else {
                            t.text
                        }
                    };
                    icon(c, ic, box_, size, ink);
                }
                Face::Word(_) => self.paint_word(c, b, s),
                Face::Swatch(col) => {
                    let (x, y) = (b.r.x as f32 + b.r.w as f32 / 2.0, b.r.y as f32 + b.r.h as f32 / 2.0);
                    let r = if hot { 8.5 } else { 7.5 } * s;
                    if b.on {
                        c.circle(x, y, 10.5 * s, t.accent);
                        c.circle(x, y, 8.8 * s, t.panel);
                    }
                    c.circle(x, y, r, with_alpha(t.text, 60));
                    c.circle(x, y, r - 1.0, col);
                }
                Face::Blend(a, z) => {
                    let (x, y) = (b.r.x as f32 + b.r.w as f32 / 2.0, b.r.y as f32 + b.r.h as f32 / 2.0);
                    if b.on {
                        c.circle(x, y, 10.5 * s, t.accent);
                        c.circle(x, y, 8.8 * s, t.panel);
                    }
                    c.circle(x, y, if hot { 8.5 } else { 7.5 } * s, a);
                    let mut p = Path::new();
                    let r = (if hot { 8.5 } else { 7.5 }) * s;
                    // The other half, cut along the diagonal.
                    let k = r * std::f32::consts::FRAC_1_SQRT_2;
                    p.move_to(x + k, y - k);
                    p.cubic_to(x + k * 1.9, y - k * 0.1, x + k * 0.9, y + k * 1.9, x - k, y + k);
                    p.close();
                    c.fill(&p, z);
                }
                Face::Ratio(n) => {
                    let side = b.r.w - (2.0 * s) as i32;
                    let box_ = rect(b.r.x + (b.r.w - side) / 2, b.r.y + (b.r.h - side) / 2, side, side);
                    if b.on || hot {
                        c.fill_rrect(box_, 8.0 * s, if b.on { t.soft_accent } else { t.hover });
                    }
                    let (w, h) = if n == 0 { (4, 3) } else { RATIOS[n as usize] };
                    let k = 17.0 * s / w.max(h) as f32;
                    let (w, h) = ((w as f32 * k) as i32, (h as f32 * k) as i32);
                    let o = rect(box_.center().x - w / 2, box_.center().y - h / 2, w, h);
                    c.stroke_rrect(o, 2.0 * s, 1.6 * s, if b.on { t.accent } else { t.text });
                }
                Face::Dot(d) => {
                    let (x, y) = (b.r.x as f32 + b.r.w as f32 / 2.0, b.r.y as f32 + b.r.h as f32 / 2.0);
                    if b.on || hot {
                        let side = b.r.w - (2.0 * s) as i32;
                        let box_ = rect(b.r.x + (b.r.w - side) / 2, b.r.y + (b.r.h - side) / 2, side, side);
                        c.fill_rrect(box_, 8.0 * s, if b.on { t.soft_accent } else { t.hover });
                    }
                    c.circle(x, y, d / 2.0 * s, if b.on { t.accent } else { t.text });
                }
            }
        }
    }
}

impl Face {
    fn width(self) -> f32 {
        match self {
            Face::Swatch(_) | Face::Blend(..) => 24.0,
            Face::Word(w) => w.chars().map(|c| if c as u32 >= 0x2E80 { 13.0 } else { 7.4 }).sum::<f32>() + 20.0,
            _ => 30.0,
        }
    }
}
