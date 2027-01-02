//! The settings window, and the greeting on the first start.
//! Everything on it is a row: a label on the left, something to press on the right.

use crate::canvas::{Canvas, Path, mix, with_alpha};
use crate::config::{Choice, Config, Hotkey, JOBS, Job, name_file};
use crate::field::{Field, Typed};
use crate::film::{LASTS, SPEEDS};
use crate::formats::{FORMATS, Format};
use crate::geom::{Point, Rect, pt, rect};
use crate::image::Image;
use crate::input::{Button, Cursor, Input, Key, Mods};
use crate::look::{BLENDS, Dress, Ground, Look, Paper};
use crate::panels::logo;
use crate::talk::model::Model;
use crate::text::Fonts;
use crate::ui::{Icon, Lang, icon, theme, tr};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Welcome,
    Keys,
    Shot,
    Look,
    Film,
    Talk,
    Save,
    History,
    General,
}

mod stops;
mod talk;

pub const PAGES: [Page; 8] = [Page::Keys, Page::Shot, Page::Look, Page::Film, Page::Talk, Page::Save, Page::History, Page::General];

impl Page {
    fn name(self) -> &'static str {
        match self {
            Page::Welcome => "",
            Page::Keys => tr("快捷键", "Shortcuts"),
            Page::Shot => tr("截图", "Capture"),
            Page::Look => tr("美化", "Looks"),
            Page::Film => tr("录屏", "Recording"),
            Page::Talk => tr("翻译", "Translation"),
            Page::Save => tr("保存", "Saving"),
            Page::History => tr("历史", "History"),
            Page::General => tr("通用", "General"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Page::Welcome | Page::Keys => Icon::Number,
            Page::Shot => Icon::Camera,
            Page::Look => Icon::Picture,
            Page::Film => Icon::Film,
            Page::Talk => Icon::Translate,
            Page::Save => Icon::Save,
            Page::History => Icon::History,
            Page::General => Icon::Sliders,
        }
    }
}

/// What a row is about.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Job(u8),
    PrintKey,
    Delay,
    HideIcons,
    HideSelf,
    Thumb,
    ThumbSide,
    Dress,
    Ground,
    Radius,
    Shadow,
    Pad,
    Caption,
    Presets,
    SavePreset,
    FilmSpeed,
    FilmCount,
    FilmLast,
    FilmClicks,
    FilmKeys,
    FilmPointer,
    FilmHevc,
    TalkOn,
    TalkTool,
    TalkTo,
    TalkSecond,
    TalkService,
    TalkHome,
    TalkKey,
    TalkModel,
    TalkThink,
    TalkSees,
    TalkMore,
    TalkWay,
    TalkAddress,
    TalkWarmth,
    TalkMost,
    TalkExtra,
    TalkWords,
    TalkNever,
    /// The box above a long list.
    Filter,
    Folder,
    Name,
    Words,
    Format,
    Half,
    Bright,
    Copies,
    History,
    KeepDays,
    KeepMb,
    FindText,
    Skip,
    Stored,
    Language,
    Theme,
    Autostart,
    FileMenu,
    Guide,
}

/// Something that can be pressed: a row's n-th part, or one of the window's own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Set {
    Close,
    Page(Page),
    Part(What, u8),
    /// A row of the list that is open.
    Item(u16),
    /// Greeting: try it at once.
    Try,
    /// Greeting: give the permission macOS asks for.
    Allow,
}

/// What the program has to do after a press.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wish {
    Close,
    /// Settings changed: store and apply them.
    Changed,
    /// Only the window looks different.
    Repaint,
    /// Waiting for a shortcut: the others have to be quiet.
    Listen,
    Folder,
    Paper,
    OpenHistory,
    ClearHistory,
    OpenFolder,
    Try,
    Allow,
    Copy,
    Cut,
    Paste,
    /// The page about translations came up, or another service was chosen.
    Talk,
    /// A key was typed; [`Settings::take_key`] has it.
    KeepKey,
    DropKey,
    /// Which models there are.
    Models,
    TryTalk,
    /// Move the window.
    Drag,
}

enum Ctl {
    Toggle(bool),
    /// Words next to each other, one of them chosen.
    Pick(Vec<(String, bool)>),
    Key(u8),
    Buttons(Vec<String>),
    Field(u8),
    /// The box for a key, and the cross that forgets it.
    Secret,
    /// One of many, chosen from a list.
    Drop(String),
    /// Only to be read.
    Note(String),
    Slide(f32),
    Blends,
    Presets,
}

struct Line {
    what: What,
    label: String,
    sub: String,
    ctl: Ctl,
}

pub struct Settings {
    pub scale: f32,
    pub config: Config,
    pub page: Page,
    /// Where pictures go, written out.
    pub folder: String,
    /// Shortcut being recorded.
    pub listening: Option<usize>,
    pub hover: Option<Set>,
    /// Shortcuts another program already holds.
    pub taken: [bool; JOBS.len()],
    /// Only the desktop may listen to keys here.
    pub by_desktop: bool,
    /// Formats this system can write.
    pub formats: Vec<Format>,
    /// The system tells how much brighter than white a screen is, if one is.
    pub lamps: bool,
    /// Pictures in the history, and their size in bytes.
    pub stored: (usize, u64),
    /// macOS has yet to allow looking at the screen.
    pub locked: bool,
    pub note: String,
    pub paper: Option<Rc<Paper>>,
    /// The note is good news.
    pub good: bool,
    /// The system keeps a key for the service.
    pub key_there: bool,
    /// Programs of this computer that can translate.
    pub tools: Vec<&'static str>,
    pub models: Vec<Model>,
    /// The finer points of translations instead of the usual ones.
    pub more: bool,
    open: Option<talk::Open>,
    /// Name pattern, caption, programs to skip, name for a look; then those about translations.
    fields: Vec<Field>,
    dragging: Option<What>,
    sure: bool,
}

const WIDE: f32 = 760.0;
const TALL: f32 = 584.0;
const SIDE: f32 = 156.0;
const ROW: f32 = 48.0;
const TOP: f32 = 58.0;
const THUMBS: [u8; 4] = [0, 6, 15, 60];
const DELAYS: [u8; 3] = [3, 5, 10];
const DAYS: [u16; 4] = [7, 30, 90, 0];
/// What a file name can be filled with.
const WORDS: [(&str, &str, &str); 6] = [
    ("{date}", "日期", "Date"),
    ("{time}", "时间", "Time"),
    ("{app}", "软件", "Program"),
    ("{title}", "标题", "Title"),
    ("{w}x{h}", "大小", "Size"),
    ("/", "分文件夹", "Folder"),
];
const COUNTS: [u8; 4] = [0, 3, 5, 10];
const SIZES: [u32; 4] = [512, 2048, 10240, 0];

impl Settings {
    pub fn new(scale: f32, config: Config, page: Page) -> Settings {
        let mut fields = vec![
            Field::new(&config.name, "{date} {time}"),
            Field::new(&config.look.caption, tr("不写就没有", "None")),
            Field::new(&config.skip.join(", "), tr("软件名，用逗号隔开", "Program names, with commas")),
            Field::new("", tr("给它起个名字", "A name for it")),
        ];
        fields.extend(talk::fields(&config));
        Settings {
            scale,
            config,
            page,
            folder: String::new(),
            listening: None,
            hover: None,
            taken: [false; JOBS.len()],
            by_desktop: false,
            formats: FORMATS.into_iter().filter(|f| !f.is_borrowed()).collect(),
            lamps: false,
            stored: (0, 0),
            locked: false,
            note: String::new(),
            paper: None,
            good: false,
            key_there: false,
            tools: Vec::new(),
            models: Vec::new(),
            more: false,
            open: None,
            fields,
            dragging: None,
            sure: false,
        }
    }

    fn u(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    pub fn size(&self) -> (i32, i32) {
        if self.page == Page::Welcome { (self.u(560.0), self.u(470.0)) } else { (self.u(WIDE), self.u(TALL)) }
    }

    fn lines(&self) -> Vec<Line> {
        let c = &self.config;
        let l = |what: What, label: &str, sub: &str, ctl: Ctl| Line { what, label: label.into(), sub: sub.into(), ctl };
        let pick = |all: &[(&str, bool)]| Ctl::Pick(all.iter().map(|a| (a.0.to_string(), a.1)).collect());
        let three =
            |now: Choice, a: &str, b: &str| pick(&[(tr("跟随系统", "System"), now == Choice::Auto), (a, now == Choice::A), (b, now == Choice::B)]);
        match self.page {
            Page::Welcome => Vec::new(),
            Page::Keys => {
                let mut v: Vec<Line> = JOBS.iter().enumerate().map(|(i, j)| self.job_line(i, *j)).collect();
                let sub = if cfg!(target_os = "macos") {
                    tr("⌘⇧3、4、5 都归 Jie，退出时还给系统", "⌘⇧3, 4 and 5 go to Jie, and back to the system when it quits")
                } else if self.by_desktop {
                    tr("这个桌面要在它自己的设置里绑", "This desktop binds keys in its own settings")
                } else {
                    tr("按一下就截图，不再打开系统自带的", "Takes a screenshot with Jie instead of the system's tool")
                };
                let name = if cfg!(target_os = "macos") {
                    tr("接管系统的截图键", "Take over the system's keys")
                } else {
                    tr("接管 Print Screen 键", "Take over Print Screen")
                };
                if !self.by_desktop {
                    v.push(l(What::PrintKey, name, sub, Ctl::Toggle(c.print_key)));
                }
                v
            }
            Page::Shot => {
                let secs: Vec<(String, bool)> = DELAYS.iter().map(|d| (format!("{d}{}", tr(" 秒", " s")), c.delay == *d)).collect();
                let wait: Vec<(String, bool)> = THUMBS
                    .iter()
                    .map(|d| {
                        (
                            if *d == 0 {
                                tr("不要", "Off").into()
                            } else if *d == 60 {
                                tr("一分钟", "1 min").into()
                            } else {
                                format!("{d}{}", tr(" 秒", " s"))
                            },
                            c.thumb == *d,
                        )
                    })
                    .collect();
                let mut v = vec![
                    l(
                        What::Delay,
                        tr("延时截图等多久", "Delayed capture waits"),
                        tr("从托盘菜单里开始", "Start it from the tray menu"),
                        Ctl::Pick(secs),
                    ),
                    l(What::HideIcons, tr("截图时藏起桌面图标", "Hide desktop icons while capturing"), "", Ctl::Toggle(c.hide_icons)),
                    l(What::HideSelf, tr("不拍到贴图和 Jie 自己的窗口", "Leave pins and Jie's own windows out"), "", Ctl::Toggle(c.hide_self)),
                    l(
                        What::Thumb,
                        tr("截完在角落留一张小图", "Show the finished picture in the corner"),
                        tr("能拖进别的软件，点一下接着画", "Drag it into other programs, click to draw on it"),
                        Ctl::Pick(wait),
                    ),
                ];
                if c.thumb > 0 {
                    let side = pick(&[(tr("左下角", "Left"), c.thumb_left), (tr("右下角", "Right"), !c.thumb_left)]);
                    v.push(l(What::ThumbSide, tr("小图放在", "Which corner"), "", side));
                }
                v
            }
            Page::Look => {
                let k = &c.look;
                let dress = pick(&[
                    (tr("原样", "As it is"), k.dress == Dress::Plain),
                    (tr("圆角和阴影", "Corners, shadow"), k.dress == Dress::Clear),
                    (tr("再加背景", "With backdrop"), k.dress == Dress::Back),
                ]);
                let mut v = vec![l(What::Dress, tr("成图", "Finished pictures"), "", dress)];
                v.push(l(What::Ground, tr("背景", "Backdrop"), "", Ctl::Blends));
                v.push(l(What::Radius, tr("圆角", "Corners"), "", Ctl::Slide(k.radius as f32 / 40.0)));
                v.push(l(What::Shadow, tr("阴影", "Shadow"), "", Ctl::Slide(k.shadow as f32 / 100.0)));
                v.push(l(What::Pad, tr("留白", "Margin"), "", Ctl::Slide(k.pad as f32 / 120.0)));
                v.push(l(What::Caption, tr("底下写一行字", "A line below"), "", Ctl::Field(1)));
                v.push(l(What::SavePreset, tr("存成预设", "Keep as a preset"), "", Ctl::Field(3)));
                if !c.looks.is_empty() {
                    v.push(l(What::Presets, tr("预设", "Presets"), "", Ctl::Presets));
                }
                v
            }
            Page::Film => {
                let k = &c.film;
                let some = |all: &[u8], now: u8, none: &str, unit: &str| {
                    Ctl::Pick(all.iter().map(|n| (if *n == 0 { none.into() } else { format!("{n}{unit}") }, now == *n)).collect())
                };
                let off = tr("不要", "Off");
                let secs = tr(" 秒", " s");
                vec![
                    l(What::FilmSpeed, tr("每秒几帧", "Pictures a second"), "", some(&SPEEDS, k.fps, off, "")),
                    l(What::FilmCount, tr("开始前倒数", "Count down before it begins"), "", some(&COUNTS, k.count, off, secs)),
                    l(
                        What::FilmLast,
                        tr("随时能存下刚过去的", "Always able to save the last"),
                        tr("从你第一次按那个快捷键算起，只放在内存里", "From the first press of its shortcut on, in memory only"),
                        some(&LASTS[1..], k.last, off, secs),
                    ),
                    l(What::FilmClicks, tr("点击的地方画圈", "Rings at clicks"), "", Ctl::Toggle(k.clicks)),
                    l(
                        What::FilmKeys,
                        tr("显示按了什么键", "Show the keys I press"),
                        tr("打密码时不显示", "Never while a password is typed"),
                        Ctl::Toggle(k.keys),
                    ),
                    l(What::FilmPointer, tr("录进鼠标", "Mouse pointer in the picture"), "", Ctl::Toggle(k.pointer)),
                    l(
                        What::FilmHevc,
                        tr("录成 HEVC", "Record as HEVC"),
                        tr("画面动得多时更小，旧电脑和网页可能放不了", "Smaller where much moves; old computers and web pages may not play it"),
                        Ctl::Toggle(k.hevc),
                    ),
                ]
            }
            Page::Talk => self.talk_lines(),
            Page::Save => {
                let sample = name_file(&c.name, [2027, 1, 31, 14, 5, 9], tr("浏览器", "Browser"), tr("窗口标题", "Window title"), (1280, 720));
                let sample = format!("{sample}.{}", c.format.ext());
                let about = match c.format {
                    Format::Png => tr("原样保存，一个像素不差", "Exact, pixel for pixel"),
                    Format::Webp => tr("原样保存，比 PNG 小两成", "Exact, about a fifth smaller than PNG"),
                    Format::Jpeg | Format::Heic | Format::Avif => tr("更小，略有损失", "Smaller, slightly lossy"),
                    Format::Tiff => tr("原样保存，给排版和印刷软件用", "Exact, for print software"),
                    Format::Pdf => tr("一张图一页，原样保存", "One page per picture, exact"),
                };
                let words = Ctl::Buttons(WORDS.iter().map(|w| tr(w.1, w.2).to_string()).collect());
                let kinds: Vec<(String, bool)> = self.formats.iter().map(|f| (f.name().to_string(), *f == c.format)).collect();
                let mut v = vec![
                    l(
                        What::Folder,
                        tr("保存到", "Save to"),
                        &self.folder,
                        Ctl::Buttons(vec![tr("打开", "Open").into(), tr("更改", "Change").into()]),
                    ),
                    l(What::Name, tr("文件名", "File name"), &sample, Ctl::Field(0)),
                    l(What::Words, tr("点一下加进文件名", "Add to the name"), "", words),
                    l(What::Format, tr("图片格式", "Format"), about, Ctl::Pick(kinds)),
                    l(
                        What::Half,
                        tr("按看到的大小存", "Save at the size seen"),
                        tr("高清屏上的图会大一倍，这样就不会", "Pictures from a fine screen come out twice as large otherwise"),
                        Ctl::Toggle(c.half),
                    ),
                    l(What::Copies, tr("复制的同时也存一份", "Also save what I copy"), "", Ctl::Toggle(c.save_copies)),
                ];
                if self.lamps {
                    let about = if self.formats.contains(&Format::Heic) && cfg!(target_os = "macos") {
                        tr("存成 JPG 或 HEIC 时有效，普通屏幕上看着跟平常一样", "In JPG and HEIC files; on other screens they look as usual")
                    } else {
                        tr("存成 JPG 时有效，普通屏幕上看着跟平常一样", "In JPG files; on other screens they look as usual")
                    };
                    v.push(l(
                        What::Bright,
                        tr("留住 HDR 屏幕上特别亮的地方", "Keep what an HDR screen shows brighter than white"),
                        about,
                        Ctl::Toggle(c.bright),
                    ));
                }
                v
            }
            Page::History => {
                let days: Vec<(String, bool)> = DAYS
                    .iter()
                    .map(|d| (if *d == 0 { tr("一直", "Always").into() } else { format!("{d}{}", tr(" 天", " days")) }, c.keep_days == *d))
                    .collect();
                let most: Vec<(String, bool)> = SIZES
                    .iter()
                    .map(|m| {
                        (
                            if *m == 0 {
                                tr("不限", "Any").into()
                            } else if *m < 1024 {
                                format!("{m} MB")
                            } else {
                                format!("{} GB", m / 1024)
                            },
                            c.keep_mb == *m,
                        )
                    })
                    .collect();
                let mut v = vec![l(
                    What::History,
                    tr("留着截过的图", "Keep what I captured"),
                    tr("只在这台电脑上；打过码的地方，原图也抹掉", "On this computer only; what you covered is gone here too"),
                    Ctl::Toggle(c.history),
                )];
                if c.history {
                    v.push(l(What::KeepDays, tr("留多久", "For how long"), "", Ctl::Pick(days)));
                    v.push(l(What::KeepMb, tr("最多占多大", "At most"), tr("满了从最旧的删起", "The oldest go first"), Ctl::Pick(most)));
                    v.push(l(
                        What::FindText,
                        tr("能按图里的字找", "Find pictures by the words in them"),
                        tr("每张图会在后台认一遍字", "Reads each picture in the background"),
                        Ctl::Toggle(c.find_text),
                    ));
                    v.push(l(What::Skip, tr("这些软件不留", "Never keep these programs"), "", Ctl::Field(2)));
                }
                let (n, size) = self.stored;
                let size = if size < 1 << 20 { format!("{} KB", size.div_ceil(1024)) } else { format!("{} MB", size >> 20) };
                let now = if n == 0 { tr("还没有图", "Nothing yet").to_string() } else { format!("{n}{}{size}", tr(" 张，", " pictures, ")) };
                let clear = if self.sure { tr("确定全部删掉", "Really delete all") } else { tr("清空", "Delete all") };
                let open = tr("打开", "Open").to_string();
                v.push(l(What::Stored, tr("现在有", "In it now"), &now, Ctl::Buttons(if n > 0 { vec![clear.into(), open] } else { vec![open] })));
                v
            }
            Page::General => {
                let mac = cfg!(target_os = "macos");
                let (name, menu) = if mac {
                    // Written into the program's bundle, so there is nothing to turn on.
                    (
                        tr("访达里的右键菜单", "In Finder's menu"),
                        tr("右键图片，“服务”里有“用 Jie 取字”；脚本可以打开 jie://shot", "Services: Copy text with Jie. Scripts can open jie://shot"),
                    )
                } else {
                    (
                        tr("加进系统的菜单", "In the system's menus"),
                        tr(
                            "右键图片能取字，“打开方式”里有 Jie，网页和脚本能用 jie://shot",
                            "Copy text from picture files, Open with, and jie://shot for scripts",
                        ),
                    )
                };
                vec![
                    l(
                        What::Language,
                        tr("语言", "Language"),
                        "",
                        pick(&[
                            (tr("跟随系统", "System"), c.language.is_none()),
                            (Lang::Zh.name(), c.language == Some(Lang::Zh)),
                            (Lang::Hant.name(), c.language == Some(Lang::Hant)),
                            (Lang::Ja.name(), c.language == Some(Lang::Ja)),
                            (Lang::En.name(), c.language == Some(Lang::En)),
                        ]),
                    ),
                    l(What::Theme, tr("外观", "Appearance"), "", three(c.theme, tr("浅色", "Light"), tr("深色", "Dark"))),
                    l(What::Autostart, tr("开机自动启动", "Start with the computer"), "", Ctl::Toggle(c.autostart)),
                    l(What::FileMenu, name, menu, if mac { Ctl::Buttons(Vec::new()) } else { Ctl::Toggle(c.file_menu) }),
                    l(
                        What::Guide,
                        tr("第一次打开时的引导", "The greeting from the first start"),
                        "",
                        Ctl::Buttons(vec![tr("再看一次", "Show").into()]),
                    ),
                ]
            }
        }
    }

    fn job_line(&self, i: usize, j: Job) -> Line {
        let text = match j {
            Job::Shot => tr("截图", "Screenshot"),
            Job::PinClipboard => tr("把剪贴板贴在屏幕上", "Pin the clipboard"),
            Job::Scroll => tr("长截图", "Scrolling capture"),
            Job::Ocr => tr("识别文字", "Read text"),
            Job::Screen => tr("直接截整个屏幕", "Whole screen at once"),
            Job::Window => tr("只选窗口", "Pick a window"),
            Job::Last => tr("再截一次上次的区域", "The last area again"),
            Job::History => tr("打开历史", "Open the history"),
            Job::Record => tr("录屏，再按一次录完", "Record; again to finish"),
            Job::Replay => tr("存下刚过去的一段", "Save what just happened"),
            Job::Translate => tr("翻译一块区域", "Translate an area"),
        };
        let sub = match (self.taken[i], self.by_desktop) {
            (false, _) => String::new(),
            (true, false) => tr("这个快捷键被别的软件占了，换一个", "Taken by another program, choose another").into(),
            (true, true) => format!("{} jie {}", tr("要在桌面的快捷键设置里绑定命令", "Bind this command in your desktop's settings:"), j.word()),
        };
        Line { what: What::Job(i as u8), label: text.into(), sub, ctl: Ctl::Key(i as u8) }
    }

    fn row(&self, i: usize) -> Rect {
        // The looks page shows a sample on top.
        let top = TOP + if self.page == Page::Look { 128.0 } else { 0.0 };
        let h = match self.page {
            Page::Look => 42.0,
            // As many as there are have to fit.
            Page::Keys => ((TALL - TOP - 40.0) / (JOBS.len() + 1) as f32).min(ROW),
            _ => ROW,
        };
        rect(self.u(SIDE + 24.0), self.u(top + i as f32 * h), self.u(WIDE - SIDE - 48.0), self.u(h))
    }

    /// Everything that can be pressed, with its words and whether it is on.
    fn parts(&self, f: &Fonts) -> Vec<(Set, Rect, String, bool)> {
        if self.page == Page::Welcome {
            return self.welcome_parts(f);
        }
        let mut v = vec![(Set::Close, rect(self.u(WIDE - 46.0), self.u(12.0), self.u(34.0), self.u(34.0)), String::new(), false)];
        for (i, p) in PAGES.iter().enumerate() {
            let r = rect(self.u(10.0), self.u(TOP + 4.0 + i as f32 * 40.0), self.u(SIDE - 20.0), self.u(36.0));
            v.push((Set::Page(*p), r, p.name().into(), *p == self.page));
        }
        let h = self.u(30.0);
        for (i, line) in self.lines().iter().enumerate() {
            let r = self.row(i);
            let right = r.right();
            let y = r.y + (r.h - h) / 2;
            let part = |n: usize| Set::Part(line.what, n as u8);
            match &line.ctl {
                Ctl::Toggle(on) => {
                    let (w, h) = (self.u(42.0), self.u(24.0));
                    v.push((part(0), rect(right - w, r.y + (r.h - h) / 2, w, h), String::new(), *on));
                }
                Ctl::Key(k) => v.extend(self.key_parts(*k as usize, rect(r.x, y, r.w, h))),
                Ctl::Field(_) => v.push((part(0), rect(right - self.u(300.0), y, self.u(300.0), h), String::new(), false)),
                Ctl::Secret => {
                    v.push((part(0), rect(right - self.u(300.0), y, self.u(300.0), h), String::new(), false));
                    if self.key_there && !self.fields[talk::KEY].focus {
                        v.push((part(1), rect(right - self.u(30.0), y, self.u(28.0), h), String::new(), false));
                    }
                }
                Ctl::Drop(now) => {
                    let text = f.fit(now, 250.0 * self.scale, 13.5 * self.scale);
                    let w = (f.width(&text, 13.5 * self.scale) as i32 + self.u(44.0)).max(self.u(120.0));
                    v.push((part(0), rect(right - w, y, w, h), text, false));
                }
                Ctl::Note(_) => {}
                Ctl::Slide(_) => v.push((part(0), rect(right - self.u(300.0), y, self.u(300.0), h), String::new(), false)),
                Ctl::Pick(all) => {
                    let ws: Vec<i32> = all.iter().map(|o| f.width(&o.0, 13.5 * self.scale) as i32 + self.u(24.0)).collect();
                    let mut x = right - ws.iter().sum::<i32>();
                    for (n, (o, w)) in all.iter().zip(ws).enumerate() {
                        v.push((part(n), rect(x, y, w, h), o.0.clone(), o.1));
                        x += w;
                    }
                }
                Ctl::Buttons(all) => {
                    let mut x = right;
                    for (n, o) in all.iter().enumerate().rev() {
                        let w = f.width(o, 13.5 * self.scale) as i32 + self.u(32.0);
                        v.push((part(n), rect(x - w, y, w, h), o.clone(), false));
                        x -= w + self.u(8.0);
                    }
                }
                Ctl::Blends => {
                    // The picture's own colours, the blends, the wallpaper, a file.
                    let n = BLENDS.len() + 3;
                    let w = self.u(28.0);
                    for k in 0..n {
                        let x = right - (n - k) as i32 * (w + self.u(6.0)) + self.u(6.0);
                        let on = match self.config.look.ground {
                            Ground::Auto => k == 0,
                            Ground::Blend(b) => k == 1 + b as usize,
                            Ground::Color(_) => false,
                            Ground::Wallpaper => k == n - 2,
                            Ground::Picture => k == n - 1,
                        };
                        v.push((part(k), rect(x, r.y + (r.h - w) / 2, w, w), String::new(), on));
                    }
                }
                Ctl::Presets => {
                    let mut x = right;
                    for (n, (name, look)) in self.config.looks.iter().enumerate().rev() {
                        let name = f.fit(name, 110.0 * self.scale, 13.5 * self.scale);
                        let on = *look == self.config.look;
                        let w = f.width(&name, 13.5 * self.scale) as i32 + self.u(if on { 46.0 } else { 24.0 });
                        if x - w < r.x + self.u(70.0) {
                            break;
                        }
                        v.push((part(n), rect(x - w, y, w, h), name, on));
                        if on {
                            v.push((part(100 + n), rect(x - self.u(28.0), y, self.u(28.0), h), String::new(), false));
                        }
                        x -= w + self.u(6.0);
                    }
                }
            }
        }
        v
    }

    /// A field for a shortcut at the right end of `r`, and the cross beside it.
    fn key_parts(&self, k: usize, r: Rect) -> Vec<(Set, Rect, String, bool)> {
        let listening = self.listening == Some(k);
        let text = match (&self.config.keys[k], listening) {
            (_, true) => tr("按下快捷键…", "Press keys…").to_string(),
            (Some(k), _) => k.show(),
            (None, _) => tr("未设置", "None").to_string(),
        };
        let what = What::Job(k as u8);
        let w = self.u(168.0);
        let mut v = vec![(Set::Part(what, 0), rect(r.right() - w, r.y, w, r.h), text, listening)];
        if self.config.keys[k].is_some() && !listening {
            v.push((Set::Part(what, 1), rect(r.right() - w - self.u(32.0), r.y, self.u(28.0), r.h), String::new(), false));
        }
        v
    }

    fn welcome_parts(&self, f: &Fonts) -> Vec<(Set, Rect, String, bool)> {
        let (w, h) = self.size();
        let mut v = vec![(Set::Close, rect(w - self.u(46.0), self.u(12.0), self.u(34.0), self.u(34.0)), String::new(), false)];
        v.extend(self.key_parts(0, rect(self.u(40.0), self.u(136.0), w - self.u(80.0), self.u(30.0))));
        let button = |right: i32, text: &str| {
            let bw = f.width(text, 14.0 * self.scale) as i32 + self.u(40.0);
            rect(right - bw, h - self.u(62.0), bw, self.u(38.0))
        };
        let right = w - self.u(40.0);
        if self.locked {
            let text = tr("允许", "Allow");
            v.push((Set::Allow, rect(right - self.u(84.0), self.u(318.0), self.u(84.0), self.u(30.0)), text.into(), true));
        }
        let text = tr("截一张试试", "Take one now");
        let r = button(right, text);
        v.push((Set::Try, r, text.into(), true));
        let text = tr("去设置", "Settings");
        v.push((Set::Page(Page::Keys), button(r.x - self.u(10.0), text), text.into(), false));
        v
    }

    fn at(&self, p: Point, f: &Fonts) -> Option<Set> {
        // The small crosses lie on or beside larger parts and come first.
        let all = self.parts(f);
        all.iter().filter(|c| c.1.contains(p)).min_by_key(|c| c.1.w * c.1.h).map(|c| c.0)
    }

    pub fn cursor(&self) -> Cursor {
        match self.hover {
            Some(Set::Part(w, 0)) if Self::field_of(w).is_some() => Cursor::Text,
            Some(_) => Cursor::Hand,
            None => Cursor::Arrow,
        }
    }

    fn field_of(what: What) -> Option<usize> {
        Some(match what {
            What::Name => 0,
            What::Caption => 1,
            What::Skip => 2,
            What::SavePreset => 3,
            w => talk::KEY + talk::BOXES.iter().position(|b| *b == w)?,
        })
    }

    fn what_of(n: usize) -> What {
        *[What::Name, What::Caption, What::Skip, What::SavePreset].iter().chain(&talk::BOXES).nth(n).unwrap_or(&What::Name)
    }

    /// The Tab key leaves the field that is being typed into.
    pub fn leave_field(&mut self) -> Option<Wish> {
        let n = self.focus()?;
        self.fields[n].focus = false;
        Some(if n == talk::KEY && !self.fields[n].text.trim().is_empty() { Wish::KeepKey } else { Wish::Repaint })
    }

    fn focus(&self) -> Option<usize> {
        self.fields.iter().position(|f| f.focus)
    }

    fn field_rect(&self, n: usize, f: &Fonts) -> Rect {
        if n == talk::FILTER {
            return self.list().and_then(|l| l.1).unwrap_or(Rect::EMPTY);
        }
        self.parts(f).iter().find(|p| p.0 == Set::Part(Self::what_of(n), 0)).map_or(Rect::EMPTY, |p| p.1)
    }

    /// Where typed text goes, for the input method.
    pub fn caret(&self, f: &Fonts) -> Option<Rect> {
        let n = self.focus()?;
        Some(self.fields[n].caret_rect(self.field_rect(n, f), self.scale, f))
    }

    pub fn chosen(&self) -> Option<&str> {
        self.focus().map(|n| self.fields[n].chosen())
    }

    pub fn cut(&mut self) -> Wish {
        let Some(n) = self.focus() else { return Wish::Repaint };
        self.fields[n].cut();
        self.field_changed(n)
    }

    fn field_changed(&mut self, n: usize) -> Wish {
        let t = self.fields[n].text.trim().to_string();
        match n {
            0 => self.config.name = if t.is_empty() { crate::config::NAME.into() } else { t },
            1 => self.config.look.caption = t,
            2 => self.config.skip = t.split([',', '，', '、']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
            3 => return Wish::Repaint,
            _ => return self.talk_typed(n),
        }
        Wish::Changed
    }

    /// Everything that happens in the window; positions count from its corner.
    pub fn input(&mut self, i: &Input, f: &Fonts) -> Option<Wish> {
        if self.open.is_some() {
            return self.list_input(i, f);
        }
        match i {
            Input::Move(p, _) => {
                if let Some(w) = self.dragging {
                    return Some(self.slide(w, *p, f));
                }
                let h = self.at(*p, f);
                (std::mem::replace(&mut self.hover, h) != h).then_some(Wish::Repaint)
            }
            Input::Up { .. } => self.dragging.take().map(|_| Wish::Changed),
            Input::Down { at, button: Button::Left, .. } => {
                let hit = self.at(*at, f);
                self.hover = hit;
                self.listening = None;
                self.note.clear();
                // A key that was typed is kept as soon as something else is done.
                let typed =
                    self.fields[talk::KEY].focus && !self.fields[talk::KEY].text.is_empty() && !matches!(hit, Some(Set::Part(What::TalkKey, 0)));
                for x in &mut self.fields {
                    x.focus = false;
                }
                let sure = std::mem::take(&mut self.sure);
                if typed && !matches!(hit, Some(Set::Close)) {
                    return Some(Wish::KeepKey);
                }
                let Some(hit) = hit else {
                    return Some(if at.y < self.u(TOP - 8.0) { Wish::Drag } else { Wish::Changed });
                };
                let wish = self.press(hit, sure, *at, f);
                if let (Set::Part(w, 0), Some(n)) = (hit, self.focus())
                    && Self::field_of(w) == Some(n)
                {
                    let r = self.field_rect(n, f);
                    self.fields[n].input(i, r, self.scale, f);
                }
                Some(wish)
            }
            Input::Key(k, m) if self.listening.is_some() => Some(self.record(*k, *m, false)),
            Input::Key(Key::Esc, _) if self.focus().is_none() => Some(Wish::Close),
            Input::Key(Key::Char('w'), m) if m.ctrl => Some(Wish::Close),
            Input::Key(Key::Tab, m) if m.ctrl => {
                let i = PAGES.iter().position(|p| *p == self.page)?;
                let n = PAGES.len();
                Some(self.turn_to(PAGES[(i + if m.shift { n - 1 } else { 1 }) % n]))
            }
            _ => {
                let n = self.focus()?;
                let r = self.field_rect(n, f);
                Some(match self.fields[n].input(i, r, self.scale, f) {
                    Typed::Nothing => Wish::Repaint,
                    Typed::Changed => self.field_changed(n),
                    Typed::Enter if n == 3 => self.keep_look(),
                    Typed::Enter if n == talk::KEY => {
                        self.fields[n].focus = false;
                        if self.fields[n].text.trim().is_empty() { Wish::Repaint } else { Wish::KeepKey }
                    }
                    Typed::Enter | Typed::Esc => {
                        self.fields[n].focus = false;
                        Wish::Repaint
                    }
                    Typed::Copy => Wish::Copy,
                    Typed::Cut => Wish::Cut,
                    Typed::Paste => Wish::Paste,
                })
            }
        }
    }

    fn turn_to(&mut self, p: Page) -> Wish {
        self.page = p;
        self.more = false;
        if p == Page::Talk { Wish::Talk } else { Wish::Repaint }
    }

    fn keep_look(&mut self) -> Wish {
        let name = self.fields[3].text.trim().replace(['=', '\n'], " ");
        if name.is_empty() {
            return Wish::Repaint;
        }
        let look = self.config.look.clone();
        match self.config.looks.iter_mut().find(|l| l.0 == name) {
            Some(l) => l.1 = look,
            None => self.config.looks.push((name, look)),
        }
        self.fields[3].set("");
        self.fields[3].focus = false;
        Wish::Changed
    }

    fn slide(&mut self, w: What, p: Point, f: &Fonts) -> Wish {
        let Some((_, r, ..)) = self.parts(f).into_iter().find(|x| x.0 == Set::Part(w, 0)) else { return Wish::Repaint };
        let k = self.u(44.0);
        let v = ((p.x - r.x) as f32 / (r.w - k).max(1) as f32).clamp(0.0, 1.0);
        let l = &mut self.config.look;
        match w {
            What::Radius => l.radius = (v * 40.0).round() as u8,
            What::Shadow => l.shadow = (v * 20.0).round() as u8 * 5,
            _ => l.pad = (v * 30.0).round() as u8 * 4,
        }
        Wish::Repaint
    }

    fn press(&mut self, s: Set, sure: bool, at: Point, f: &Fonts) -> Wish {
        let (what, n) = match s {
            Set::Close => return Wish::Close,
            Set::Try => return Wish::Try,
            Set::Allow => return Wish::Allow,
            Set::Page(p) => return self.turn_to(p),
            Set::Item(_) => return Wish::Repaint,
            Set::Part(w, n) => (w, n as usize),
        };
        let c = &mut self.config;
        let choice = [Choice::Auto, Choice::A, Choice::B][n.min(2)];
        match what {
            What::TalkTool => {}
            What::Job(k) if n == 0 => {
                self.listening = Some(k as usize);
                return Wish::Listen;
            }
            What::Job(k) => c.keys[k as usize] = None,
            What::PrintKey => c.print_key ^= true,
            What::Delay => c.delay = DELAYS[n],
            What::HideIcons => c.hide_icons ^= true,
            What::HideSelf => c.hide_self ^= true,
            What::Thumb => c.thumb = THUMBS[n],
            What::ThumbSide => c.thumb_left = n == 0,
            What::Dress => {
                c.look.dress = [Dress::Plain, Dress::Clear, Dress::Back][n];
                if c.look.dress != Dress::Plain && c.look.radius == 0 && c.look.shadow == 0 && c.look.pad == 0 {
                    c.look = Look { dress: c.look.dress, ..Look::default() };
                }
            }
            What::Ground => {
                let b = BLENDS.len();
                c.look.ground = match n {
                    0 => Ground::Auto,
                    n if n <= b => Ground::Blend(n as u8 - 1),
                    n if n == b + 1 => Ground::Wallpaper,
                    _ => Ground::Picture,
                };
                c.look.dress = Dress::Back;
                if n > b {
                    return Wish::Paper;
                }
            }
            What::Radius | What::Shadow | What::Pad => {
                self.dragging = Some(what);
                return self.slide(what, at, f);
            }
            What::Presets if n >= 100 => {
                c.looks.remove(n - 100);
            }
            What::Presets => {
                c.look = c.looks[n].1.clone();
                let caption = c.look.caption.clone();
                self.fields[1].set(&caption);
                if matches!(self.config.look.ground, Ground::Wallpaper | Ground::Picture) {
                    return Wish::Paper;
                }
            }
            What::Name | What::Caption | What::Skip | What::SavePreset => {
                if let Some(n) = Self::field_of(what) {
                    self.fields[n].focus = true;
                }
                return Wish::Repaint;
            }
            What::Words => {
                let word = WORDS[n].0;
                let now = self.fields[0].text.clone();
                let gap = if now.is_empty() || word == "/" || now.ends_with(['/', ' ']) { "" } else { " " };
                self.fields[0].set(&format!("{now}{gap}{word}"));
                return self.field_changed(0);
            }
            What::FilmSpeed => c.film.fps = SPEEDS[n],
            What::FilmCount => c.film.count = COUNTS[n],
            What::FilmLast => c.film.last = LASTS[n + 1],
            What::FilmClicks => c.film.clicks ^= true,
            What::FilmKeys => c.film.keys ^= true,
            What::FilmPointer => c.film.pointer ^= true,
            What::FilmHevc => c.film.hevc ^= true,
            What::TalkOn | What::TalkTo | What::TalkSecond | What::TalkService | What::TalkHome | What::TalkKey => return self.talk_press(what, n),
            What::TalkModel | What::TalkThink | What::TalkSees | What::TalkMore | What::TalkWay => return self.talk_press(what, n),
            What::TalkAddress | What::TalkWarmth | What::TalkMost | What::TalkExtra => return self.talk_press(what, n),
            What::TalkWords | What::TalkNever | What::Filter => return self.talk_press(what, n),
            What::Folder => return if n == 0 { Wish::OpenFolder } else { Wish::Folder },
            What::Format => c.format = self.formats[n],
            What::Half => c.half ^= true,
            What::Bright => c.bright ^= true,
            What::Copies => c.save_copies ^= true,
            What::History => c.history ^= true,
            What::KeepDays => c.keep_days = DAYS[n],
            What::KeepMb => c.keep_mb = SIZES[n],
            What::FindText => c.find_text ^= true,
            What::Stored if n == 1 || self.stored.0 == 0 => return Wish::OpenHistory,
            What::Stored if sure => return Wish::ClearHistory,
            What::Stored => {
                self.sure = true;
                return Wish::Repaint;
            }
            What::Language => c.language = n.checked_sub(1).map(|n| Lang::ALL[n]),
            What::Theme => c.theme = choice,
            What::Autostart => c.autostart ^= true,
            What::FileMenu => c.file_menu ^= true,
            What::Guide => {
                self.page = Page::Welcome;
                return Wish::Repaint;
            }
        }
        Wish::Changed
    }

    /// A key while recording a shortcut.
    pub fn record(&mut self, k: Key, m: Mods, meta: bool) -> Wish {
        let Some(i) = self.listening else { return Wish::Repaint };
        match k {
            Key::Esc => {
                self.listening = None;
                Wish::Changed
            }
            Key::Char(_) | Key::F(_) | Key::Print | Key::Space => {
                let h = Hotkey { mods: m, meta, key: k };
                if !h.is_safe() {
                    self.note = tr("加上 Ctrl 或 Alt，不然打字时会误触", "Add Ctrl or Alt, or typing would trigger it").into();
                    return Wish::Repaint;
                }
                for (j, o) in self.config.keys.iter_mut().enumerate() {
                    if j != i && *o == Some(h) {
                        *o = None;
                    }
                }
                self.config.keys[i] = Some(h);
                self.listening = None;
                self.note.clear();
                Wish::Changed
            }
            _ => Wish::Repaint,
        }
    }

    // ---- painting ---------------------------------------------------------------------

    pub fn paint(&self, c: &mut Canvas, f: &Fonts) {
        let t = theme();
        let s = self.scale;
        let o = pt(c.bounds.x, c.bounds.y);
        let all = c.bounds;
        c.fill_rect(all, t.panel);
        if self.page == Page::Welcome {
            self.paint_welcome(c, f, o);
        } else {
            c.fill_rect(rect(o.x, o.y, self.u(SIDE), all.h), mix(t.panel, t.text, 8));
            logo(c, rect(o.x + self.u(18.0), o.y + self.u(16.0), self.u(26.0), self.u(26.0)));
            f.put(c, tr("截", "Jie"), (o.x + self.u(54.0)) as f32, o.y + self.u(18.0), 16.0 * s, t.text);
            f.put(c, self.page.name(), (o.x + self.u(SIDE + 24.0)) as f32, o.y + self.u(18.0), 17.0 * s, t.text);
            if self.page == Page::Look {
                self.paint_sample(c, f, o);
            }
            let px = 14.0 * s;
            for (i, l) in self.lines().iter().enumerate() {
                let r = self.row(i).offset(o.x, o.y);
                let lh = f.metrics(px).1 as i32;
                let y = if l.sub.is_empty() { r.y + (r.h - lh) / 2 } else { r.y + r.h / 2 - lh + self.u(3.0) };
                f.put(c, &l.label, r.x as f32, y, px, t.text);
                let room = match l.ctl {
                    Ctl::Toggle(_) => r.w - self.u(60.0),
                    Ctl::Field(_) | Ctl::Slide(_) | Ctl::Secret => r.w - self.u(312.0),
                    Ctl::Key(_) => r.w - self.u(210.0),
                    Ctl::Note(_) => r.w - self.u(80.0),
                    _ => r.w - self.u(150.0),
                };
                if let Ctl::Note(text) = &l.ctl {
                    let y = r.y + (r.h - f.metrics(13.0 * s).1 as i32) / 2;
                    f.put(c, text, r.right() as f32 - f.width(text, 13.0 * s), y, 13.0 * s, t.faint);
                }
                let ink = if matches!(l.what, What::Job(k) if self.taken[k as usize]) && !self.by_desktop { 0xFFE5484D } else { t.faint };
                f.put(c, &f.fit(&l.sub, room as f32, 11.5 * s), r.x as f32, y + lh - self.u(2.0), 11.5 * s, ink);
            }
        }
        self.paint_parts(c, f, o);
        self.paint_list(c, f, o);
        c.frame(all, 1, crate::ui::rim(&t));
        if self.page == Page::Welcome && self.note.is_empty() {
            return;
        }
        let foot = self.foot();
        let x = if self.page == Page::Welcome { 40.0 } else { SIDE + 24.0 };
        let y = all.bottom() - self.u(if self.page == Page::Welcome { 92.0 } else { 32.0 });
        let ink = match (self.note.is_empty(), self.good) {
            (true, _) => t.faint,
            (_, true) => t.accent,
            _ => 0xFFE5484D,
        };
        f.put(c, &foot, (o.x + self.u(x)) as f32, y, 12.0 * s, ink);
    }

    /// Labels that run into what stands beside them, or are cut. Only for the tests.
    #[cfg(debug_assertions)]
    pub fn crowded(&self, f: &Fonts) -> Vec<String> {
        let parts = self.parts(f);
        let mut out = Vec::new();
        for p in PAGES.iter().filter(|p| f.width(p.name(), 14.0 * self.scale) > (SIDE - 20.0 - 42.0) * self.scale) {
            out.push(p.name().to_string());
        }
        for (i, l) in self.lines().iter().enumerate() {
            let r = self.row(i);
            let end = parts.iter().filter(|p| matches!(p.0, Set::Part(w, _) if w == l.what)).map(|p| p.1.x).min().unwrap_or(r.right());
            let room = (end - r.x - self.u(8.0)) as f32;
            if f.width(&l.label, 14.0 * self.scale) > room || f.width(&l.sub, 11.5 * self.scale) > room {
                out.push(format!("{} / {}", l.label, l.sub));
            }
        }
        out
    }

    fn paint_parts(&self, c: &mut Canvas, f: &Fonts, o: Point) {
        let t = theme();
        let s = self.scale;
        let parts = self.parts(f);
        let lines = self.lines();
        // A common bed under choices.
        for l in lines.iter().filter(|l| matches!(l.ctl, Ctl::Pick(_))) {
            let r = parts.iter().filter(|p| matches!(p.0, Set::Part(w, _) if w == l.what)).fold(Rect::EMPTY, |a, p| a.union(&p.1));
            c.fill_rrect(r.offset(o.x, o.y), 8.0 * s, t.hover);
        }
        for (set, r, text, on) in parts {
            let r = r.offset(o.x, o.y);
            let hot = self.hover == Some(set);
            let plain = |c: &mut Canvas, strong: bool| {
                let bed = match (strong, hot) {
                    (true, false) => t.accent,
                    (true, true) => mix(t.accent, t.text, 30),
                    (false, true) => t.line,
                    (false, false) => t.hover,
                };
                c.fill_rrect(r, 8.0 * s, bed);
                f.put_centered(c, &text, r, 13.5 * s, if strong { t.on_accent } else { t.text });
            };
            let (what, n) = match set {
                Set::Close => {
                    if hot {
                        c.fill_rrect(r, 8.0 * s, t.hover);
                    }
                    icon(c, Icon::Close, r, self.u(18.0), t.faint);
                    continue;
                }
                Set::Try | Set::Allow => {
                    plain(c, true);
                    continue;
                }
                Set::Page(_) if self.page == Page::Welcome => {
                    plain(c, false);
                    continue;
                }
                Set::Page(p) => {
                    if on || hot {
                        c.fill_rrect(r, 8.0 * s, if on { t.soft_accent } else { t.hover });
                    }
                    let ink = if on { t.accent } else { t.text };
                    icon(c, p.icon(), rect(r.x + self.u(6.0), r.y, self.u(30.0), r.h), self.u(18.0), ink);
                    let y = r.y + (r.h - f.metrics(14.0 * s).1 as i32) / 2;
                    f.put(c, &text, (r.x + self.u(42.0)) as f32, y, 14.0 * s, ink);
                    continue;
                }
                Set::Part(w, n) => (w, n as usize),
                Set::Item(_) => continue,
            };
            let line = lines.iter().find(|l| l.what == what);
            match line.map(|l| &l.ctl) {
                Some(Ctl::Toggle(_)) => {
                    c.fill_rrect(r, r.h as f32 / 2.0, if on { t.accent } else { mix(t.panel, t.text, 60) });
                    let k = r.h as f32 / 2.0;
                    let x = if on { r.right() as f32 - k } else { r.x as f32 + k };
                    c.circle(x, r.y as f32 + k, k - 2.5 * s, 0xFFFFFFFF);
                }
                Some(Ctl::Field(k)) => self.fields[*k as usize].paint(c, r, s, f, hot),
                Some(Ctl::Slide(v)) => {
                    let room = r.w - self.u(44.0);
                    let y = r.y + r.h / 2;
                    let x = r.x + (room as f32 * v) as i32;
                    c.fill_rrect(rect(r.x, y - self.u(2.0), room, self.u(4.0)), 2.0 * s, mix(t.panel, t.text, 50));
                    c.fill_rrect(rect(r.x, y - self.u(2.0), x - r.x, self.u(4.0)), 2.0 * s, t.accent);
                    c.circle(x as f32, y as f32, 7.0 * s, t.accent);
                    c.circle(x as f32, y as f32, 3.0 * s, t.on_accent);
                    let l = &self.config.look;
                    let show = match what {
                        What::Radius => l.radius.to_string(),
                        What::Shadow => format!("{}%", l.shadow),
                        _ => l.pad.to_string(),
                    };
                    let w = f.width(&show, 12.5 * s);
                    let ty = r.y + (r.h - f.metrics(12.5 * s).1 as i32) / 2;
                    f.put(c, &show, r.right() as f32 - w, ty, 12.5 * s, t.faint);
                }
                Some(Ctl::Secret) if n == 1 => icon(c, Icon::Close, r, self.u(13.0), if hot { t.text } else { t.faint }),
                Some(Ctl::Secret) => {
                    let box_ = &self.fields[talk::KEY];
                    box_.paint(c, r, s, f, hot);
                    if self.key_there && box_.text.is_empty() && !box_.focus {
                        c.fill_rrect(r, 7.0 * s, t.hover);
                        f.put(c, "••••••••••••", (r.x + self.u(10.0)) as f32, r.y + (r.h - f.metrics(13.5 * s).1 as i32) / 2, 13.5 * s, t.text);
                    }
                }
                Some(Ctl::Drop(_)) => {
                    c.fill_rrect(r, 8.0 * s, if hot { t.line } else { t.hover });
                    let y = r.y + (r.h - f.metrics(13.5 * s).1 as i32) / 2;
                    f.put(c, &text, (r.x + self.u(14.0)) as f32, y, 13.5 * s, t.text);
                    let (x, y) = ((r.right() - self.u(18.0)) as f32, r.center().y as f32);
                    c.line(x - 4.0 * s, y - 2.0 * s, x, y + 2.0 * s, 1.5 * s, t.faint);
                    c.line(x, y + 2.0 * s, x + 4.0 * s, y - 2.0 * s, 1.5 * s, t.faint);
                }
                Some(Ctl::Note(_)) => {}
                Some(Ctl::Blends) => self.paint_blend(c, r, n, on, hot),
                Some(Ctl::Buttons(_)) => plain(c, false),
                Some(Ctl::Presets) if n >= 100 => icon(c, Icon::Close, r, self.u(13.0), if hot { t.text } else { t.accent }),
                Some(Ctl::Presets) => {
                    c.fill_rrect(
                        r,
                        8.0 * s,
                        if on {
                            t.soft_accent
                        } else if hot {
                            t.line
                        } else {
                            t.hover
                        },
                    );
                    let y = r.y + (r.h - f.metrics(13.5 * s).1 as i32) / 2;
                    f.put(c, &text, (r.x + self.u(12.0)) as f32, y, 13.5 * s, if on { t.accent } else { t.text });
                }
                Some(Ctl::Pick(_)) => {
                    if on {
                        c.fill_rrect(r.grow(-self.u(2.0)), 6.0 * s, t.soft_accent);
                    }
                    let ink = if on {
                        t.accent
                    } else if hot {
                        t.text
                    } else {
                        t.faint
                    };
                    f.put_centered(c, &text, r, 13.5 * s, ink);
                }
                // A shortcut, also on the greeting, which has no rows.
                Some(Ctl::Key(_)) | None => {
                    if n == 1 {
                        icon(c, Icon::Close, r, self.u(13.0), if hot { t.text } else { t.faint });
                        continue;
                    }
                    c.fill_rrect(r, 7.0 * s, if on { t.soft_accent } else { t.hover });
                    if on || hot {
                        c.stroke_rrect(r, 7.0 * s, 1.0, if on { t.accent } else { mix(t.panel, t.text, 70) });
                    }
                    let What::Job(k) = what else { continue };
                    let ink = if self.taken[k as usize] && !self.by_desktop {
                        0xFFE5484D
                    } else if on {
                        t.accent
                    } else if self.config.keys[k as usize].is_some() {
                        t.text
                    } else {
                        t.faint
                    };
                    f.put_centered(c, &text, r, 13.5 * s, ink);
                }
            }
        }
    }

    fn paint_blend(&self, c: &mut Canvas, r: Rect, n: usize, on: bool, hot: bool) {
        let t = theme();
        let s = self.scale;
        let b = BLENDS.len();
        if n == 0 || n > b {
            c.fill_rrect(r, 7.0 * s, if hot { t.line } else { t.hover });
            let what = if n == 0 {
                Icon::Dropper
            } else if n == b + 1 {
                Icon::Desktop
            } else {
                Icon::Picture
            };
            icon(c, what, r, self.u(17.0), if on { t.accent } else { t.text });
        } else {
            let (_, _, from, to) = BLENDS[n - 1];
            let mut path = Path::new();
            path.rrect(r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32, 7.0 * s, false);
            let clip = c.clip;
            // Corner to corner.
            path.fill(clip, &mut |y, x0, x1, a| {
                for x in x0..x1 {
                    let k = (x - r.x + y - r.y).clamp(0, 2 * r.w) * 255 / (2 * r.w);
                    c.fill_rect(rect(x, y, 1, 1), with_alpha(mix(from, to, k as u32), a as u32));
                }
            });
        }
        if on {
            c.stroke_rrect(r.grow(self.u(2.0)), 8.0 * s, 2.0 * s, t.accent);
        }
    }

    /// A small screenshot, dressed as chosen.
    fn paint_sample(&self, c: &mut Canvas, f: &Fonts, o: Point) {
        let t = theme();
        let s = self.scale;
        let well = rect(o.x + self.u(SIDE + 24.0), o.y + self.u(TOP - 4.0), self.u(WIDE - SIDE - 48.0), self.u(124.0));
        c.fill_rrect(well, 8.0 * s, t.hover);
        let (w, h) = (self.u(440.0), self.u(250.0));
        let mut pic = Image::filled(w, h, 0xFFF7F8FA);
        {
            let mut p = Canvas::on(&mut pic, pt(0, 0));
            p.fill_rect(rect(0, 0, w, self.u(34.0)), 0xFF2B5FD9);
            p.fill_rrect(rect(self.u(24.0), self.u(60.0), self.u(160.0), self.u(160.0)), 10.0 * s, 0xFFF5B83D);
            for (i, k) in [200.0, 170.0, 190.0, 120.0].iter().enumerate() {
                p.fill_rrect(rect(self.u(210.0), self.u(66.0 + i as f32 * 40.0), self.u(*k), self.u(16.0)), 5.0 * s, 0xFFC9CED6);
            }
        }
        let done = self.config.look.apply(&pic, s, None, self.paper.as_deref(), f);
        let k = ((well.w - self.u(20.0)) as f32 / done.w as f32).min((well.h - self.u(12.0)) as f32 / done.h as f32);
        let small = done.resized(((done.w as f32 * k) as i32).max(1), ((done.h as f32 * k) as i32).max(1));
        c.blend(&small, pt(well.center().x - small.w / 2, well.center().y - small.h / 2), 255);
    }

    /// The line at the bottom.
    fn foot(&self) -> String {
        if self.note.is_empty() {
            let word = if self.config.talks.on {
                tr("，只在你要翻译时联网，不收集任何东西", ", goes online only to translate, collects nothing")
            } else {
                tr("，不联网，不收集任何东西", ", never goes online, collects nothing")
            };
            concat!("Jie ", env!("CARGO_PKG_VERSION")).to_string() + word
        } else {
            self.note.clone()
        }
    }

    /// What the first window says: how far down, and its two lines.
    fn greeting(&self) -> Vec<(f32, &'static str, &'static str)> {
        let place = if cfg!(target_os = "macos") {
            tr("它住在屏幕顶上的菜单栏里", "It lives in the menu bar at the top")
        } else if cfg!(windows) {
            tr("它住在右下角的托盘里，可能收在小箭头后面", "It lives in the tray at the bottom right, maybe behind the arrow")
        } else {
            tr("它住在托盘里；桌面没有托盘就用命令 jie", "It lives in the tray; without one, run jie")
        };
        let rows = [
            (136.0, tr("按这个键，随时截图", "Press this anywhere"), tr("点右边可以换成别的", "Click it to choose another")),
            (
                196.0,
                tr("拖动框一块，或单击一个窗口", "Drag over an area, or click a window"),
                tr("双击或按回车就复制好了，按 F1 看全部用法", "Double click or Enter copies it, F1 shows everything"),
            ),
            (256.0, tr("单击图标截图，右键有更多", "Click the icon to capture, right click for more"), place),
        ];
        let permit = (
            316.0,
            tr("让 Jie 看屏幕", "Let Jie see the screen"),
            tr("系统要你点一次允许，不然只能截到壁纸", "macOS asks once; without it only the wallpaper is captured"),
        );
        rows.into_iter().chain(self.locked.then_some(permit)).collect()
    }

    fn paint_welcome(&self, c: &mut Canvas, f: &Fonts, o: Point) {
        let t = theme();
        let s = self.scale;
        let x = o.x + self.u(40.0);
        logo(c, rect(x, o.y + self.u(34.0), self.u(40.0), self.u(40.0)));
        f.put(c, tr("截，装好了", "Jie is ready"), (x + self.u(54.0)) as f32, o.y + self.u(32.0), 20.0 * s, t.text);
        let sub = tr("三件事，看完就会用", "Three things, and you know it all");
        f.put(c, sub, (x + self.u(54.0)) as f32, o.y + self.u(58.0), 12.5 * s, t.faint);
        for (i, (y, a, b)) in self.greeting().into_iter().enumerate() {
            let y = o.y + self.u(y);
            c.circle((x + self.u(13.0)) as f32, (y + self.u(15.0)) as f32, 13.0 * s, t.soft_accent);
            f.put_centered(c, &(i + 1).to_string(), rect(x, y + self.u(2.0), self.u(26.0), self.u(26.0)), 13.5 * s, t.accent);
            f.put(c, a, (x + self.u(40.0)) as f32, y - self.u(2.0), 14.5 * s, t.text);
            f.put(c, b, (x + self.u(40.0)) as f32, y + self.u(19.0), 12.0 * s, t.faint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(s: &mut Settings, f: &Fonts, set: Set) -> Option<Wish> {
        let p = s.parts(f).into_iter().find(|p| p.0 == set).unwrap_or_else(|| panic!("{set:?} is not there")).1.center();
        let m = Mods::default();
        let w = s.input(&Input::Down { at: p, button: Button::Left, clicks: 1, mods: m }, f);
        s.input(&Input::Up { at: p, button: Button::Left, mods: m }, f);
        w
    }

    #[test]
    fn every_page_can_be_used() {
        use_every_page(Config::default());
        let mut c = Config::default();
        (c.talks.on, c.talks.setup.service, c.talks.setup.base) = (true, "qwen".into(), "https://a.b/v1".into());
        use_every_page(c);
    }

    fn use_every_page(c: Config) {
        let f = Fonts::new([]);
        let mut s = Settings::new(1.0, c, Page::Keys);
        for p in PAGES {
            press(&mut s, &f, Set::Page(p));
            assert_eq!(s.page, p);
            let (w, h) = s.size();
            let all = s.parts(&f);
            for (set, r, ..) in &all {
                assert!(rect(0, 0, w, h).contains_rect(r), "{set:?} {r:?}");
            }
            // Nothing breaks, whatever is pressed.
            for (set, ..) in all {
                if set != Set::Close && !matches!(set, Set::Page(_)) && s.parts(&f).iter().any(|x| x.0 == set) {
                    press(&mut s, &f, set);
                }
            }
        }
    }

    #[test]
    fn fields_and_presets() {
        let f = Fonts::new([]);
        let mut s = Settings::new(1.0, Config::default(), Page::Save);
        press(&mut s, &f, Set::Part(What::Name, 0));
        assert!(s.caret(&f).is_some());
        s.input(&Input::Key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() }), &f);
        assert_eq!(s.input(&Input::Text("{app}".into()), &f), Some(Wish::Changed));
        assert_eq!(s.config.name, "{app}");
        press(&mut s, &f, Set::Page(Page::Look));
        press(&mut s, &f, Set::Part(What::Ground, 2));
        press(&mut s, &f, Set::Part(What::SavePreset, 0));
        s.input(&Input::Text("PPT".into()), &f);
        assert_eq!(s.input(&Input::Key(Key::Enter, Mods::default()), &f), Some(Wish::Changed));
        assert_eq!((s.config.looks.len(), s.config.looks[0].1.ground), (1, Ground::Blend(1)));
        press(&mut s, &f, Set::Part(What::Presets, 100));
        assert!(s.config.looks.is_empty());
        // Deleting everything takes two presses.
        s.stored = (3, 1000);
        press(&mut s, &f, Set::Page(Page::History));
        assert_eq!(press(&mut s, &f, Set::Part(What::Stored, 0)), Some(Wish::Repaint));
        assert_eq!(press(&mut s, &f, Set::Part(What::Stored, 0)), Some(Wish::ClearHistory));
    }

    #[test]
    fn shortcuts_are_recorded() {
        let f = Fonts::new([]);
        let mut s = Settings::new(1.0, Config::default(), Page::Keys);
        assert_eq!(press(&mut s, &f, Set::Part(What::Job(7), 0)), Some(Wish::Listen));
        assert_eq!(s.input(&Input::Key(Key::Char('h'), Mods::default()), &f), Some(Wish::Repaint));
        assert!(!s.note.is_empty());
        let m = Mods { ctrl: true, alt: true, shift: false };
        assert_eq!(s.input(&Input::Key(Key::Char('h'), m), &f), Some(Wish::Changed));
        assert_eq!(s.config.keys[7], Hotkey::parse("ctrl+alt+h"));
    }
}
