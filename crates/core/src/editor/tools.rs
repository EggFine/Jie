//! What can be drawn with, and the buttons of the bars.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Tool {
    Rect,
    Ellipse,
    Arrow,
    Pen,
    Marker,
    Text,
    Number,
    Hide,
    Spotlight,
    Glass,
}

pub(super) const TOOLS: [Tool; 10] =
    [Tool::Rect, Tool::Ellipse, Tool::Arrow, Tool::Pen, Tool::Marker, Tool::Text, Tool::Number, Tool::Hide, Tool::Spotlight, Tool::Glass];

impl Tool {
    /// Which of the remembered colours it draws with.
    pub(super) fn palette(self) -> usize {
        match self {
            Tool::Marker => 1,
            Tool::Hide => 2,
            _ => 0,
        }
    }

    pub(super) fn icon(self) -> Icon {
        match self {
            Tool::Rect => Icon::Rect,
            Tool::Ellipse => Icon::Ellipse,
            Tool::Arrow => Icon::Arrow,
            Tool::Pen => Icon::Pen,
            Tool::Marker => Icon::Marker,
            Tool::Text => Icon::Text,
            Tool::Number => Icon::Number,
            Tool::Hide => Icon::Mosaic,
            Tool::Spotlight => Icon::Spotlight,
            Tool::Glass => Icon::Glass,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Tool::Rect => tr("矩形", "Box"),
            Tool::Ellipse => tr("椭圆", "Ellipse"),
            Tool::Arrow => tr("箭头和直线", "Arrow or line"),
            Tool::Pen => tr("画笔", "Pen"),
            Tool::Marker => tr("荧光笔", "Highlighter"),
            Tool::Text => tr("文字", "Text"),
            Tool::Number => tr("序号", "Numbers"),
            Tool::Hide => tr("打码", "Hide"),
            Tool::Spotlight => tr("聚光", "Spotlight"),
            Tool::Glass => tr("放大镜，框住要放大的地方", "Magnifier, draw a box around a detail"),
        }
    }

    /// Small, medium, large; in units of the interface scale. Tenths for the magnifier.
    pub(super) fn sizes(self) -> Option<[f32; 3]> {
        Some(match self {
            Tool::Rect | Tool::Ellipse | Tool::Arrow | Tool::Pen => [2.0, 4.0, 7.0],
            Tool::Marker => [14.0, 22.0, 34.0],
            Tool::Text => [16.0, 22.0, 34.0],
            Tool::Number => [11.0, 15.0, 21.0],
            Tool::Hide => [8.0, 13.0, 22.0],
            Tool::Glass => [15.0, 20.0, 30.0],
            Tool::Spotlight => return None,
        })
    }

    pub(super) fn of(k: &Kind) -> Tool {
        match k {
            Kind::Rect { .. } => Tool::Rect,
            Kind::Ellipse { .. } => Tool::Ellipse,
            Kind::Arrow { .. } => Tool::Arrow,
            Kind::Pen { .. } => Tool::Pen,
            Kind::Marker { .. } => Tool::Marker,
            Kind::Text { .. } => Tool::Text,
            Kind::Number { .. } => Tool::Number,
            Kind::Hide { .. } | Kind::HideBrush { .. } => Tool::Hide,
            Kind::Spotlight { .. } => Tool::Spotlight,
            Kind::Glass { .. } => Tool::Glass,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    Tool(Tool),
    Undo,
    Redo,
    Scroll,
    Record,
    Ocr,
    Pin,
    Save,
    Close,
    Done,
    Size(f32),
    Color(Color),
    Pick,
    Fill(bool),
    /// 0 arrow, 1 curved, 2 line.
    Line(u8),
    How(Hide),
    Brush(bool),
    /// Find private things and cover them.
    Cover,
    Snap,
    Text(TextLook),
    Delete,
    /// Open or close the row about the finished look.
    Looks,
    Dress(Dress),
    Ground(Ground),
    Pad(u8),
    Ratio,
    /// The next look: none, the own one, the saved ones.
    NextLook,
    Turn,
    Flip,
    ReadAll,
    ReadShape(bool),
    ReadClose,
    /// Into another language; once it is there, back and forth.
    Translate,
    View(View),
    /// Open or close the list of languages.
    Tongues,
    To(u8),
    TalkAgain,
    TalkCopy,
    TalkSettings,
    /// The chosen text: copy it or its original, change it, back to the original, and always so.
    OneCopy,
    OneOld,
    OneEdit,
    OneBack,
    OneWord,
    /// A QR or bar code: copy it, or open it.
    Code(usize),
    Open(usize),
}

#[derive(Clone, Debug)]
pub(super) struct Btn {
    pub r: Rect,
    pub cmd: Cmd,
    pub face: Face,
    pub on: bool,
    pub off: bool,
    pub tip: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Face {
    Icon(Icon),
    Swatch(Color),
    /// Two colours that blend into each other.
    Blend(Color, Color),
    Dot(f32),
    Word(&'static str),
    /// Width to height.
    Ratio(u8),
}
