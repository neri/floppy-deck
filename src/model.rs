//! Touch UI and USB tasks run cooperatively. Do not hold any SD borrow over an await.
use core::{cell::RefCell, fmt::Write};
use embassy_time::Instant;
use embedded_sdmmc::RawFile;
use floppy_deck::{
    board::{
        cores3::{display::Card, sd},
        system,
    },
    config::{self, Config, Defaults, DriveMode, ImagePath},
    sound::{self, Event},
    storage::{
        Disk, bootsector,
        browser::{Browser, EntryKind, MAX_ENTRIES},
        image::{ImageDisk, MountError, RamMode},
        ramdisk::Blank,
    },
    ui::{Action, FileScroll, Frame, LIST_TOP, Targets, Theme, View, meter},
    usb::{self, UsbIdentity, command::LinkState},
};
use heapless::String;

pub type SharedSd = RefCell<Browser<Card>>;
pub type Image = ImageDisk<SharedSd>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Operation {
    Insert(usize),
    New(&'static Blank),
    Protect,
    EnterRam,
    LeaveRam,
    SetDefault { mode: DriveMode, discard: bool },
    Download,
    Eject,
    Reader,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Drive,
    Files,
    Menu,
    Defaults,
    Formats,
    Info,
    Confirm(Operation),
    Waiting(Operation),
    Loading(usize),
    Flashing,
    Error(&'static str),
}

struct Creation {
    file: RawFile,
    blank: &'static Blank,
    lba: u32,
}

pub struct Drive {
    sd: &'static SharedSd,
    image: &'static RefCell<Image>,
    pub config: Config,
    cid: Option<sd::Cid>,
    page: Page,
    theme: Theme,
    scroll: FileScroll,
    shown_scroll: Option<i32>,
    name: String<12>,
    creating: Option<Creation>,
    shown_percent: Option<u32>,
    chunk: [u8; 4096],
    info: String<38>,
    pub usb_connected: bool,
    last_frame: Option<u16>,
    last_sof: Option<Instant>,
    last_poll: Instant,
    last_access: Instant,
    last_meter: Instant,
    lba: u32,
    mode: &'static str,
    pub redraw: bool,
    meter_dirty: bool,
    shown_ram: RamMode,
    pub battery: Option<u8>,
    pub audio: bool,
}
fn defaults() -> Config {
    let id = UsbIdentity::DEFAULT;
    Config::new(&Defaults {
        usb_mode: "ufi-cbi",
        usb_vid: id.vid,
        usb_pid: id.pid,
        usb_manufacturer: id.manufacturer,
        usb_product: id.product,
    })
}

impl Drive {
    pub fn new(sd: &'static SharedSd, image: &'static RefCell<Image>) -> Self {
        let now = Instant::now();
        Self {
            sd,
            image,
            config: defaults(),
            cid: None,
            page: Page::Drive,
            theme: Theme::Sky,
            scroll: FileScroll::default(),
            shown_scroll: None,
            name: String::new(),
            creating: None,
            shown_percent: None,
            chunk: [0; 4096],
            info: String::new(),
            usb_connected: false,
            last_frame: None,
            last_sof: None,
            last_poll: now,
            last_access: now,
            last_meter: now,
            lba: 0,
            mode: "IDLE",
            redraw: true,
            meter_dirty: false,
            shown_ram: RamMode::Off,
            battery: None,
            audio: false,
        }
    }
    fn present(&self) -> bool {
        self.cid.is_some() && self.sd.borrow().device(|d| sd::read_cid(d)) == self.cid
    }
    pub fn mount_card(&mut self) {
        debug_assert!(self.image.borrow().mounted().is_none());
        let mut sd = self.sd.borrow_mut();
        sd.reset();
        self.redraw = true;
        self.scroll = FileScroll::default();
        self.cid = None;
        if sd.device(|card| sd::initialize(card)).is_none() {
            return;
        }
        let Some(cid) = sd.device(|card| sd::read_cid(card)) else {
            return;
        };
        self.config = defaults();
        let mut text = [0; config::MAX_LEN];
        if let Ok(n) = sd.read_root_file(config::FILE_NAME, &mut text) {
            if n == text.len() {
                self.page = Page::Error("Config too large");
                return;
            }
            self.config.apply(&text[..n]);
        }
        if sd.go_to(&self.config.image_dir).is_err() {
            self.page = Page::Error("Need MBR FAT16 / FAT32");
            return;
        }
        self.cid = Some(cid);
        // Mount reads physical blocks via this same RefCell. Release the
        // directory borrow before ImageDisk walks the FAT chain.
        drop(sd);
        let mut disk = self.image.borrow_mut();
        disk.apply_switches(self.config.ram_mode, self.config.write_protect);
        sound::set_volume(self.config.volume);
        sound::set_speed_emulation(self.config.speed_emulation);
        if self.config.auto_mount && !self.config.last_image.is_empty() {
            let selection = self.sd.borrow_mut().find_image(&self.config.last_image);
            if let Ok(Some(sel)) = selection
                && disk.mount(&sel.entry, sel.entry.id).is_ok()
            {
                sound::post(Event::Insert);
            } else {
                self.page = Page::Error("Last image unavailable");
            }
        }
        log::info!(
            "SD ready: {} entries, inserted={}",
            self.sd.borrow().entries().len(),
            disk.mounted().is_some()
        );
    }
    fn save(&self) -> Result<(), &'static str> {
        if self.cid.is_none() {
            return Ok(());
        }
        if !self.present() {
            return Err("Card changed");
        }
        let mut text = String::new();
        self.config.write_to(&mut text);
        self.sd
            .borrow_mut()
            .write_root_file(config::FILE_NAME, text.as_bytes())
            .map_err(|_| "Settings not saved")
    }
    fn reset_access(&mut self) {
        usb::ACTIVITY.reset();
        self.lba = 0;
        self.mode = "IDLE";
        self.redraw = true;
    }
    fn eject(&mut self) {
        self.image.borrow_mut().eject();
        self.reset_access();
        sound::post(Event::Eject);
        self.config.last_image.clear();
        self.page = Page::Drive;
    }
    fn unavailable(&mut self) {
        self.eject();
        self.cid = None;
        self.page = Page::Error("Check SD, retry Files");
    }
    fn insert(&mut self, i: usize) -> Result<(), &'static str> {
        let mut path = ImagePath::new();
        let selected = {
            let mut sd = self.sd.borrow_mut();
            let sel = sd.select_image(sd.entries()[i].clone());
            sd.image_path(&sel, &mut path)
                .map_err(|_| "Image not found")?;
            sel.entry
        };
        self.image
            .borrow_mut()
            .mount(&selected, selected.id)
            .map_err(|err| match err {
                MountError::InvalidSignature => "Missing 55 AA signature",
                _ => "Cannot mount image",
            })?;
        self.config.last_image = path;
        self.reset_access();
        sound::post(Event::Insert);
        self.page = Page::Drive;
        self.save()
    }
    fn change_mode(&mut self, mode: DriveMode) -> Result<(), &'static str> {
        if self.cid.is_none() {
            return Err("Check SD, retry Files");
        }
        if mode == DriveMode::Ram && !self.image.borrow().can_enter_ram() {
            return Err("Full image cache required");
        }
        let old = (self.config.ram_mode, self.config.write_protect);
        self.config.ram_mode = mode == DriveMode::Ram;
        // Remember the previous physical switch when entering RAM via either UI.
        if !self.config.ram_mode {
            self.config.write_protect = mode == DriveMode::ReadOnly;
        }
        if let Err(err) = self.save() {
            (self.config.ram_mode, self.config.write_protect) = old;
            return Err(err);
        }
        self.image
            .borrow_mut()
            .apply_switches(self.config.ram_mode, self.config.write_protect);
        self.reset_access();
        self.page = Page::Drive;
        Ok(())
    }

    // Floppy media can be changed locally even when the host has requested
    // PREVENT. Keep the same disk for the entire in-flight data phase.
    fn request(&mut self, op: Operation) -> Result<(), &'static str> {
        self.redraw = true;
        if usb::HOST.is_busy() {
            self.page = Page::Waiting(op);
            return Ok(());
        }
        if matches!(op, Operation::New(_)) && !self.present() {
            self.unavailable();
            return Ok(());
        }
        match op {
            Operation::Insert(i) => self.page = Page::Loading(i),
            Operation::New(blank) => {
                let file = self
                    .sd
                    .borrow_mut()
                    .create_file(&self.name)
                    .map_err(|_| "Cannot create image")?;
                self.creating = Some(Creation { file, blank, lba: 0 });
            }
            Operation::SetDefault { mode, discard } => {
                // Check after waiting: the transfer itself may have dirtied RAM.
                if !discard && self.image.borrow().ram_mode() == RamMode::Dirty {
                    self.page = Page::Confirm(Operation::SetDefault {
                        mode,
                        discard: true,
                    });
                } else {
                    self.change_mode(mode)?;
                }
            }
            Operation::EnterRam => self.change_mode(DriveMode::Ram)?,
            Operation::LeaveRam => self.change_mode(if self.config.write_protect {
                DriveMode::ReadOnly
            } else {
                DriveMode::ReadWrite
            })?,
            Operation::Protect => {
                if self.image.borrow().mounted().ok_or("No disk")?.read_only {
                    return Err("Read-only file");
                }
                self.change_mode(if self.config.write_protect {
                    DriveMode::ReadWrite
                } else {
                    DriveMode::ReadOnly
                })?;
            }
            Operation::Eject => {
                self.eject();
                self.save()?;
            }
            Operation::Reader => system::reboot_to_reader(),
            Operation::Download => self.page = Page::Flashing,
        }
        Ok(())
    }
    pub fn scrolling(&self) -> bool {
        self.page == Page::Files && self.scroll.moving()
    }
    pub fn act(&mut self, a: Action) {
        if self.creating.is_some() {
            return;
        }
        if !matches!(a, Action::Drag(_) | Action::Settle(_)) {
            self.redraw = true;
        }
        if let Err(msg) = self.handle(a) {
            self.page = Page::Error(msg);
        }
    }
    fn handle(&mut self, a: Action) -> Result<(), &'static str> {
        use Action::*;
        match a {
            Home => self.page = Page::Drive,
            Menu => self.page = Page::Menu,
            Defaults => {
                if self.cid.is_none() {
                    return Err("Check SD, retry Files");
                }
                self.page = Page::Defaults;
            }
            SetDefault(mode) => {
                if self.config.drive_mode() == mode {
                    self.page = Page::Menu;
                } else {
                    return self.request(Operation::SetDefault {
                        mode,
                        discard: false,
                    });
                }
            }
            Files => {
                if self.cid.is_none() {
                    self.page = Page::Drive;
                    self.mount_card();
                    if self.cid.is_none() {
                        if self.page == Page::Drive {
                            self.page = Page::Error("Check microSD / FAT");
                        }
                        return Ok(());
                    }
                }
                self.page = Page::Files;
            }
            Up => {
                let mut sd = self.sd.borrow_mut();
                if sd.is_root() {
                    self.page = Page::Drive;
                } else {
                    sd.leave().map_err(|_| "Cannot open folder")?;
                    self.scroll = FileScroll::default();
                }
            }
            Drag(_) | Settle(_) => {
                if self.page == Page::Files {
                    let len = self.sd.borrow().entries().len();
                    self.scroll.apply(a, len, Instant::now().as_millis());
                }
            }
            Select(i) => {
                let mut sd = self.sd.borrow_mut();
                let e = &sd.entries()[i];
                match e.kind {
                    EntryKind::Dir | EntryKind::Parent => {
                        sd.enter(i).map_err(|_| "Cannot open folder")?;
                        self.scroll = FileScroll::default();
                    }
                    EntryKind::BootSector | EntryKind::Image(_) => {
                        self.page = Page::Confirm(Operation::Insert(i));
                    }
                }
            }
            EnterRam => self.page = Page::Confirm(Operation::EnterRam),
            LeaveRam => self.page = Page::Confirm(Operation::LeaveRam),
            Protect => return self.request(Operation::Protect),
            Eject => self.page = Page::Confirm(Operation::Eject),
            Info => {
                let mut disk = self.image.borrow_mut();
                if disk.mounted().is_some_and(|d| d.is_boot_sector()) {
                    self.page = Page::Info;
                    return Ok(());
                }
                let g = disk.geometry().ok_or("No disk")?;
                let buf = &mut self.chunk[..usize::from(g.bytes_per_sector)];
                disk.read(0, buf).map_err(|_| "Read error")?;
                let b = bootsector::parse(buf).unwrap();
                self.info.clear();
                let _ = write!(
                    self.info,
                    "{} {}B x {} {}",
                    b.oem_str(),
                    b.bytes_per_sector,
                    b.total_sectors,
                    if b.signature { "55AA" } else { "----" }
                );
                self.page = Page::Info;
            }
            New => self.page = Page::Formats,
            ChooseFormat(blank) => {
                let i = self.sd.borrow_mut().next_image_number()
                    .map_err(|_| "Cannot read folder")?
                    .ok_or("No free name")?;
                self.name.clear();
                let _ = write!(self.name, "NEW{i:03}.IMG");
                self.page = Page::Confirm(Operation::New(blank));
            }
            Theme => {
                self.theme = match self.theme {
                    self::Theme::Sky => self::Theme::Orange,
                    self::Theme::Orange => self::Theme::Sky,
                };
                self.page = Page::Drive;
            }
            Sound => {
                if !self.audio {
                    return Err("Speaker unavailable");
                }
                self.config.volume = (self.config.volume + 1) % 4;
                sound::set_volume(self.config.volume);
                sound::post(Event::Insert);
                self.save()?;
            }
            Speed => {
                self.config.speed_emulation = !self.config.speed_emulation;
                sound::set_speed_emulation(self.config.speed_emulation);
                self.save()?;
            }
            Reader => self.page = Page::Confirm(Operation::Reader),
            Download => self.page = Page::Confirm(Operation::Download),
            Cancel => {
                self.page = match self.page {
                    Page::Confirm(op) | Page::Waiting(op) => match op {
                        Operation::Reader | Operation::Download => Page::Menu,
                        Operation::SetDefault { .. } => Page::Defaults,
                        Operation::Insert(_) | Operation::New(_) => Page::Files,
                        Operation::Protect
                        | Operation::EnterRam
                        | Operation::LeaveRam
                        | Operation::Eject => Page::Drive,
                    },
                    _ => Page::Drive,
                }
            }
            Confirm => {
                if let Page::Confirm(op) = self.page {
                    return self.request(op);
                }
            }
        }
        Ok(())
    }
    pub fn flashing(&self) -> bool {
        self.page == Page::Flashing
    }
    pub fn creating(&self) -> bool {
        self.creating.is_some()
    }
    pub fn filling(&self) -> bool {
        self.image.borrow().loading_percent().is_some()
    }
    fn step_create(&mut self) {
        let Some(c) = self.creating.as_mut() else {
            return;
        };
        if self.last_access.elapsed().as_millis() < 100 {
            return;
        }
        let g = c.blank.format.geometry;
        let size = usize::from(g.bytes_per_sector);
        let remaining = (g.total_sectors() - c.lba) as usize * size;
        let len = remaining.min(self.chunk.len());
        let chunk = &mut self.chunk[..len];
        for sector in chunk.chunks_exact_mut(size) {
            c.blank.sector(c.lba, sector);
            c.lba += 1;
        }
        let mut sd = self.sd.borrow_mut();
        let result = sd.write_open_file(c.file, chunk);
        if result.is_err() || c.lba == g.total_sectors() {
            let closed = sd.close_created_file(c.file);
            self.creating = None;
            self.redraw = true;
            self.page = if result.and(closed).is_ok() {
                let i = sd
                    .entries()
                    .iter()
                    .position(|e| e.name.eq_ignore_ascii_case(&self.name))
                    .unwrap_or(0);
                self.scroll = FileScroll::reveal(i, sd.entries().len());
                Page::Files
            } else {
                self.scroll = FileScroll::default();
                Page::Error("Create failed - check SD")
            };
        } else if c.lba.is_multiple_of(72) {
            self.redraw = true;
        }
    }
    // Without VBUS sensing, unplugging can leave USB configured. Require
    // advancing SOF numbers, independently of floppy I/O or the battery.
    fn update_usb_indicator(&mut self) {
        if usb::HOST.link_state() == LinkState::Ready {
            let frame = usb::frame_number();
            if self
                .last_frame
                .replace(frame)
                .is_some_and(|old| old != frame)
            {
                self.last_sof = Some(Instant::now());
            }
        } else {
            self.last_frame = None;
            self.last_sof = None;
        }
        let connected = self.last_sof.is_some_and(|t| t.elapsed().as_millis() < 250);
        if self.usb_connected != connected {
            self.usb_connected = connected;
            self.redraw |= self.page == Page::Drive;
        }
    }
    pub fn tick(&mut self) {
        self.update_usb_indicator();
        if let Some(activity) = usb::ACTIVITY.try_take() {
            self.last_access = Instant::now();
            self.lba = activity.lba;
            self.mode = if activity.write { "WRITE" } else { "READ" };
            self.meter_dirty = true;
        } else if self.mode != "IDLE" && self.last_access.elapsed().as_millis() >= 500 {
            self.mode = "IDLE";
            self.meter_dirty = true;
        }
        if usb::HOST.is_busy() {
            return;
        }
        if self.creating() {
            self.step_create();
            return;
        }
        if self.cid.is_some() && self.last_poll.elapsed().as_millis() >= 800 {
            self.last_poll = Instant::now();
            if !self.present() {
                self.unavailable();
                return;
            }
        }
        if self.image.borrow_mut().take_io_error() {
            self.unavailable();
        } else {
            // Consume an eject for the old medium before mounting a replacement.
            let pending = self.page;
            if usb::HOST.take_eject_request() && self.image.borrow().mounted().is_some() {
                self.eject();
                if let Err(msg) = self.save() {
                    self.page = Page::Error(msg);
                    return;
                }
                if matches!(
                    pending,
                    Page::Waiting(
                        Operation::Protect
                            | Operation::EnterRam
                            | Operation::LeaveRam
                            | Operation::Eject
                    )
                ) {
                    return;
                }
            }
            match pending {
                Page::Waiting(op) => {
                    if let Err(msg) = self.request(op) {
                        self.page = Page::Error(msg);
                    }
                }
                Page::Loading(i) => {
                    // The loading screen is now on the LCD. Recheck the card
                    // after the display transfer, before using the listing.
                    self.redraw = true;
                    if !self.present() {
                        self.unavailable();
                    } else if let Err(msg) = self.insert(i) {
                        self.page = Page::Error(msg);
                    }
                }
                _ if self.filling() => {
                    let mut result = self.image.borrow_mut().fill_step();
                    if result.is_err()
                        && let Some(cid) = self.cid
                        && self
                            .sd
                            .borrow()
                            .device(|card| sd::recover_cache_read(card, cid))
                    {
                        // fill_step only advances after a fully verified batch.
                        log::warn!("Retrying SD cache read at 20 MHz");
                        result = self.image.borrow_mut().fill_step();
                    }
                    if result.is_err() {
                        self.unavailable();
                        self.page = Page::Error("SD read failed / retry Files");
                    } else if !self.filling() {
                        self.redraw = true;
                    }
                }
                _ => {}
            }
        }
    }
    pub fn draw(&mut self, frame: &mut Frame, targets: &mut Targets) -> Option<(u16, u16)> {
        let disk = self.image.borrow();
        let mounted = disk.mounted();
        let name = mounted.map(|d| d.name.as_str());
        if let Some(percent) = disk.loading_percent() {
            let full = self.redraw || self.shown_percent.is_none();
            if !full && self.shown_percent.is_some_and(|p| percent < p + 5) {
                return None;
            }
            self.redraw = false;
            self.shown_percent = Some(percent);
            if full {
                View::new(frame, targets, self.theme).loading(name.unwrap_or_default());
            }
            View::loading_bar(frame, self.theme, percent);
            return Some(if full { (0, 240) } else { (144, 184) });
        }
        let ram = disk.ram_mode();
        let temporary = ram != RamMode::Off;
        let full = self.redraw || self.shown_percent.is_some() || self.shown_ram != ram;
        let mut region = (0, 240);
        let list = self.page == Page::Files && self.creating.is_none();
        let mut moved = false;
        if list {
            self.scroll.advance(Instant::now().as_millis());
            let old = self.shown_scroll.replace(self.scroll.pixels);
            moved = old != self.shown_scroll;
            if !full {
                region = (LIST_TOP as u16, 240);
            }
            targets.scrolling = self.scroll.moving();
        } else {
            self.shown_scroll = None;
        }
        self.shown_ram = ram;
        self.shown_percent = None;
        if full || moved {
            self.redraw = false;
            let mut v = View::new(frame, targets, self.theme).with_ram(ram);
            if let Some(c) = &self.creating {
                v.progress(&self.name, c.lba * 100 / c.blank.format.geometry.total_sectors());
            } else {
                match self.page {
                    Page::Drive => {
                        let mut battery = String::<6>::new();
                        if let Some(b) = self.battery {
                            let _ = write!(battery, "{b}%");
                        }
                        v.drive(
                            mounted,
                            disk.write_protected(),
                            self.usb_connected,
                            &battery,
                        );
                        if self.cid.is_none() {
                            v.notice("Check SD / tap Files to retry");
                        }
                    }
                    Page::Files => {
                        let sd = self.sd.borrow();
                        #[cfg(feature = "dev-cdc")]
                        if full {
                            log::info!("Files entries={}", sd.entries().len());
                        }
                        v.files(
                            &sd.path_string(),
                            sd.entries(),
                            &self.scroll,
                            mounted.map(|d| d.id),
                            !sd.truncated() && sd.entries().len() < MAX_ENTRIES,
                        );
                    }
                    Page::Menu => v.menu([
                        (
                            match self.config.drive_mode() {
                                DriveMode::Ram => "Default: RAM",
                                DriveMode::ReadOnly => "Default: RO",
                                DriveMode::ReadWrite => "Default: R/W",
                            },
                            Action::Defaults,
                        ),
                        (
                            if self.config.speed_emulation {
                                "Speed: Real"
                            } else {
                                "Speed: Fast"
                            },
                            Action::Speed,
                        ),
                        (
                            if self.audio {
                                ["Sound: Off", "Sound: 1", "Sound: 2", "Sound: 3"]
                                    [self.config.volume as usize]
                            } else {
                                "Sound: N/A"
                            },
                            Action::Sound,
                        ),
                        (
                            if self.theme == Theme::Sky {
                                "Theme: Dark"
                            } else {
                                "Theme: Light"
                            },
                            Action::Theme,
                        ),
                        ("SD reader", Action::Reader),
                        ("Download", Action::Download),
                    ]),
                    Page::Defaults => v.defaults(self.config.drive_mode()),
                    Page::Confirm(Operation::SetDefault { mode, .. }) => v.dialog(
                        "Discard RAM changes?",
                        name.unwrap_or("No disk"),
                        if mode == DriveMode::ReadOnly {
                            "Switch to RO now and after restart"
                        } else {
                            "Switch to R/W now and after restart"
                        },
                        Some("Discard"),
                    ),
                    Page::Formats => v.formats(),
                    Page::Confirm(Operation::New(blank)) => v.dialog(
                        "New image",
                        &self.name,
                        &heapless::format!(32; "Blank FAT12 / {}  {}", blank.format.label, blank.format.kind).unwrap(),
                        Some("Create"),
                    ),
                    Page::Loading(i) => {
                        v.loading(&self.sd.borrow().entries()[i].name);
                    }
                    Page::Confirm(Operation::EnterRam) => v.dialog(
                        "Enter RAM mode?",
                        name.unwrap_or("No disk"),
                        "RAM only until turned off",
                        Some("RAM only"),
                    ),
                    Page::Confirm(Operation::LeaveRam)
                        if mounted.is_none() || disk.write_protected() =>
                    {
                        v.dialog(
                            "Exit RAM mode?",
                            name.unwrap_or("No disk"),
                            "Restore normal mode for future disks",
                            Some("Turn off"),
                        )
                    }
                    Page::Confirm(Operation::LeaveRam) => v.dialog(
                        "Exit RAM mode?",
                        name.unwrap_or("No disk"),
                        if self.config.write_protect {
                            "Discard RAM changes and restore RO"
                        } else {
                            "Discard RAM changes and restore R/W"
                        },
                        Some("Discard"),
                    ),
                    Page::Confirm(Operation::Insert(i)) if temporary && mounted.is_some() => v
                        .dialog(
                            "Replace RAM disk?",
                            &self.sd.borrow().entries()[i].name,
                            "All RAM changes will be lost",
                            Some("Discard"),
                        ),
                    Page::Confirm(Operation::Insert(i)) => {
                        let sd = self.sd.borrow();
                        let entry = &sd.entries()[i];
                        let mut entry_format = String::<32>::new();
                        if let EntryKind::Image(f) = entry.kind {
                            let _ = write!(entry_format, "{}  {}  {} B/sector", f.label, f.kind, f.geometry.bytes_per_sector);
                        }
                        let boot = entry.kind == EntryKind::BootSector;
                        v.dialog(
                            if boot {
                                "Boot Sector Image"
                            } else {
                                "Insert disk"
                            },
                            &entry.name,
                            if mounted.is_some() {
                                "Replace current disk?"
                            } else if boot {
                                "512 B   Virtual 1.44 MB   RO"
                            } else {
                                entry_format.as_str()
                            },
                            Some("Insert"),
                        );
                    }
                    Page::Info if mounted.is_some_and(|d| d.is_boot_sector()) => v.dialog(
                        "Boot Sector Image",
                        name.unwrap_or_default(),
                        "512 B   Virtual 1.44M   55 AA   Fixed RO",
                        None,
                    ),
                    Page::Info => {
                        v.dialog("Boot sector", name.unwrap_or("No disk"), &self.info, None)
                    }
                    Page::Confirm(Operation::Eject) if temporary => v.dialog(
                        "Eject RAM disk?",
                        name.unwrap_or("No disk"),
                        "All RAM changes will be lost",
                        Some("Discard"),
                    ),
                    Page::Confirm(Operation::Eject) => v.dialog(
                        "Eject disk",
                        name.unwrap_or("No disk"),
                        "Eject this disk?",
                        Some("Eject"),
                    ),
                    Page::Flashing => v.download_mode(),
                    Page::Waiting(op) => v.wait_for_usb(match op {
                        Operation::Insert(_) => "Insert disk",
                        Operation::New(_) => "New image",
                        Operation::EnterRam => "Enter RAM mode",
                        Operation::LeaveRam => "Exit RAM mode",
                        Operation::SetDefault { .. } => "Default mode",
                        Operation::Protect => "Write protection",
                        Operation::Eject => "Eject disk",
                        Operation::Reader => "SD reader",
                        Operation::Download => "Download",
                    }),
                    Page::Confirm(Operation::Protect) => {
                        unreachable!("Protection toggles directly")
                    }
                    Page::Confirm(Operation::Download) => v.dialog(
                        "Download",
                        if temporary {
                            "Discard RAM changes?"
                        } else {
                            "Reboot for flashing?"
                        },
                        "USB floppy will disconnect",
                        Some("Reboot"),
                    ),
                    Page::Confirm(Operation::Reader) => v.dialog(
                        "SD reader",
                        if temporary {
                            "Discard RAM changes?"
                        } else {
                            "Share entire SD card?"
                        },
                        "PC can read and write all blocks",
                        Some("Restart"),
                    ),
                    Page::Error(s) => v.dialog("Floppy Deck", s, "", None),
                }
            }
        }
        if self.page == Page::Drive
            && let Some(d) = mounted
            && (full || self.meter_dirty && self.last_meter.elapsed().as_millis() >= 70)
        {
            let (track, head, sector) = d.geometry.chs(self.lba);
            meter(frame, self.theme, track as u8, head, sector, self.mode);
            self.meter_dirty = false;
            self.last_meter = Instant::now();
            if !full {
                return Some((128, 180));
            }
        }
        (full || moved).then_some(region)
    }
}
