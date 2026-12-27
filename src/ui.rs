//! CoreS3 screen layout. Each draw also builds the touch targets for that view.
use embedded_graphics::{
    framebuffer::Framebuffer,
    pixelcolor::{
        Rgb565 as Color,
        raw::{BigEndian, RawU16},
    },
    prelude::*,
    primitives::{PrimitiveStyle, Rectangle, RoundedRectangle},
};
use heapless::Vec;

mod raster;
use raster::{BODY, Font, Icon, LARGE, SMALL};

macro_rules! icon {
    ($name:literal) => {
        Icon(include_bytes!(concat!("ui/assets/", $name, ".bin")))
    };
}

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
    Download,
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
    fn label(&mut self, x: i32, y: i32, s: &str, font: Font, color: Color) {
        font.draw(self.frame, Point::new(x, y), s, color, self.c.bg);
    }
    fn centered(&mut self, y: i32, s: &str, font: Font, color: Color) {
        self.label(160 - font.width(s) / 2, y, s, font, color);
    }
    fn target(&mut self, r: Rectangle, a: Action) {
        self.targets.0.push((r, a)).expect("too many touch targets");
    }
    fn button(&mut self, r: Rectangle, s: &str, icon: Icon, a: Option<Action>, primary: bool) {
        let c = self.c;
        let bg = if primary && a.is_some() {
            c.accent
        } else {
            c.button
        };
        let fg = if primary && a.is_some() {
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
        let gap = if s.is_empty() { 0 } else { 6 };
        let x = mid.x - (BODY.width(s) + 24 + gap) / 2;
        icon.draw(self.frame, Point::new(x + 12, mid.y), fg, bg);
        BODY.draw(self.frame, Point::new(x + 24 + gap, mid.y), s, fg, bg);
        if let Some(action) = a {
            self.target(r, action);
        }
    }
    fn header(&mut self, title: &str, back: Action) {
        icon!("chevron-left").draw(self.frame, Point::new(24, 23), self.c.title, self.c.bg);
        self.target(rect(0, 0, 50, 47), back);
        self.label(52, 23, title, LARGE, self.c.ink);
        self.fill(rect(0, 47, 320, 1), self.c.track);
    }
    pub fn drive(
        &mut self,
        disk: Option<&crate::storage::image::MountedImage>,
        protected: bool,
        link: &str,
        battery: &str,
    ) {
        use Action::*;
        let c = self.c;
        self.label(14, 23, "Floppy Deck", SMALL, c.title);
        self.label(151 - SMALL.width(link) / 2, 23, link, SMALL, c.ok);
        self.label(235 - SMALL.width(battery) / 2, 23, battery, SMALL, c.dim);
        icon!("menu-2").draw(self.frame, Point::new(294, 23), c.ink, c.bg);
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
        self.label(
            85,
            76,
            &LARGE.fit(disk.map_or("No disk", |d| d.name.as_str()), 190),
            LARGE,
            c.ink,
        );
        self.label(
            85,
            103,
            if disk.is_some_and(|d| d.is_boot_sector()) {
                "BOOT  512 B  1.44M"
            } else if disk.is_some() {
                "1.44M  2HD  80/2/18"
            } else {
                "Select an image"
            },
            SMALL,
            c.dim,
        );
        let detail = if disk.is_some() {
            icon!("info-circle")
        } else {
            icon!("chevron-right")
        };
        detail.draw(self.frame, Point::new(294, 88), c.title, c.bg);
        self.target(
            rect(0, 48, 320, 80),
            if disk.is_some() { Info } else { Files },
        );
        self.button(
            rect(6, 185, 99, 49),
            "Files",
            icon!("folder"),
            Some(Files),
            true,
        );
        self.button(
            rect(111, 185, 98, 49),
            if protected { "RO" } else { "R/W" },
            if protected {
                icon!("lock")
            } else {
                icon!("lock-open")
            },
            disk.filter(|d| !d.is_boot_sector()).map(|_| Protect),
            false,
        );
        self.button(
            rect(215, 185, 99, 49),
            "Eject",
            icon!("player-eject"),
            disk.map(|_| Eject),
            false,
        );
    }

    pub fn files(
        &mut self,
        path: &str,
        entries: &[crate::storage::browser::Entry],
        offset: usize,
        disk: Option<crate::storage::image::EntryId>,
        can_create: bool,
    ) {
        use Action::*;
        let c = self.c;
        self.header(&LARGE.fit(path, 210), Up);
        icon!("x").draw(self.frame, Point::new(294, 23), c.dim, c.bg);
        self.target(rect(270, 0, 50, 47), Home);
        for (i, entry) in entries.iter().enumerate().skip(offset).take(3) {
            let y = 48 + 45 * (i - offset) as i32;
            let selected = Some(entry.id) == disk;
            let marker = match entry.kind {
                crate::storage::browser::EntryKind::Dir => icon!("folder"),
                crate::storage::browser::EntryKind::Parent => icon!("arrow-back-up"),
                _ if selected => icon!("check"),
                _ if !entry.is_mountable() => icon!("alert-triangle"),
                _ => icon!("device-floppy"),
            };
            let bg = if selected { c.button } else { c.bg };
            if selected {
                self.fill(rect(0, y, 320, 44), bg);
            }
            marker.draw(self.frame, Point::new(23, y + 21), c.title, bg);
            BODY.draw(
                self.frame,
                Point::new(44, y + 21),
                &BODY.fit(&entry.name, 266),
                if selected { c.title } else { c.ink },
                bg,
            );
            self.fill(rect(0, y + 44, 320, 1), c.track);
            self.target(rect(0, y, 320, 45), Select(i));
        }
        self.button(
            rect(6, 187, 60, 47),
            "",
            icon!("chevron-left"),
            (offset > 0).then_some(Prev),
            false,
        );
        self.button(
            rect(73, 187, 60, 47),
            "",
            icon!("chevron-right"),
            (offset + 3 < entries.len()).then_some(Next),
            false,
        );
        self.button(
            rect(141, 187, 173, 47),
            "New",
            icon!("plus"),
            can_create.then_some(New),
            true,
        );
    }
    pub fn notice(&mut self, text: &str) {
        self.label(14, 149, text, BODY, self.c.title);
    }
    /// The ROM loader cannot update the display. Leave a static, non-interactive screen.
    pub fn download_mode(&mut self) {
        let c = self.c;
        self.centered(28, "Floppy Deck", SMALL, c.dim);
        raster::download(self.frame, c.accent, c.bg);
        self.centered(140, "DOWNLOAD MODE", LARGE, c.title);
        self.centered(174, "Flash firmware from PC", BODY, c.ink);
        self.centered(212, "Keep USB connected", SMALL, c.dim);
    }
    pub fn loading(&mut self, name: &str) {
        let c = self.c;
        icon!("device-floppy").draw(self.frame, Point::new(160, 42), c.title, c.bg);
        self.centered(82, "Loading disk...", LARGE, c.ink);
        self.centered(116, &BODY.fit(name, 288), BODY, c.title);
        self.centered(208, "Keep SD card inserted", SMALL, c.dim);
    }
    pub fn loading_bar(frame: &mut Frame, theme: Theme, percent: u32) {
        use core::fmt::Write;
        let c = theme.colors();
        let mut text = heapless::String::<4>::new();
        let _ = write!(text, "{percent}%");
        frame.fill_solid(&rect(24, 144, 272, 40), c.bg).unwrap();
        frame.fill_solid(&rect(24, 144, 272, 8), c.track).unwrap();
        frame
            .fill_solid(&rect(24, 144, 272 * percent / 100, 8), c.accent)
            .unwrap();
        SMALL.draw(
            frame,
            Point::new(160 - SMALL.width(&text) / 2, 171),
            &text,
            c.ink,
            c.bg,
        );
    }
    pub fn progress(&mut self, name: &str, percent: u32) {
        self.label(16, 60, "Creating FAT12 disk", LARGE, self.c.ink);
        self.label(16, 100, &BODY.fit(name, 288), BODY, self.c.title);
        self.fill(rect(16, 148, 288, 12), self.c.track);
        self.fill(rect(16, 148, 288 * percent / 100, 12), self.c.accent);
    }
    pub fn menu(&mut self, items: [(&str, Action); 6]) {
        self.header("Menu", Action::Home);
        for (i, (text, action)) in items.into_iter().enumerate() {
            self.button(
                rect(6 + (i % 2) as i32 * 157, 54 + (i / 2) as i32 * 62, 151, 56),
                text,
                match action {
                    Action::Theme if self.c.bg == Color::WHITE => icon!("moon"),
                    Action::Theme => icon!("sun"),
                    Action::Speed => icon!("gauge"),
                    Action::Sound if matches!(text, "Sound: Off" | "Sound: N/A") => {
                        icon!("volume-off")
                    }
                    Action::Sound => icon!("volume"),
                    Action::Download => icon!("download"),
                    Action::Reader => icon!("device-sd-card"),
                    _ => icon!("device-floppy"),
                },
                Some(action),
                action == Action::Theme,
            );
        }
    }
    pub fn wait_for_usb(&mut self, title: &str) {
        self.header(title, Action::Cancel);
        self.centered(108, "Waiting for USB transfer", LARGE, self.c.ink);
        self.button(
            rect(6, 185, 308, 49),
            "Cancel",
            icon!("x"),
            Some(Action::Cancel),
            false,
        );
    }
    pub fn dialog(&mut self, title: &str, name: &str, detail: &str, ok: Option<&str>) {
        self.header(title, Action::Cancel);
        let font = if LARGE.width(name) <= 296 {
            LARGE
        } else {
            BODY
        };
        self.centered(93, &font.fit(name, 296), font, self.c.ink);
        self.centered(132, &SMALL.fit(detail, 300), SMALL, self.c.dim);
        if let Some(text) = ok {
            self.button(
                rect(6, 185, 150, 49),
                "Cancel",
                icon!("x"),
                Some(Action::Cancel),
                false,
            );
            self.button(
                rect(164, 185, 150, 49),
                text,
                icon!("check"),
                Some(Action::Confirm),
                true,
            );
        } else {
            self.button(
                rect(6, 185, 308, 49),
                "Back",
                icon!("chevron-left"),
                Some(Action::Cancel),
                false,
            );
        }
    }
}

pub fn meter(frame: &mut Frame, theme: Theme, track: u8, head: u8, sector: u8, mode: &str) {
    use core::fmt::Write;
    let c = theme.colors();
    frame.fill_solid(&rect(0, 128, 320, 52), c.bg).unwrap();
    let mut line = heapless::String::<24>::new();
    write!(line, "TRK {track:02}   H{head}   S{sector:02}").unwrap();
    BODY.draw(frame, Point::new(14, 142), &line, c.ink, c.bg);
    BODY.draw(
        frame,
        Point::new(306 - BODY.width(mode), 142),
        mode,
        if mode == "WRITE" { c.warn } else { c.ok },
        c.bg,
    );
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
