//! Drawings as text, so that a picture in the history can be worked on again.

use crate::annot::{Annot, Kind, P, Stroke, TextLook};
use std::fmt::Write;
use std::rc::Rc;

/// One line for each. Covers are left out: what they hide is gone for good.
pub fn write(all: &[Rc<Annot>]) -> String {
    let mut s = String::new();
    for a in all {
        let p = |p: &P| format!("{:.1} {:.1}", p.0, p.1);
        let body = match &a.kind {
            Kind::Rect { a, b, filled } => format!("rect {} {} {}", p(a), p(b), *filled as u8),
            Kind::Ellipse { a, b, filled } => format!("ellipse {} {} {}", p(a), p(b), *filled as u8),
            Kind::Arrow { a, b, bend, head } => format!("arrow {} {} {bend:.3} {}", p(a), p(b), *head as u8),
            Kind::Spotlight { a, b } => format!("spot {} {}", p(a), p(b)),
            Kind::Glass { a, b, at } => format!("glass {} {} {}", p(a), p(b), p(at)),
            Kind::Number { at, n, tip } => format!("number {} {n} {}", p(at), tip.as_ref().map_or(String::new(), p)),
            Kind::Text { at, text, look } => {
                format!("text {} {} {}", p(at), *look as u8, text.replace('\\', "\\\\").replace('\n', "\\n"))
            }
            Kind::Pen { stroke } | Kind::Marker { stroke } => {
                let name = if matches!(a.kind, Kind::Pen { .. }) { "pen" } else { "marker" };
                let pts: Vec<String> = stroke.pts.iter().map(p).collect();
                format!("{name} {}", pts.join(" "))
            }
            Kind::Hide { .. } | Kind::HideBrush { .. } => continue,
        };
        let _ = writeln!(s, "{:08x} {:.1} {body}", a.color, a.size);
    }
    s
}

pub fn read(s: &str) -> Vec<Rc<Annot>> {
    s.lines().filter_map(line).map(Rc::new).collect()
}

fn line(s: &str) -> Option<Annot> {
    let mut head = s.splitn(4, ' ');
    let color = u32::from_str_radix(head.next()?, 16).ok()?;
    let size = head.next()?.parse::<f32>().ok().filter(|v| (0.1..2000.0).contains(v))?;
    let (name, rest) = (head.next()?, head.next().unwrap_or(""));
    let v: Vec<f32> = rest.split(' ').map_while(|t| t.parse().ok()).filter(|v: &f32| v.is_finite()).map(|v| v.clamp(-1e5, 1e5)).collect();
    let p = |i: usize| Some((*v.get(i)?, *v.get(i + 1)?));
    let on = |i: usize| v.get(i).is_some_and(|v| *v != 0.0);
    let kind = match name {
        "rect" => Kind::Rect { a: p(0)?, b: p(2)?, filled: on(4) },
        "ellipse" => Kind::Ellipse { a: p(0)?, b: p(2)?, filled: on(4) },
        "arrow" => Kind::Arrow { a: p(0)?, b: p(2)?, bend: v.get(4)?.clamp(-1.5, 1.5), head: on(5) },
        "spot" => Kind::Spotlight { a: p(0)?, b: p(2)? },
        "glass" => Kind::Glass { a: p(0)?, b: p(2)?, at: p(4)? },
        "number" => Kind::Number { at: p(0)?, n: *v.get(2)? as u32, tip: p(3) },
        "text" => {
            let text = rest.splitn(4, ' ').nth(3)?.replace("\\\\", "\u{0}").replace("\\n", "\n").replace('\u{0}', "\\");
            let look = [TextLook::Plain, TextLook::Outlined, TextLook::Filled][(*v.get(2)? as usize).min(2)];
            Kind::Text { at: p(0)?, text, look }
        }
        "pen" | "marker" => {
            let pts: Vec<P> = v.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect();
            if pts.is_empty() {
                return None;
            }
            let stroke = Rc::new(Stroke::through(pts, size / 2.0));
            if name == "pen" { Kind::Pen { stroke } } else { Kind::Marker { stroke } }
        }
        _ => return None,
    };
    Some(Annot::new(kind, color, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawings_survive() {
        let stroke = Rc::new(Stroke::through(vec![(1.5, 2.5), (30.0, 40.0), (60.0, 41.0)], 2.0));
        let kinds = vec![
            Kind::Rect { a: (1.0, 2.0), b: (30.5, 40.5), filled: true },
            Kind::Arrow { a: (1.0, 2.0), b: (30.5, 40.5), bend: -0.22, head: true },
            Kind::Text { at: (5.0, 6.0), text: "两行\nand C:\\new \\n".into(), look: TextLook::Filled },
            Kind::Number { at: (9.0, 9.0), n: 3, tip: None },
            Kind::Number { at: (9.0, 9.0), n: 4, tip: Some((50.0, 60.0)) },
            Kind::Pen { stroke },
            Kind::Glass { a: (1.0, 1.0), b: (20.0, 20.0), at: (80.0, 80.0) },
            Kind::Spotlight { a: (1.0, 1.0), b: (20.0, 20.0) },
        ];
        let all: Vec<Rc<Annot>> = kinds.into_iter().map(|k| Rc::new(Annot::new(k, 0xFFEF3340, 4.0))).collect();
        let text = write(&all);
        let back = read(&text);
        assert_eq!(back.len(), all.len());
        assert_eq!(write(&back), text);
        for (a, b) in all.iter().zip(&back) {
            assert_eq!(a.bounds(None), b.bounds(None));
        }
        // Damaged lines cost only themselves.
        assert_eq!(read("zz\nffff0000 4.0 rect 1 2\nffff0000 4.0 rect 1 2 3 4 1\nffff0000 nan pen 1 1").len(), 1);
    }
}
