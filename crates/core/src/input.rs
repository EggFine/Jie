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
    Ocr,
    CopyText(String),
    OpenLink(String),
    PasteText,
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
    pub rect: Rect,
    pub title: String,
}

/// Tool settings that carry over from one screenshot to the next.
#[derive(Clone, PartialEq, Debug)]
pub struct Prefs {
    /// For lines and letters, for the marker, and for covering something up.
    pub colors: [u32; 3],
    pub sizes: [f32; 9],
    pub filled: bool,
    pub head: bool,
    pub how: Hide,
    pub brush: bool,
    pub look: crate::annot::TextLook,
    pub backdrop: bool,
    /// Colour format in the magnifier: 0 hex, 1 rgb, 2 hsl.
    pub format: u8,
    pub window_only: bool,
}

impl Default for Prefs {
    fn default() -> Prefs {
        Prefs {
            colors: [crate::ui::SWATCHES[0], crate::ui::SWATCHES[2], 0xFF1F2328],
            sizes: [4.0, 4.0, 4.0, 4.0, 22.0, 22.0, 15.0, 13.0, 0.0],
            filled: false,
            head: true,
            how: Hide::Pixels,
            brush: false,
            look: Default::default(),
            backdrop: false,
            format: 0,
            window_only: false,
        }
    }
}

impl Prefs {
    pub fn to_line(&self) -> String {
        let sizes: Vec<String> = self.sizes.iter().map(|s| format!("{s:.1}")).collect();
        format!(
            "{} {} {} {} {} {} {} {} {} {}",
            self.colors.map(|c| format!("{:06x}", c & 0xFFFFFF)).join(","),
            sizes.join(","),
            self.filled as u8,
            self.head as u8,
            self.how as u8,
            self.brush as u8,
            self.look as u8,
            self.backdrop as u8,
            self.format,
            self.window_only as u8,
        )
    }

    pub fn from_line(s: &str) -> Prefs {
        let mut p = Prefs::default();
        let v: Vec<&str> = s.split_whitespace().collect();
        if v.len() != 10 {
            return p;
        }
        let on = |i: usize| v[i] == "1";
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
        (p.filled, p.head, p.brush, p.backdrop, p.window_only) = (on(2), on(3), on(5), on(7), on(9));
        p.how = [Hide::Pixels, Hide::Blur, Hide::Solid][v[4].parse::<usize>().unwrap_or(0).min(2)];
        p.look = [crate::annot::TextLook::Plain, crate::annot::TextLook::Outlined, crate::annot::TextLook::Filled]
            [v[6].parse::<usize>().unwrap_or(0).min(2)];
        p.format = v[8].parse().unwrap_or(0).min(2);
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
    }
}
