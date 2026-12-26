//! CoreS3 screen layout. Each draw also builds the touch targets for that view.
use embedded_graphics::{
    framebuffer::Framebuffer,
    mono_font::{
        MonoFont, MonoTextStyle,
        ascii::{FONT_8X13_BOLD, FONT_9X15_BOLD, FONT_10X20},
    },
    pixelcolor::{
        Rgb565 as Color,
        raw::{BigEndian, RawU16},
    },
    prelude::*,
    primitives::{PrimitiveStyle, Rectangle, RoundedRectangle, Triangle},
    text::{Baseline, Text},
};
use heapless::Vec;

pub type Frame = Framebuffer<Color, RawU16, BigEndian, 320, 240, 153600>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Home,
    Files,
    Menu,
    Info,
    Protect,
    Eject,
    Confirm,
    Cancel,
    Prev,
    Next,
    Select(usize),
    New,
    Theme,
    Speed,
    Sound,
    Reader,
    Access,
    Up,
}

#[derive(Default)]
pub struct Targets(Vec<(Rectangle, Action), 10>);
impl Targets {
    pub fn hit(&self, x: u16, y: u16) -> Option<Action> {
        self.0
            .iter()
            .find(|(r, _)| r.contains(Point::new(x.into(), y.into())))
            .map(|&(_, a)| a)
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Sky,
    Orange,
}

const fn rgb(hex: u32) -> Color {
    Color::new(
        (hex >> 19) as u8,
        ((hex >> 10) & 63) as u8,
        ((hex >> 3) & 31) as u8,
    )
}

#[derive(Clone, Copy)]
struct Colors {
    bg: Color,
    ink: Color,
    dim: Color,
    button: Color,
    accent: Color,
    title: Color,
    ok: Color,
    warn: Color,
    track: Color,
}
impl Theme {
    fn colors(self) -> Colors {
        match self {
            Self::Sky => Colors {
                bg: Color::WHITE,
                ink: rgb(0x152331),
                dim: rgb(0x536477),
                button: rgb(0xe8edf2),
                accent: rgb(0x45baff),
                title: rgb(0x0068ac),
                ok: rgb(0x007456),
                warn: rgb(0xb42518),
                track: rgb(0xcdd9e4),
            },
            Self::Orange => Colors {
                bg: rgb(0x090e14),
                ink: rgb(0xf3f6f8),
                dim: rgb(0xacbac7),
                button: rgb(0x222c36),
                accent: rgb(0xffa635),
                title: rgb(0xffa635),
                ok: rgb(0x67e7c0),
                warn: rgb(0xff907c),
                track: rgb(0x35404b),
            },
        }
    }
}

pub struct View<'a> {
    frame: &'a mut Frame,
    targets: &'a mut Targets,
    c: Colors,
}
fn rect(x: i32, y: i32, w: u32, h: u32) -> Rectangle {
    Rectangle::new(Point::new(x, y), Size::new(w, h))
}
impl<'a> View<'a> {
    pub fn new(frame: &'a mut Frame, targets: &'a mut Targets, theme: Theme) -> Self {
        targets.0.clear();
        let c = theme.colors();
        frame.clear(c.bg).unwrap();
        Self { frame, targets, c }
    }
    fn fill(&mut self, r: Rectangle, color: Color) {
        self.frame.fill_solid(&r, color).unwrap();
    }
    fn label(&mut self, x: i32, y: i32, s: &str, font: &MonoFont, color: Color) {
        Text::with_baseline(
            s,
            Point::new(x, y),
            MonoTextStyle::new(font, color),
            Baseline::Middle,
        )
        .draw(self.frame)
        .unwrap();
    }
    fn target(&mut self, r: Rectangle, a: Action) {
        self.targets.0.push((r, a)).expect("too many touch targets");
    }
    fn button(&mut self, r: Rectangle, s: &str, a: Option<Action>, primary: bool) {
        let c = self.c;
        let bg = if primary { c.accent } else { c.button };
        let fg = if primary {
            rgb(0x091727)
        } else if a.is_none() {
            c.dim
        } else if s == "RO" {
            c.warn
        } else {
            c.ink
        };
        RoundedRectangle::with_equal_corners(r, Size::new(6, 6))
            .into_styled(PrimitiveStyle::with_fill(bg))
            .draw(self.frame)
            .unwrap();
        let mid = r.center();
        let icon = matches!(a, Some(Action::Files | Action::Eject | Action::Protect));
        let x = mid.x - (s.len() as i32 * 9 + if icon { 24 } else { 0 }) / 2;
        let y = mid.y;
        match a {
            Some(Action::Files) => {
                self.fill(rect(x, y - 5, 18, 12), fg);
                self.fill(rect(x, y - 8, 8, 4), fg);
                self.fill(rect(x + 2, y - 3, 14, 8), bg);
            }
            Some(Action::Eject) => {
                Triangle::new(
                    Point::new(x, y + 2),
                    Point::new(x + 8, y - 7),
                    Point::new(x + 16, y + 2),
                )
                .into_styled(PrimitiveStyle::with_fill(fg))
                .draw(self.frame)
                .unwrap();
                self.fill(rect(x, y + 5, 17, 3), fg);
            }
            Some(Action::Protect) => {
                self.fill(rect(x + 3, y - 9, 11, 10), fg);
                self.fill(rect(x + 5, y - 7, 7, 8), bg);
                if s == "R/W" {
                    self.fill(rect(x + 12, y - 5, 2, 5), bg);
                }
                self.fill(rect(x, y - 1, 17, 10), fg);
                self.fill(rect(x + 7, y + 2, 3, 4), bg);
            }
            _ => {}
        }
        self.label(x + if icon { 24 } else { 0 }, y, s, &FONT_9X15_BOLD, fg);
        if let Some(action) = a {
            self.target(r, action);
        }
    }
    fn header(&mut self, title: &str, back: Action) {
        self.label(14, 23, "<", &FONT_10X20, self.c.title);
        self.target(rect(0, 0, 50, 47), back);
        self.label(52, 23, title, &FONT_10X20, self.c.ink);
        self.fill(rect(0, 47, 320, 1), self.c.track);
    }
    pub fn drive(&mut self, disk: Option<&str>, protected: bool, link: &str, battery: &str) {
        use Action::*;
        let c = self.c;
        self.label(11, 23, "Floppy Deck", &FONT_10X20, c.title);
        self.label(122, 23, link, &FONT_8X13_BOLD, c.ok);
        self.label(216, 23, battery, &FONT_8X13_BOLD, c.dim);
        for y in [16, 22, 28] {
            self.fill(rect(284, y, 21, 3), c.ink);
        }
        self.target(rect(268, 0, 52, 48), Menu);
        self.fill(rect(0, 47, 320, 1), c.track);
        // 3.5-inch shell, shutter, paper label and write-protect tab.
        self.fill(rect(14, 60, 51, 5), c.accent);
        self.fill(rect(14, 65, 56, 51), c.accent);
        self.fill(rect(25, 60, 31, 21), rgb(0xbdcbd5));
        self.fill(rect(43, 62, 8, 16), rgb(0x253241));
        self.fill(rect(24, 88, 36, 28), rgb(0xf5f8fd));
        for y in [93, 99, 105] {
            self.fill(rect(28, y, 27, 2), rgb(0x8496a4));
        }
        self.fill(rect(24, 111, 36, 5), c.title);
        self.fill(rect(17, 108, 4, 5), if protected { c.warn } else { c.bg });
        self.label(85, 76, disk.unwrap_or("No disk"), &FONT_10X20, c.ink);
        self.label(
            85,
            103,
            if disk.is_some() {
                "1.44M  2HD  80/2/18"
            } else {
                "Select an image"
            },
            &FONT_8X13_BOLD,
            c.dim,
        );
        self.label(
            290,
            88,
            if disk.is_some() { "i" } else { ">" },
            &FONT_10X20,
            c.title,
        );
        self.target(
            rect(0, 48, 320, 80),
            if disk.is_some() { Info } else { Files },
        );
        self.button(rect(6, 185, 99, 49), "Files", Some(Files), true);
        self.button(
            rect(111, 185, 98, 49),
            if protected { "RO" } else { "R/W" },
            disk.map(|_| Protect),
            false,
        );
        self.button(rect(215, 185, 99, 49), "Eject", disk.map(|_| Eject), false);
    }

    pub fn files(
        &mut self,
        path: &str,
        entries: &[&str],
        offset: usize,
        disk: Option<&str>,
        can_create: bool,
    ) {
        use Action::*;
        let c = self.c;
        self.header(path, Up);
        self.label(291, 23, "X", &FONT_9X15_BOLD, c.dim);
        self.target(rect(270, 0, 50, 47), Home);
        for (i, &name) in entries.iter().enumerate().skip(offset).take(3) {
            let y = 48 + 45 * (i - offset) as i32;
            let selected = Some(name) == disk;
            if selected {
                self.fill(rect(0, y, 320, 44), c.button);
            }
            self.label(
                12,
                y + 21,
                if selected { "*" } else { ">" },
                &FONT_10X20,
                c.title,
            );
            self.label(
                37,
                y + 21,
                name,
                &FONT_9X15_BOLD,
                if selected { c.title } else { c.ink },
            );
            self.fill(rect(0, y + 44, 320, 1), c.track);
            self.target(rect(0, y, 320, 45), Select(i));
        }
        self.button(
            rect(6, 187, 60, 47),
            "<",
            (offset > 0).then_some(Prev),
            false,
        );
        self.button(
            rect(73, 187, 60, 47),
            ">",
            (offset + 3 < entries.len()).then_some(Next),
            false,
        );
        self.button(
            rect(141, 187, 173, 47),
            "+ New",
            can_create.then_some(New),
            true,
        );
    }
    pub fn menu(&mut self, items: [(&str, Action); 6]) {
        self.header("Menu", Action::Home);
        for (i, (text, action)) in items.into_iter().enumerate() {
            self.button(
                rect(6 + (i % 2) as i32 * 157, 54 + (i / 2) as i32 * 62, 151, 56),
                text,
                Some(action),
                action == Action::Theme,
            );
        }
    }
    pub fn dialog(&mut self, title: &str, name: &str, detail: &str, ok: Option<&str>) {
        self.header(title, Action::Cancel);
        self.label(
            160 - name.len() as i32 * 5,
            93,
            name,
            &FONT_10X20,
            self.c.ink,
        );
        self.label(
            160 - detail.len() as i32 * 4,
            132,
            detail,
            &FONT_8X13_BOLD,
            self.c.dim,
        );
        if let Some(text) = ok {
            self.button(rect(6, 185, 150, 49), "Cancel", Some(Action::Cancel), false);
            self.button(rect(164, 185, 150, 49), text, Some(Action::Confirm), true);
        } else {
            self.button(rect(6, 185, 308, 49), "Back", Some(Action::Cancel), false);
        }
    }
}

pub fn meter(frame: &mut Frame, theme: Theme, track: u8, head: u8, sector: u8, mode: &str) {
    use core::fmt::Write;
    let c = theme.colors();
    frame.fill_solid(&rect(0, 128, 320, 52), c.bg).unwrap();
    let mut line = heapless::String::<24>::new();
    write!(line, "TRK {track:02}   H{head}   S{sector:02}").unwrap();
    let style = MonoTextStyle::new(&FONT_9X15_BOLD, c.ink);
    Text::new(&line, Point::new(14, 147), style)
        .draw(frame)
        .unwrap();
    Text::new(
        mode,
        Point::new(257, 147),
        MonoTextStyle::new(&FONT_9X15_BOLD, if mode == "WRITE" { c.warn } else { c.ok }),
    )
    .draw(frame)
    .unwrap();
    for i in 0..40 {
        frame
            .fill_solid(
                &rect(14 + i * 291 / 40, 159, 5, 10),
                if i * 2 <= track as i32 {
                    c.accent
                } else {
                    c.track
                },
            )
            .unwrap();
    }
}
