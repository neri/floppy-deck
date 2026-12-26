//! All simulated data lives here. No USB, SD, or configuration writes.
use floppy_deck::ui::{Action, Frame, Targets, Theme, View, meter};
const ROOT: &[&str] = &[
    "[TOOLS]",
    "DOS622.IMG",
    "WIN311.IMA",
    "BOOT.IMG",
    "DATA.IMG",
    "SETUP.IMG",
    "NEW001.IMG",
    "NEW002.IMG",
    "NEW003.IMG",
];
const TOOLS: &[&str] = &[
    "CHECK.IMG",
    "RESCUE.IMA",
    "TEST.IMG",
    "NEW101.IMG",
    "NEW102.IMG",
    "NEW103.IMG",
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Drive,
    Files,
    Menu,
    Info,
    New,
    Insert(&'static str),
    Eject,
    Reader,
    Sharing,
}

pub struct Mock {
    page: Page,
    disk: Option<&'static str>,
    protected: bool,
    theme: Theme,
    folder: usize,
    created: [usize; 2],
    offset: usize,
    volume: usize,
    real: bool,
    running: bool,
    step: u32,
}
impl Default for Mock {
    fn default() -> Self {
        Self {
            page: Page::Drive,
            disk: Some(ROOT[1]),
            protected: false,
            theme: Theme::Sky,
            folder: 0,
            created: [0; 2],
            offset: 0,
            volume: 2,
            real: true,
            running: true,
            step: 42,
        }
    }
}
impl Mock {
    fn names(&self) -> &'static [&'static str] {
        if self.folder == 0 { ROOT } else { TOOLS }
    }
    fn count(&self) -> usize {
        self.names().len() - 3 + self.created[self.folder]
    }
    pub fn interval(&self) -> u64 {
        if self.real { 350 } else { 100 }
    }
    pub fn act(&mut self, a: Action) {
        use Action::*;
        self.page = match a {
            Home => Page::Drive,
            Menu => Page::Menu,
            Files => Page::Files,
            Up if self.folder == 1 => {
                self.folder = 0;
                self.offset = 0;
                Page::Files
            }
            Up => Page::Drive,
            Info => Page::Info,
            Protect => {
                self.protected = !self.protected;
                Page::Drive
            }
            Eject => Page::Eject,
            New => Page::New,
            Select(0) if self.folder == 0 => {
                self.folder = 1;
                self.offset = 0;
                Page::Files
            }
            Select(i) => Page::Insert(self.names()[i]),
            Prev => {
                self.offset -= 3;
                Page::Files
            }
            Next => {
                self.offset += 3;
                Page::Files
            }
            Theme => {
                self.theme = match self.theme {
                    self::Theme::Sky => self::Theme::Orange,
                    self::Theme::Orange => self::Theme::Sky,
                };
                Page::Drive
            }
            Sound => {
                self.volume = (self.volume + 1) % 4;
                Page::Menu
            }
            Speed => {
                self.real = !self.real;
                Page::Menu
            }
            Access => {
                self.running = !self.running;
                Page::Drive
            }
            Reader => Page::Reader,
            Cancel => match self.page {
                Page::New | Page::Insert(_) => Page::Files,
                Page::Reader => Page::Menu,
                _ => Page::Drive,
            },
            Confirm => match self.page {
                Page::Insert(name) => {
                    self.disk = Some(name);
                    self.protected = false;
                    self.step = 0;
                    Page::Drive
                }
                Page::Eject => {
                    self.disk = None;
                    self.protected = false;
                    Page::Drive
                }
                Page::New => {
                    self.created[self.folder] += 1;
                    self.offset = (self.count() - 1) / 3 * 3;
                    Page::Files
                }
                Page::Reader => Page::Sharing,
                _ => Page::Drive,
            },
        }
    }
    pub fn draw(&self, frame: &mut Frame, targets: &mut Targets) {
        let mut v = View::new(frame, targets, self.theme);
        match self.page {
            Page::Drive => {
                v.drive(self.disk, self.protected, "USB MOCK", "87%");
                if self.disk.is_some() {
                    self.draw_access(frame);
                }
            }
            Page::Files => v.files(
                if self.folder == 0 {
                    "/FLOPPY"
                } else {
                    "/FLOPPY/TOOLS"
                },
                &self.names()[..self.count()],
                self.offset,
                self.disk,
                self.created[self.folder] < 3,
            ),
            Page::Menu => v.menu([
                (
                    if self.theme == Theme::Sky {
                        "Theme: Dark"
                    } else {
                        "Theme: Light"
                    },
                    Action::Theme,
                ),
                (
                    if self.running {
                        "Pause access"
                    } else {
                        "Run access"
                    },
                    Action::Access,
                ),
                (
                    ["Sound: Off", "Sound: 1", "Sound: 2", "Sound: 3"][self.volume],
                    Action::Sound,
                ),
                (
                    if self.real {
                        "Speed: Real"
                    } else {
                        "Speed: Fast"
                    },
                    Action::Speed,
                ),
                ("SD reader", Action::Reader),
                ("Drive", Action::Home),
            ]),
            Page::Info => v.dialog(
                "Boot sector",
                self.disk.unwrap_or("No disk"),
                "FAT12  512 B/sector  2880 sectors",
                None,
            ),
            Page::New => v.dialog(
                "New image",
                self.names()[self.count()],
                "Blank 1.44 MB / FAT12 (mock)",
                Some("Create"),
            ),
            Page::Insert(name) => v.dialog(
                "Insert disk",
                name,
                if self.disk.is_some() {
                    "Replace current disk?"
                } else {
                    "1.44 MB  2HD"
                },
                Some("Insert"),
            ),
            Page::Eject => v.dialog(
                "Eject disk",
                self.disk.unwrap_or("No disk"),
                "Eject this disk?",
                Some("Eject"),
            ),
            Page::Reader => v.dialog(
                "SD reader",
                "Switch to SD reader?",
                "Simulation only",
                Some("Switch"),
            ),
            Page::Sharing => v.dialog(
                "SD reader",
                "SD reader (mock)",
                "No data is transferred",
                None,
            ),
        }
    }
    fn draw_access(&self, frame: &mut Frame) {
        let n = self.step;
        let track = 79 - (n % 158).abs_diff(79);
        let mode = if !self.running {
            "IDLE"
        } else if !self.protected && n % 16 >= 13 {
            "WRITE"
        } else {
            "READ"
        };
        meter(
            frame,
            self.theme,
            track as u8,
            (n % 2) as u8,
            (n % 18 + 1) as u8,
            mode,
        );
    }
    pub fn advance(&mut self, frame: &mut Frame) -> bool {
        if self.page != Page::Drive || self.disk.is_none() || !self.running {
            return false;
        }
        self.step = self.step.wrapping_add(1);
        self.draw_access(frame);
        true
    }
}
