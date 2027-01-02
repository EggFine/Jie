//! Text found in a picture: where every part of it stands, which part the
//! pointer is on, and how it reads once it is no longer a picture.

use crate::geom::{Point, Rect, rect};
use crate::image::Image;
use crate::{both, order};

/// One row of text.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub r: Rect,
    pub text: String,
    parts: Vec<Part>,
}

/// A piece whose place is known: a word, or a few characters.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    from: usize,
    to: usize,
    x: i32,
    w: i32,
}

fn wide(c: char) -> bool {
    c as u32 >= 0x2E80
}

/// Share of a word's width, near enough to tell its letters apart.
fn weight(c: char) -> f32 {
    match c {
        _ if wide(c) => 2.0,
        'i' | 'j' | 'l' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' | 'I' => 0.5,
        'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '-' | '/' | ' ' => 0.7,
        'm' | 'w' | 'M' | 'W' | '@' => 1.5,
        _ if c.is_uppercase() => 1.25,
        _ => 1.0,
    }
}

impl Row {
    pub fn word(r: Rect, text: &str) -> Row {
        let text = text.trim().to_string();
        let parts = vec![Part { from: 0, to: text.len(), x: r.x, w: r.w }];
        Row { r, text, parts }
    }

    /// Add what stands to the right. No space between Chinese characters.
    pub fn join(&mut self, o: Row) {
        let gap = o.r.x - self.r.right();
        let both = self.text.chars().last().is_some_and(wide) && o.text.chars().next().is_some_and(wide);
        if !self.text.is_empty() && (!both || gap > self.r.h.max(o.r.h)) {
            self.text.push(' ');
        }
        let at = self.text.len();
        self.text.push_str(&o.text);
        self.parts.extend(o.parts.iter().map(|p| Part { from: p.from + at, to: p.to + at, ..*p }));
        self.r = self.r.union(&o.r);
    }

    /// For handing rows from one process to another.
    pub fn to_line(&self) -> String {
        let parts: Vec<String> = self.parts.iter().map(|p| format!("{},{},{},{}", p.from, p.to, p.x, p.w)).collect();
        format!("{} {} {} {} {}\t{}", self.r.x, self.r.y, self.r.w, self.r.h, parts.join(";"), self.text)
    }

    pub fn from_line(s: &str) -> Option<Row> {
        let (head, text) = s.split_once('\t')?;
        let mut v = head.split(' ');
        let mut n = || v.next()?.parse::<i32>().ok();
        let r = rect(n()?, n()?, n()?, n()?);
        let mut parts = Vec::new();
        for p in v.next()?.split(';') {
            let n: Vec<i32> = p.split(',').filter_map(|v| v.parse().ok()).collect();
            let [from, to, x, w] = n[..] else { return None };
            let (from, to) = (from as usize, to as usize);
            if !(from <= to && text.is_char_boundary(from) && text.is_char_boundary(to)) {
                return None;
            }
            parts.push(Part { from, to, x, w });
        }
        Some(Row { r, text: text.into(), parts })
    }

    pub fn offset(&mut self, dx: i32, dy: i32) {
        self.r = self.r.offset(dx, dy);
        self.parts.iter_mut().for_each(|p| p.x += dx);
    }

    /// Left edge of the character at this byte.
    fn x_of(&self, at: usize) -> i32 {
        let mut x = self.r.x;
        for p in &self.parts {
            if at <= p.from {
                return if at == p.from { p.x } else { (x + p.x) / 2 };
            }
            if at < p.to {
                let sum = |s: &str| s.chars().map(weight).sum::<f32>();
                let all = sum(&self.text[p.from..p.to]).max(0.1);
                return p.x + (p.w as f32 * sum(&self.text[p.from..at]) / all) as i32;
            }
            x = p.x + p.w;
        }
        x
    }

    /// Right edge of the character before this byte.
    fn end_of(&self, at: usize) -> i32 {
        self.parts.iter().find(|p| p.to == at).map_or_else(|| self.x_of(at), |p| p.x + p.w)
    }

    pub fn span(&self, from: usize, to: usize) -> Rect {
        if from >= to {
            return Rect::EMPTY;
        }
        let (a, b) = (self.x_of(from), self.end_of(to));
        rect(a, self.r.y, (b - a).max(1), self.r.h)
    }

    /// The gap between two characters nearest to `x`.
    pub fn byte_at(&self, x: i32) -> usize {
        let ends = self.text.char_indices().map(|(i, c)| (i, i + c.len_utf8()));
        for (a, b) in ends {
            if x < (self.x_of(a) + self.end_of(b)) / 2 {
                return a;
            }
        }
        self.text.len()
    }

    /// The word, or run of Chinese between punctuation, around a byte.
    pub fn word_at(&self, at: usize) -> (usize, usize) {
        let class = |c: char| match c {
            _ if c.is_whitespace() => 0,
            _ if wide(c) && c.is_alphanumeric() => 1,
            _ if c.is_alphanumeric() || c == '_' => 2,
            _ => 3,
        };
        let chars: Vec<(usize, char)> = self.text.char_indices().collect();
        let Some(i) = chars.iter().rposition(|c| c.0 <= at.min(self.text.len().saturating_sub(1))) else {
            return (0, 0);
        };
        let k = class(chars[i].1);
        let a = (0..i).rev().take_while(|&j| class(chars[j].1) == k).last().unwrap_or(i);
        let b = (i..chars.len()).take_while(|&j| class(chars[j].1) == k).last().unwrap_or(i);
        (chars[a].0, chars[b].0 + chars[b].1.len_utf8())
    }
}

/// Recognisers hand out one visual row in several pieces: put them together again.
pub fn in_rows(mut pieces: Vec<Row>) -> Vec<Row> {
    order(&mut pieces, |l| l.r.center().y as i64);
    let mut lines: Vec<Vec<Row>> = Vec::new();
    for p in pieces {
        match lines.last_mut() {
            Some(l) if (l[0].r.center().y - p.r.center().y).abs() < l[0].r.h.min(p.r.h) / 2 => l.push(p),
            _ => lines.push(vec![p]),
        }
    }
    let mut out: Vec<Row> = Vec::new();
    for mut line in lines {
        order(&mut line, |l| l.r.x as i64);
        let first = out.len();
        for p in line {
            match out.get_mut(first..).and_then(|o| o.last_mut()) {
                // The same words twice, once cut short.
                Some(b) if b.r.right() - p.r.x > b.r.w.min(p.r.w) / 2 => {
                    if p.text.len() > b.text.len() {
                        *b = p;
                    }
                }
                Some(b) if p.r.x - b.r.right() < p.r.h.max(b.r.h) * 3 / 2 => b.join(p),
                _ => out.push(p),
            }
        }
    }
    // Icons and lines read as stray dashes.
    out.retain(|l| l.text.chars().any(char::is_alphanumeric));
    out
}

/// How high the lines of text in a picture usually are, without reading any: the height of
/// the bands that have something in them, seen through narrow strips.
pub fn usual_height(img: &Image) -> Option<i32> {
    const WIDE: usize = 160;
    let w = img.w as usize;
    let light = |p: u32| ((p >> 16 & 255) * 2 + (p >> 8 & 255) * 5 + (p & 255)) as i32 / 8;
    let mut high: Vec<i32> = Vec::new();
    for x in (0..w).step_by(WIDE) {
        let (to, mut band) = ((x + WIDE).min(w), 0);
        for y in 0..=img.h as usize {
            // Letters change from dark to light again and again; the edge of a box once.
            let busy =
                img.px.get(y * w + x..y * w + to).is_some_and(|row| row.windows(2).filter(|p| (light(p[0]) - light(p[1])).abs() > 48).count() >= 5);
            if busy {
                band += 1;
            } else {
                if (6..=90).contains(&band) {
                    high.push(band);
                }
                band = 0;
            }
        }
    }
    crate::order(&mut high, |h| *h as i64);
    high.get(high.len() / 2).copied()
}

/// The same picture read twice: first by one that knows Chinese, then by one that knows the
/// letters of the west. Each is believed where it is at home.
pub fn best_of(chinese: Vec<Row>, latin: Vec<Row>) -> Vec<Row> {
    let same = |a: &Row, b: &Row| {
        let (y, x) = ((a.r.center().y - b.r.center().y).abs(), a.r.right().min(b.r.right()) - a.r.x.max(b.r.x));
        y < a.r.h.min(b.r.h) / 2 && x > a.r.w.min(b.r.w) / 2
    };
    let eastern = |r: &Row| r.text.chars().any(|c| matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xAC00..=0xD7AF));
    let (keep, rest): (Vec<Row>, Vec<Row>) = chinese.into_iter().partition(eastern);
    let mut out: Vec<Row> = latin.into_iter().filter(|l| !keep.iter().any(|k| same(k, l))).collect();
    // What only the first one saw, or saw more of.
    for r in rest {
        let better: Vec<usize> = (0..out.len()).filter(|i| same(&out[*i], &r)).collect();
        let wide = better.iter().map(|i| out[*i].r.w).sum::<i32>();
        if r.r.w > wide * 5 / 4 {
            better.iter().rev().for_each(|i| _ = out.remove(*i));
            out.push(r);
        }
    }
    out.extend(keep);
    out
}

/// A place in the text: row and byte.
pub type Spot = (usize, usize);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub rows: Vec<Row>,
}

impl Page {
    /// Rows in the order in which they are read: column by column, not across.
    pub fn new(rows: Vec<Row>) -> Page {
        let p = Page { rows };
        let order: Vec<usize> = p.blocks().into_iter().flatten().flatten().collect();
        let mut rows: Vec<Option<Row>> = p.rows.into_iter().map(Some).collect();
        Page { rows: order.iter().filter_map(|&i| rows[i].take()).collect() }
    }

    /// The character under `p`, or the nearest one.
    pub fn spot(&self, p: Point) -> Option<Spot> {
        let far = |r: &Rect| {
            let dx = (r.x - p.x).max(p.x - r.right()).max(0) as i64;
            let dy = (r.y - p.y).max(p.y - r.bottom()).max(0) as i64;
            dx * dx + dy * dy * 9
        };
        let i = (0..self.rows.len()).min_by_key(|&i| far(&self.rows[i].r))?;
        Some((i, self.rows[i].byte_at(p.x)))
    }

    pub fn on_text(&self, p: Point) -> bool {
        self.rows.iter().any(|r| r.r.grow(r.r.h / 5).contains(p))
    }

    /// What a selection covers, one box for each row.
    pub fn boxes(&self, a: Spot, b: Spot) -> Vec<Rect> {
        self.cuts(a, b).map(|(r, f, t)| r.span(f, t)).filter(|r| !r.is_empty()).collect()
    }

    fn cuts(&self, a: Spot, b: Spot) -> impl Iterator<Item = (&Row, usize, usize)> {
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        self.rows.iter().enumerate().filter(move |(i, _)| (a.0..=b.0).contains(i)).map(move |(i, r)| {
            let f = if i == a.0 { a.1 } else { 0 };
            let t = if i == b.0 { b.1 } else { r.text.len() };
            (r, f.min(r.text.len()), t.min(r.text.len()))
        })
    }

    /// The text of a selection, in shape.
    pub fn text(&self, a: Spot, b: Spot, shaped: bool) -> String {
        let rows: Vec<Row> = self
            .cuts(a, b)
            .filter(|(_, f, t)| f < t)
            .map(|(r, f, t)| {
                let mut cut = if f == 0 && t == r.text.len() { r.clone() } else { Row::word(r.span(f, t), &r.text[f..t]) };
                // Half a row is still at home where the whole row begins.
                cut.r.x = r.r.x;
                cut
            })
            .collect();
        let p = Page { rows };
        if shaped { p.shaped() } else { p.as_seen() }
    }

    pub fn all(&self) -> (Spot, Spot) {
        ((0, 0), self.rows.last().map_or((0, 0), |r| (self.rows.len() - 1, r.text.len())))
    }

    /// Line by line, with the spaces between and before.
    pub fn as_seen(&self) -> String {
        let left = self.rows.iter().map(|r| r.r.x).min().unwrap_or(0);
        let cell = self.cell();
        let lines = self.lines();
        let mut out = String::new();
        for l in lines {
            let mut col = 0;
            for (n, &i) in l.iter().enumerate() {
                let r = &self.rows[i];
                let want = ((r.r.x - left) as f32 / cell).round() as usize;
                let pad = want.saturating_sub(col).max((n > 0) as usize);
                out.extend(std::iter::repeat_n(' ', pad));
                out.push_str(&r.text);
                col += pad + r.text.chars().map(|c| 1 + wide(c) as usize).sum::<usize>();
            }
            out.push('\n');
        }
        out.trim_end().to_string()
    }

    /// Width of a Latin letter, as most of the text has it.
    fn cell(&self) -> f32 {
        let (mut w, mut n) = (0, 0);
        for r in &self.rows {
            w += r.r.w;
            n += r.text.chars().map(|c| 1 + wide(c) as i32).sum::<i32>();
        }
        (w as f32 / n.max(1) as f32).max(1.0)
    }

    /// Row numbers by visual line, top to bottom, left to right.
    fn lines(&self) -> Vec<Vec<usize>> {
        let mut down: Vec<usize> = (0..self.rows.len()).collect();
        order(&mut down, |&i| self.rows[i].r.center().y as i64);
        let mut lines: Vec<Vec<usize>> = Vec::new();
        for i in down {
            let r = self.rows[i].r;
            match lines.last_mut() {
                Some(l) if (self.rows[l[0]].r.center().y - r.center().y).abs() < self.rows[l[0]].r.h.min(r.h) / 2 => l.push(i),
                _ => lines.push(vec![i]),
            }
        }
        for l in &mut lines {
            order(l, |&i| self.rows[i].r.x as i64);
        }
        lines
    }

    /// Runs of lines whose cells stand below each other.
    fn tables(&self, lines: &[Vec<usize>]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let mut cols: Vec<(i32, i32)> = Vec::new();
            let mut best = i;
            for (j, l) in lines.iter().enumerate().skip(i) {
                let near = j == i || {
                    let (a, b) = (self.rows[lines[j - 1][0]].r, self.rows[l[0]].r);
                    b.y - a.bottom() < a.h.max(b.h) * 2
                };
                if l.len() < 2 || !near {
                    break;
                }
                let mut next = cols.clone();
                next.extend(l.iter().map(|&c| (self.rows[c].r.x, self.rows[c].r.right())));
                order(&mut next, |c| both(c.0, c.1));
                let mut merged: Vec<(i32, i32)> = Vec::new();
                for c in next {
                    match merged.last_mut() {
                        Some(m) if c.0 < m.1 => m.1 = m.1.max(c.1),
                        _ => merged.push(c),
                    }
                }
                // Two cells of a line in one column: no table any more.
                let fits = |l: &[usize]| {
                    let of = |c: usize| merged.iter().position(|m| self.rows[c].r.x < m.1);
                    l.windows(2).all(|w| of(w[0]) != of(w[1]))
                };
                if merged.len() < 2 || !lines[i..=j].iter().all(|l| fits(l)) {
                    break;
                }
                (cols, best) = (merged, j + 1);
            }
            // Columns of running text stand below each other too, but their rows are long.
            let mut lens: Vec<i32> = lines[i..best].iter().flatten().map(|&c| self.rows[c].r.w / self.rows[c].r.h.max(1)).collect();
            order(&mut lens, |l| *l as i64);
            // And a sentence that goes on below itself is no cell.
            let text = |m: &(i32, i32)| {
                let rows: Vec<&Row> = lines[i..best].iter().flatten().map(|&c| &self.rows[c]).filter(|r| r.r.x < m.1 && r.r.right() > m.0).collect();
                rows.len() > 1 && flow(&rows).len() * 2 <= rows.len() + 1 && flow(&rows).len() < rows.len()
            };
            if best - i >= 2 && lens[lens.len() / 2] <= if cols.len() > 2 { 14 } else { 9 } && !cols.iter().any(text) {
                out.push((i, best));
            }
            i = best.max(i + 1);
        }
        out
    }

    /// Blocks in reading order. A block is a list of lines; only a table has lines of several cells.
    fn blocks(&self) -> Vec<Vec<Vec<usize>>> {
        let lines = self.lines();
        let mut out: Vec<Vec<Vec<usize>>> = Vec::new();
        let tables = self.tables(&lines);
        for &(a, b) in &tables {
            out.push(lines[a..b].to_vec());
        }
        let loose = lines.iter().enumerate().filter(|(i, _)| !tables.iter().any(|t| (t.0..t.1).contains(i)));
        let mut open: Vec<Vec<usize>> = Vec::new();
        for &i in loose.flat_map(|l| l.1) {
            let r = self.rows[i].r;
            let fits = |b: &&mut Vec<usize>| {
                let l = self.rows[*b.last().unwrap()].r;
                // A row without tall letters is lower than its neighbours.
                let (gap, h) = (r.y - l.bottom(), (l.h + r.h) / 2);
                // Steps in code go further than the row above reaches.
                let all = b.iter().fold(Rect::EMPTY, |a, &i| a.union(&self.rows[i].r));
                let over = all.right().min(r.right()) - all.x.max(r.x);
                gap * 4 < h * 5 && gap > -h && over > 0 && (l.h - r.h).abs() * 3 <= l.h.max(r.h)
            };
            match open.iter_mut().filter(fits).min_by_key(|b| (self.rows[*b.last().unwrap()].r.x - r.x).abs()) {
                Some(b) => b.push(i),
                None => open.push(vec![i]),
            }
        }
        out.extend(open.into_iter().map(|b| b.into_iter().map(|i| vec![i]).collect()));
        // Next comes the leftmost block with nothing unread above it.
        let area = |b: &Vec<Vec<usize>>| b.iter().flatten().fold(Rect::EMPTY, |a, &i| a.union(&self.rows[i].r));
        let mut left: Vec<(Rect, Vec<Vec<usize>>)> = out.into_iter().map(|b| (area(&b), b)).collect();
        let mut sorted = Vec::new();
        while !left.is_empty() {
            let free = |i: &usize| {
                let r = left[*i].0;
                !left.iter().any(|(o, _)| o.bottom() <= r.y + r.h / 4 && o.y < r.y && o.x < r.right() && r.x < o.right())
            };
            let next = (0..left.len()).filter(free).min_by_key(|&i| (left[i].0.x / 24, left[i].0.y)).unwrap_or(0);
            sorted.push(left.remove(next).1);
        }
        sorted
    }

    /// Paragraphs without the line breaks of the page, code with its indentation,
    /// tables with tabs, ready for a spreadsheet.
    pub fn shaped(&self) -> String {
        let mut out = String::new();
        let mut long = false;
        for b in self.blocks() {
            let table = b.iter().any(|l| l.len() > 1);
            let text = if table {
                self.table(&b)
            } else {
                let rows: Vec<&Row> = b.iter().map(|l| &self.rows[l[0]]).collect();
                if is_code(&rows) { Page { rows: rows.into_iter().cloned().collect() }.as_seen() } else { prose(&rows) }
            };
            if !out.is_empty() {
                out.push_str(if long || b.len() > 1 { "\n\n" } else { "\n" });
            }
            long = b.len() > 1;
            out.push_str(&text);
        }
        out
    }

    /// What belongs together as one text: the rows, whether they are code, and how it reads
    /// without the line breaks of the page.
    pub fn pieces(&self) -> Vec<(Vec<usize>, bool, String)> {
        let mut out = Vec::new();
        for b in self.blocks() {
            if b.iter().any(|l| l.len() > 1) {
                out.extend(b.into_iter().flatten().map(|i| (vec![i], false, self.rows[i].text.clone())));
                continue;
            }
            let all: Vec<usize> = b.into_iter().flatten().collect();
            let rows: Vec<&Row> = all.iter().map(|i| &self.rows[*i]).collect();
            if is_code(&rows) {
                out.extend(all.iter().map(|i| (vec![*i], true, self.rows[*i].text.clone())));
                continue;
            }
            let mut at = 0;
            for (n, text) in flow(&rows) {
                out.push((all[at..at + n].to_vec(), false, text));
                at += n;
            }
        }
        out
    }

    fn table(&self, lines: &[Vec<usize>]) -> String {
        let mut cols: Vec<(i32, i32)> = lines.iter().flatten().map(|&i| (self.rows[i].r.x, self.rows[i].r.right())).collect();
        order(&mut cols, |c| both(c.0, c.1));
        let mut merged: Vec<(i32, i32)> = Vec::new();
        for c in cols {
            match merged.last_mut() {
                Some(m) if c.0 < m.1 => m.1 = m.1.max(c.1),
                _ => merged.push(c),
            }
        }
        let line = |l: &Vec<usize>| {
            let mut cells = vec![""; merged.len()];
            for &i in l {
                let n = merged.iter().position(|m| self.rows[i].r.x < m.1).unwrap_or(0);
                cells[n] = &self.rows[i].text;
            }
            cells.join("\t")
        };
        lines.iter().map(line).collect::<Vec<_>>().join("\n")
    }
}

fn is_code(rows: &[&Row]) -> bool {
    let looks = |r: &&&Row| {
        let t = r.text.trim();
        let ends = t.ends_with(['{', '}', ';', '(', ')', ']', '>']) || t.ends_with(");") || t.ends_with("=>");
        let has = ["==", "!=", "=>", "->", "::", "();", " = ", "</", "/>", "&&", "||", "//", "fn ", "def ", "import ", "const ", "return "];
        ends || has.iter().any(|h| t.contains(h))
    };
    rows.len() >= 2 && rows.iter().filter(looks).count() * 2 >= rows.len()
}

/// Rows that begin alike are a list, however full they are.
fn is_series(rows: &[&Row]) -> bool {
    let same = |w: &&[&Row]| w[0].text.chars().zip(w[1].text.chars()).take_while(|c| c.0 == c.1).map(|c| 1 + wide(c.0) as usize).sum::<usize>() >= 4;
    // So are rows that all begin with a capital.
    let fresh = |r: &&Row| r.text.chars().next().is_some_and(char::is_uppercase);
    rows.len() > 2 && rows.windows(2).filter(same).count() * 2 >= rows.len() || rows.iter().all(fresh)
}

fn is_item(t: &str) -> bool {
    let t = t.trim_start();
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    t.starts_with(['•', '·', '●', '○', '▪', '◦', '-', '–', '*', '✓', '□'])
        || (1..=2).contains(&digits) && t[digits..].starts_with(['.', ')', '、', '）'])
}

/// Which rows belong to one sentence or paragraph: how many, and the text of each.
fn flow(rows: &[&Row]) -> Vec<(usize, String)> {
    let area = rows.iter().fold(Rect::EMPTY, |a, r| a.union(&r.r));
    // A row that had room for the next word ended on purpose.
    let full = |l: &Row, r: &Row| {
        let first = r.text.split_whitespace().next().map_or(0, |w| r.end_of(w.len()) - r.r.x);
        let first = if r.text.starts_with(wide) { l.r.h } else { first };
        l.r.right() + first + l.r.h / 2 >= area.right()
    };
    let n = rows.windows(2).filter(|w| full(w[0], w[1])).count();
    // The longest entry of a menu is no paragraph.
    let flows = area.w >= area.h / rows.len().max(1) as i32 * 8 && n * 2 >= rows.len() && !is_series(rows);
    let mut out: Vec<(usize, String)> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let goes_on = i.checked_sub(1).map(|i| rows[i]).is_some_and(|l| {
            let moved = (r.r.x - l.r.x).abs() > l.r.h * 3;
            flows && full(l, r) && !is_item(&r.text) && !moved
        });
        match out.last_mut() {
            Some((n, t)) if goes_on => {
                if t.ends_with('-') && r.text.starts_with(char::is_lowercase) && t[..t.len() - 1].ends_with(char::is_lowercase) {
                    t.pop();
                } else if !(t.ends_with(wide) && r.text.starts_with(wide)) {
                    t.push(' ');
                }
                t.push_str(&r.text);
                *n += 1;
            }
            _ => out.push((1, r.text.clone())),
        }
    }
    out
}

fn prose(rows: &[&Row]) -> String {
    flow(rows).into_iter().map(|f| f.1).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::pt;

    fn row(x: i32, y: i32, t: &str) -> Row {
        let w = t.chars().map(|c| if wide(c) { 16 } else { 8 }).sum();
        Row::word(rect(x, y, w, 16), t)
    }

    #[test]
    fn pieces_of_a_row_come_together() {
        let p = |x, y, w, t: &str| Row::word(rect(x, y, w, 12), t);
        let all = vec![
            p(50, 11, 150, "a long note"),
            p(0, 10, 44, "Line 1"),
            p(0, 31, 60, "ine 14 of"),
            p(0, 30, 200, "ine 14 of a long note"),
            p(0, 50, 30, "截图"),
            p(32, 50, 30, "软件"),
            p(400, 50, 30, "far"),
            p(0, 70, 9, "-"),
        ];
        let rows: Vec<String> = in_rows(all).into_iter().map(|l| l.text).collect();
        assert_eq!(rows, ["Line 1 a long note", "ine 14 of a long note", "截图软件", "far"]);
    }

    #[test]
    fn the_pointer_finds_letters_and_words() {
        let mut r = Row::word(rect(0, 0, 50, 10), "Hello");
        r.join(Row::word(rect(60, 0, 60, 10), "截图吧"));
        assert_eq!(r.text, "Hello 截图吧");
        assert_eq!(r.byte_at(-5), 0);
        assert_eq!(r.byte_at(500), r.text.len());
        assert_eq!(r.span(0, 5), rect(0, 0, 50, 10));
        assert_eq!(r.span(6, 9), rect(60, 0, 20, 10));
        assert_eq!(r.byte_at(75), 9);
        assert_eq!(r.word_at(2), (0, 5));
        assert_eq!(r.word_at(7), (6, 15));
        assert_eq!(Row::from_line(&r.to_line()), Some(r));
        assert_eq!(Row::from_line("1 2 3 4 0,2,0,9\t截"), None);
    }

    #[test]
    fn a_page_reads_in_shape() {
        // Two columns of running text: one after the other, without their line breaks.
        let p = Page::new(vec![
            row(0, 0, "A paragraph that goes on over"),
            row(400, 0, "The second column begins at the"),
            row(0, 20, "several rows, and ends here."),
            row(400, 20, "top and has two rows."),
        ]);
        assert_eq!(p.shaped(), "A paragraph that goes on over several rows, and ends here.\n\nThe second column begins at the top and has two rows.");
        // A table.
        let p =
            Page::new(vec![row(0, 0, "Name"), row(100, 0, "Price"), row(0, 24, "Pear"), row(108, 24, "3"), row(0, 48, "Fig"), row(104, 48, "12")]);
        assert_eq!(p.shaped(), "Name\tPrice\nPear\t3\nFig\t12");
        // Code keeps its steps.
        let p = Page::new(vec![row(0, 0, "fn main() {"), row(32, 20, "let a = 1;"), row(0, 40, "}")]);
        assert_eq!(p.shaped(), "fn main() {\n    let a = 1;\n}");
        // Short rows stay apart, and Chinese joins without a space.
        let p = Page::new(vec![row(0, 0, "这是一段很长的文字，写满"), row(0, 20, "了一行。")]);
        assert_eq!(p.shaped(), "这是一段很长的文字，写满了一行。");
        let p = Page::new(vec![row(0, 0, "Open"), row(0, 20, "Save the file as"), row(0, 40, "Quit")]);
        assert_eq!(p.shaped(), "Open\nSave the file as\nQuit");
    }

    #[test]
    fn a_selection_runs_over_rows() {
        let p = Page::new(vec![row(0, 0, "one two"), row(0, 20, "three")]);
        let (a, b) = (p.spot(pt(30, 5)).unwrap(), p.spot(pt(24, 25)).unwrap());
        assert_eq!((a, b), ((0, 4), (1, 3)));
        assert_eq!(p.text(b, a, false), "two\nthr");
        assert_eq!(p.boxes(a, b).len(), 2);
    }
}
