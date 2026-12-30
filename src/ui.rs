//! CoreS3 screen layout. Each draw also builds the touch targets for that view.
use crate::{config::DriveMode, storage::image::RamMode};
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
use crate::storage::{geometry, ramdisk::{BLANKS, Blank}};

const PURPLE: Color = rgb(0x6936c4);

mod raster;
use raster::{BODY, Font, Icon, LARGE, SMALL};

macro_rules! icon {
    ($name:literal) => {
        Icon(include_bytes!(concat!("ui/assets/", $name, ".bin")))
    };
}

mod scroll;
pub use scroll::{FileScroll, FileTouch};
use scroll::{ROW_HEIGHT, VIEW_HEIGHT, VISIBLE_ROWS};
pub const LIST_TOP: i32 = 48;
const LIST_BOTTOM: i32 = LIST_TOP + VIEW_HEIGHT;

fn list_rect() -> Rectangle {
    rect(0, LIST_TOP, 320, (LIST_BOTTOM - LIST_TOP) as u32)
}

pub type Frame = Framebuffer<Color, RawU16, BigEndian, 320, 240, 153600>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Home,
    Files,
    Menu,
    System,
    Defaults,
    SetDefault(DriveMode),
    Info,
    Protect,
    EnterRam,
    LeaveRam,
    Eject,
    Confirm,
    Cancel,
    Drag(i32),
    Settle(i32),
    Select(usize),
    New,
    ChooseFormat(&'static Blank),
    Theme,
    Speed,
    AutoOff,
    Sound,
    Reader,
    Download,
    Up,
}

#[derive(Default)]
pub struct Targets {
    buttons: Vec<(Rectangle, Action), 10>,
    pub scrolling: bool,
}
impl Targets {
    pub fn file_touch(&self, x: u16, y: u16, now: u64) -> Option<FileTouch> {
        let tap = self.hit(x, y)?;
        matches!(tap, Action::Select(_)).then(|| {
            FileTouch::new(x, y, (!self.scrolling).then_some(tap), now)
        })
    }

    pub fn hit(&self, x: u16, y: u16) -> Option<Action> {
        self.buttons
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
    ram: RamMode,
}
fn rect(x: i32, y: i32, w: u32, h: u32) -> Rectangle {
    Rectangle::new(Point::new(x, y), Size::new(w, h))
}
impl<'a> View<'a> {
    pub fn new(frame: &'a mut Frame, targets: &'a mut Targets, theme: Theme) -> Self {
        *targets = Targets::default();
        let c = theme.colors();
        frame.clear(c.bg).unwrap();
        Self {
            frame,
            targets,
            c,
            ram: RamMode::Off,
        }
    }
    pub fn with_ram(mut self, ram: RamMode) -> Self {
        self.ram = ram;
        self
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
        self.targets.buttons.push((r, a)).expect("too many touch targets");
    }
    fn button(&mut self, r: Rectangle, s: &str, icon: Icon, a: Option<Action>, primary: bool) {
        let c = self.c;
        let bg = if a == Some(Action::LeaveRam) {
            PURPLE
        } else if primary && a.is_some() {
            c.accent
        } else {
            c.button
        };
        let fg = if a == Some(Action::LeaveRam) {
            Color::WHITE
        } else if primary && a.is_some() {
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
    fn header_colors(&mut self) -> Colors {
        if self.ram == RamMode::Off {
            return self.c;
        }
        self.fill(rect(0, 0, 320, 48), PURPLE);
        Colors {
            bg: PURPLE,
            ink: Color::WHITE,
            title: Color::WHITE,
            dim: Color::WHITE,
            track: PURPLE,
            ..self.c
        }
    }
    fn header(&mut self, title: &str, back: Action) -> Colors {
        let c = self.header_colors();
        icon!("chevron-left").draw(self.frame, Point::new(24, 23), c.title, c.bg);
        self.target(rect(0, 0, 50, 47), back);
        LARGE.draw(self.frame, Point::new(52, 23), title, c.ink, c.bg);
        self.fill(rect(0, 47, 320, 1), c.track);
        c
    }
    fn usb_status(&mut self, connected: bool) {
        let (symbol, fg, bg) = if connected {
            (icon!("check"), rgb(0x006044), rgb(0xd4f8e8))
        } else {
            (icon!("x"), rgb(0x404e60), rgb(0xe5eaf0))
        };
        RoundedRectangle::with_equal_corners(rect(131, 8, 56, 31), Size::new(8, 8))
            .into_styled(PrimitiveStyle::with_fill(bg))
            .draw(self.frame)
            .unwrap();
        icon!("usb").draw(self.frame, Point::new(147, 23), fg, bg);
        symbol.draw(self.frame, Point::new(170, 23), fg, bg);
    }
    pub fn drive(
        &mut self,
        disk: Option<&crate::storage::image::MountedImage>,
        protected: bool,
        usb_connected: bool,
        battery: &str,
    ) {
        use Action::*;
        let ram = self.ram != RamMode::Off;
        let h = self.header_colors();
        if ram {
            icon!("alert-triangle").draw(self.frame, Point::new(17, 23), h.ink, h.bg);
        }
        SMALL.draw(
            self.frame,
            Point::new(if ram { 33 } else { 14 }, 23),
            if ram { "RAM ONLY" } else { "Floppy Deck" },
            h.title,
            h.bg,
        );
        self.usb_status(usb_connected);
        SMALL.draw(
            self.frame,
            Point::new(233 - SMALL.width(battery) / 2, 23),
            battery,
            h.dim,
            h.bg,
        );
        icon!("menu-2").draw(self.frame, Point::new(294, 23), h.ink, h.bg);
        self.target(rect(268, 0, 52, 48), Menu);
        self.fill(rect(0, 47, 320, 1), h.track);
        let mut c = self.c;
        if ram {
            c.accent = rgb(0x965afa);
            c.title = if c.bg == Color::WHITE {
                PURPLE
            } else {
                rgb(0xc5a5ff)
            };
        }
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
        let dirty = self.ram == RamMode::Dirty;
        let name = LARGE.fit(
            disk.map_or("No disk", |d| d.name.as_str()),
            if dirty { 172 } else { 190 },
        );
        self.label(85, 76, &name, LARGE, c.ink);
        if dirty {
            self.label(89 + LARGE.width(&name), 76, "*", LARGE, c.title);
        }
        let mut detail = heapless::String::<32>::new();
        if let Some(d) = disk {
            use core::fmt::Write;
            let g = d.geometry;
            if let Some(f) = geometry::detect(g.total_bytes()) {
                let _ = write!(detail, "{}  {}  {}/{}/{}", f.label, f.kind, g.cylinders, g.heads, g.sectors_per_track);
            }
        }
        self.label(
            85,
            103,
            if ram && disk.is_none() {
                "RAM mode stays on"
            } else if ram && protected {
                if disk.is_some_and(|d| d.is_boot_sector()) {
                    "BOOT  512 B  Read only"
                } else {
                    "Read only"
                }
            } else if ram {
                "Changes are temporary"
            } else if disk.is_some_and(|d| d.is_boot_sector()) {
                "BOOT  512 B  1.44M"
            } else if disk.is_some() {
                detail.as_str()
            } else {
                "Select an image"
            },
            SMALL,
            if ram { c.title } else { c.dim },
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
            if ram {
                "RAM"
            } else if protected {
                "RO"
            } else {
                "R/W"
            },
            if ram {
                icon!("alert-triangle")
            } else if protected {
                icon!("lock")
            } else {
                icon!("lock-open")
            },
            if ram {
                Some(LeaveRam)
            } else {
                disk.filter(|d| !d.is_boot_sector()).map(|_| Protect)
            },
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
        scroll: &FileScroll,
        disk: Option<crate::storage::image::EntryId>,
        can_create: bool,
    ) {
        use Action::*;
        let c = self.c;
        let h = self.header(&LARGE.fit(path, if can_create { 162 } else { 210 }), Up);
        if can_create {
            icon!("plus").draw(self.frame, Point::new(244, 23), h.title, h.bg);
            self.target(rect(220, 0, 50, 47), New);
        }
        icon!("x").draw(self.frame, Point::new(294, 23), h.dim, h.bg);
        self.target(rect(270, 0, 50, 47), Home);
        self.targets.scrolling = scroll.moving();
        let offset = (scroll.pixels / ROW_HEIGHT) as usize;
        let shift = scroll.pixels % ROW_HEIGHT;
        let list = list_rect();
        for (i, entry) in entries.iter().enumerate().skip(offset).take(VISIBLE_ROWS + 1) {
            let y = LIST_TOP + ROW_HEIGHT * (i - offset) as i32 - shift;
            let row = rect(0, y, 320, ROW_HEIGHT as u32).intersection(&list);
            if row.size.height == 0 {
                break;
            }
            let selected = Some(entry.id) == disk;
            let marker = match entry.kind {
                crate::storage::browser::EntryKind::Dir => icon!("folder"),
                crate::storage::browser::EntryKind::Parent => icon!("arrow-back-up"),
                _ if selected => icon!("check"),
                _ => icon!("device-floppy"),
            };
            let bg = if selected { c.button } else { c.bg };
            if selected {
                self.fill(row, bg);
            }
            let mut clipped = self.frame.clipped(&list);
            marker.draw(&mut clipped, Point::new(23, y + ROW_HEIGHT / 2 - 1), c.title, bg);
            BODY.draw(
                &mut clipped,
                Point::new(44, y + ROW_HEIGHT / 2 - 1),
                &BODY.fit(&entry.name, 262),
                if selected { c.title } else { c.ink },
                bg,
            );
            if y + ROW_HEIGHT <= LIST_BOTTOM {
                self.fill(rect(0, y + ROW_HEIGHT - 1, 320, 1), c.track);
            }
            self.target(row, Select(i));
        }
        let limit = FileScroll::limit(entries.len());
        if limit > 0 {
            let height = (VIEW_HEIGHT * VIEW_HEIGHT / (VIEW_HEIGHT + limit)).max(14);
            let y = LIST_TOP + (VIEW_HEIGHT - height) * scroll.pixels / limit;
            self.fill(rect(314, y, 4, height as u32), c.title);
        }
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
    fn menu_tabs(&mut self, active: Action) {
        let c = self.header("", Action::Home);
        for (x, label, action) in [(50, "Drive", Action::Menu), (185, "System", Action::System)] {
            let selected = action == active;
            let fg = if selected { c.title } else { c.dim };
            LARGE.draw(self.frame, Point::new(x + (135 - LARGE.width(label)) / 2, 23), label, fg, c.bg);
            if selected {
                self.fill(rect(x + 6, 43, 123, 4), fg);
            } else {
                self.target(rect(x, 0, 135, 48), action);
            }
        }
    }

    fn setting(&mut self, r: Rectangle, icon: Icon, name: &str, value: &str, action: Action) {
        let c = self.c;
        RoundedRectangle::with_equal_corners(r, Size::new(6, 6))
            .into_styled(PrimitiveStyle::with_fill(c.button))
            .draw(self.frame)
            .unwrap();
        let mid = r.center();
        let x = mid.x - (BODY.width(name) + 30) / 2;
        icon.draw(self.frame, Point::new(x + 12, mid.y - 12), c.dim, c.button);
        BODY.draw(self.frame, Point::new(x + 30, mid.y - 12), name, c.dim, c.button);
        LARGE.draw(self.frame, Point::new(mid.x - LARGE.width(value) / 2, mid.y + 13), value, c.title, c.button);
        self.target(r, action);
    }

    pub fn drive_menu(&mut self, mode: DriveMode, real: bool, volume: Option<u8>) {
        self.menu_tabs(Action::Menu);
        let mode = match mode {
            DriveMode::Ram => "RAM",
            DriveMode::ReadOnly => "RO",
            DriveMode::ReadWrite => "R/W",
        };
        self.setting(rect(6, 54, 151, 58), icon!("device-floppy"), "Default", mode, Action::Defaults);
        let speed = if real { "Real" } else { "Fast" };
        self.setting(rect(163, 54, 151, 58), icon!("gauge"), "Speed", speed, Action::Speed);
        let sound = volume.map_or("N/A", |v| ["Off", "1", "2", "3"][v as usize]);
        let icon = if volume.unwrap_or(0) == 0 { icon!("volume-off") } else { icon!("volume") };
        self.setting(rect(6, 118, 308, 58), icon, "Sound", sound, Action::Sound);
        self.button(rect(6, 182, 308, 52), "SD reader", icon!("device-sd-card"), Some(Action::Reader), false);
    }

    pub fn system_menu(&mut self, theme: Theme, timeout: &str) {
        self.menu_tabs(Action::System);
        let (icon, name) = match theme {
            Theme::Sky => (icon!("sun"), "Light"),
            Theme::Orange => (icon!("moon"), "Dark"),
        };
        self.setting(rect(6, 54, 151, 122), icon, "Theme", name, Action::Theme);
        self.setting(rect(163, 54, 151, 122), icon!("usb"), "Auto off", timeout, Action::AutoOff);
        self.button(rect(6, 182, 308, 52), "Download", icon!("download"), Some(Action::Download), false);
    }

    pub fn formats(&mut self) {
        self.header("New FAT12 image", Action::Files);
        for (i, blank) in BLANKS.iter().enumerate() {
            let y = 48 + i as i32 * 60;
            let f = blank.format;
            let detail = heapless::format!(32; "{}   {} B/sector", f.kind, f.geometry.bytes_per_sector).unwrap();
            self.label(24, y + 30, f.label, LARGE, self.c.title);
            self.label(115, y + 30, &detail, BODY, self.c.ink);
            self.fill(rect(0, y + 59, 320, 1), self.c.track);
            self.target(rect(0, y, 320, 60), Action::ChooseFormat(blank));
        }
    }
    pub fn defaults(&mut self, current: DriveMode) {
        use DriveMode::*;
        self.header("Default mode", Action::Menu);
        let c = self.c;
        let rows = [
            (Ram, "RAM", "Temporary changes"),
            (ReadOnly, "RO", "Read only"),
            (ReadWrite, "R/W", "Save changes to SD"),
        ];
        for (i, (mode, label, detail)) in rows.into_iter().enumerate() {
            let y = 48 + i as i32 * 52;
            let row = rect(0, y, 320, 51);
            let selected = mode == current;
            let bg = if selected { c.button } else { c.bg };
            let fg = if selected { c.title } else { c.ink };
            if selected {
                self.fill(row, bg);
                icon!("check").draw(self.frame, Point::new(24, y + 25), fg, bg);
            }
            LARGE.draw(self.frame, Point::new(49, y + 25), label, fg, bg);
            BODY.draw(self.frame, Point::new(119, y + 25), detail, c.ink, bg);
            self.fill(rect(0, y + 51, 320, 1), c.track);
            self.target(row, Action::SetDefault(mode));
        }
        self.centered(221, "Applies now and after restart", SMALL, c.dim);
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
