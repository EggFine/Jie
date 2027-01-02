//! What the platform layer tells the editor, and what the editor asks back.

use crate::annot::Hide;
use crate::geom::{Point, Rect};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Mods {
    /// Ctrl, or Command on a Mac.
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Esc,
    Enter,
    Tab,
    Back,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Space,
    F(u8),
    /// The key's own character, lower case, whatever modifiers are held.
    Char(char),
    Shift,
    Alt,
    Print,
    Other,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Input {
    Move(Point, Mods),
    Down {
        at: Point,
        button: Button,
        clicks: u8,
        mods: Mods,
    },
    Up {
        at: Point,
        button: Button,
        mods: Mods,
    },
    /// Positive is away from the user.
    Wheel {
        at: Point,
        steps: f32,
        mods: Mods,
    },
    Key(Key, Mods),
    /// A key let go; only Space and Alt say so.
    Lift(Key),
    /// Typed or composed text, ready to insert.
    Text(String),
    /// Unfinished input-method text and the caret inside it, in bytes.
    Preedit(String, usize),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Action {
    Close,
    Copy,
    Save,
    SaveAs,
    Pin,
    /// Start a long screenshot of the selection.
    Scroll,
    /// Record it.
    Record,
    Ocr,
    /// Put the area into another language, where it stands.
    Translate,
    /// The same once more, into this language.
    Into(&'static str),
    /// Always say it this way: the word, and what it becomes.
    Word(String, String),
    /// The settings for that.
    TalkSettings,
    /// Text for the clipboard, and whether that ends the screenshot.
    CopyText(String, bool),
    OpenLink(String),
    PasteText,
    /// Put the clipboard's picture below the one on the board.
    PasteImage,
    /// Find what is private in the area, to cover it.
    Cover,
    /// Load the picture behind the screenshot; asks for a file if true or none is set.
    Paper(bool),
    /// Put the pointer here (arrow keys move it pixel by pixel).
    Warp(Point),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Cursor {
    Arrow,
    Cross,
    Move,
    Text,
    Hand,
    SizeNS,
    SizeWE,
    SizeNWSE,
    SizeNESW,
    Hidden,
}

#[derive(Clone, Debug)]
pub struct WinInfo {
    /// What the system calls it, to find it again.
    pub id: u64,
    pub rect: Rect,
    pub title: String,
    /// The program it belongs to, as its user knows it.
    pub app: String,
}

/// Tool settings that carry over from one screenshot to the next.
#[derive(Clone, PartialEq, Debug)]
pub struct Prefs {
    /// For lines and letters, for the marker, and for covering something up.
    pub colors: [u32; 3],
    pub sizes: [f32; 10],
    pub filled: bool,
    /// 0 arrow, 1 curved arrow, 2 line.
    pub line: u8,
    pub how: Hide,
    pub brush: bool,
    pub look: crate::annot::TextLook,
    pub backdrop: bool,
    /// Colour format in the magnifier: 0 hex, 1 rgb, 2 hsl.
    pub format: u8,
    pub window_only: bool,
    /// The marker straightens itself along a row of text.
    pub snap: bool,
    pub rows: RowsAs,
}

/// How recognised text is handed over.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RowsAs {
    /// Paragraphs, code and tables in shape.
    #[default]
    Shaped,
    /// Line by line, as in the picture.
    Seen,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            colors: [crate::ui::SWATCHES[0], crate::ui::SWATCHES[2], 0xFF1F2328],
            sizes: [4.0, 4.0, 4.0, 4.0, 22.0, 22.0, 15.0, 13.0, 0.0, 20.0],
            filled: false,
            line: 0,
            how: Hide::Pixels,
            brush: false,
            look: Default::default(),
            backdrop: false,
            format: 0,
            window_only: false,
            snap: true,
            rows: RowsAs::Shaped,
        }
    }
}

impl Prefs {
    pub fn to_line(&self) -> String {
        let sizes: Vec<String> = self.sizes.iter().map(|s| format!("{s:.1}")).collect();
        format!(
            "{} {} {} {} {} {} {} {} {} {} {} {}",
            self.colors.map(|c| format!("{:06x}", c & 0xFFFFFF)).join(","),
            sizes.join(","),
            self.filled as u8,
            self.line,
            self.how as u8,
            self.brush as u8,
            self.look as u8,
            self.backdrop as u8,
            self.format,
            self.window_only as u8,
            self.snap as u8,
            self.rows as u8,
        )
    }

    pub fn from_line(s: &str) -> Prefs {
        let mut p = Prefs::default();
        let v: Vec<&str> = s.split_whitespace().collect();
        if v.len() < 10 {
            return p;
        }
        let on = |i: usize| v[i] == "1";
        // An older file has fewer fields.
        let newer = v.len() >= 12;
        for (d, s) in p.colors.iter_mut().zip(v[0].split(',')) {
            if let Ok(c) = u32::from_str_radix(s, 16) {
                *d = c | 0xFF000000;
            }
        }
        for (d, s) in p.sizes.iter_mut().zip(v[1].split(',')) {
            if let Ok(x) = s.parse::<f32>()
                && (0.0..200.0).contains(&x)
            {
                *d = x;
            }
        }
        (p.filled, p.brush, p.backdrop, p.window_only) = (on(2), on(5), on(7), on(9));
        if newer {
            p.line = v[3].parse().unwrap_or(0).min(2);
            p.snap = on(10);
            p.rows = if on(11) { RowsAs::Seen } else { RowsAs::Shaped };
        } else if !on(3) {
            p.line = 2;
        }
        p.how = [Hide::Pixels, Hide::Blur, Hide::Solid][v[4].parse::<usize>().unwrap_or(0).min(2)];
        p.look = [crate::annot::TextLook::Plain, crate::annot::TextLook::Outlined, crate::annot::TextLook::Filled]
            [v[6].parse::<usize>().unwrap_or(0).min(2)];
        p.format = v[8].parse().unwrap_or(0).min(3);
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_survive_the_config_file() {
        let mut p = Prefs { colors: [0xFF123456, 0xFF654321, 0xFF000001], filled: true, how: Hide::Blur, format: 2, ..Prefs::default() };
        p.sizes[3] = 7.5;
        assert_eq!(Prefs::from_line(&p.to_line()), p);
        assert_eq!(Prefs::from_line("garbage"), Prefs::default());
        // As the first version wrote it.
        let old = Prefs::from_line("ef3340,ffc917,1f2328 4.0,4.0,4.0,4.0,22.0,22.0,15.0,13.0,0.0 0 0 1 0 0 0 1 1");
        assert_eq!((old.line, old.how, old.format, old.window_only, old.sizes[9]), (2, Hide::Blur, 1, true, 20.0));
    }
}
