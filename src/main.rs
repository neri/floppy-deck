#![no_std]
#![no_main]
mod model;

use core::cell::RefCell;
use embassy_executor::Spawner;
use embassy_time::{Instant, Timer};
use embedded_graphics::pixelcolor::{Rgb565, raw::RawU16};
use esp_backtrace as _;
use esp_hal::{
    clock::CpuClock,
    peripherals::{GPIO19, GPIO20, USB_FS},
    timer::timg::TimerGroup,
};
use floppy_deck::{
    auto_off::{IdleTimer, Timeout},
    board::{
        cores3::{
            self,
            audio::{self, AudioPins},
            display, power, sd, touch,
        },
        system,
    },
    logger,
    sound::{self, synth::Synth},
    storage::{
        SharedDisk,
        browser::Browser,
        image::ImageDisk,
        reader::{ReaderDisk, ReaderState},
    },
    ui::{Action, FileTouch, Frame, Targets, Theme, View},
    usb::{
        self, MassStorage, UsbDriver, UsbIdentity, UsbMode,
        command::{Identity, Processor},
    },
};
use heapless::String;
use log::info;
use model::{Drive, Image as SdImage, SharedSd};
use static_cell::{ConstStaticCell, StaticCell};
type SdReader = ReaderDisk<display::Card>;

esp_bootloader_esp_idf::esp_app_desc!();

fn flush(lcd: &mut display::Lcd, frame: &Frame, start: u16, end: u16) {
    let bytes = &frame.data()[start as usize * 640..end as usize * 640];
    let pixels = bytes
        .chunks_exact(2)
        .map(|b| Rgb565::from(RawU16::new(u16::from_be_bytes([b[0], b[1]]))));
    lcd.set_pixels(0, start, 319, end - 1, pixels).unwrap();
}
const IDENTITY: Identity = Identity {
    vendor: *b"FLPDECK ",
    product: *b"USB Floppy      ",
    revision: *b"0.1 ",
};

/// INQUIRY names in SD reader mode.
const READER_IDENTITY: Identity = Identity {
    vendor: *b"FLPDECK ",
    product: *b"SD Reader       ",
    revision: *b"0.1 ",
};

#[embassy_executor::task]
async fn sound_task(pins: AudioPins) {
    let mut synth = Synth::new();
    audio::run(pins, |out| {
        while let Some(event) = sound::take_event() {
            synth.event(event);
        }
        synth.fill(out, sound::volume());
    })
    .await
}

#[embassy_executor::task]
async fn usb_device_task(device: &'static mut embassy_usb::UsbDevice<'static, UsbDriver>) {
    device.run().await;
}

#[allow(
    clippy::large_stack_frames,
    reason = "About 1-1.5KB for USB transfer packet buffers etc. The main stack has plenty of headroom"
)]
#[embassy_executor::task]
async fn msc_task(
    msc: &'static mut MassStorage,
    processor: &'static mut Processor,
    image: &'static RefCell<SdImage>,
) {
    let mut disk = SharedDisk(image);
    msc.run(processor, &mut disk).await
}

#[allow(
    clippy::large_stack_frames,
    reason = "About 1-1.5KB for USB transfer packet buffers etc. The main stack has plenty of headroom"
)]
#[embassy_executor::task]
async fn reader_msc_task(
    msc: &'static mut MassStorage,
    processor: &'static mut Processor,
    disk: &'static RefCell<SdReader>,
) {
    let mut disk = SharedDisk(disk);
    msc.run(processor, &mut disk).await
}

#[cfg(feature = "dev-cdc")]
#[allow(
    clippy::large_stack_frames,
    reason = "About 1-1.5KB for USB transfer packet buffers etc. The main stack has plenty of headroom"
)]
#[embassy_executor::task]
async fn cdc_task(class: embassy_usb::class::cdc_acm::CdcAcmClass<'static, UsbDriver>) {
    usb::cdc::run(class).await
}

struct UsbPins {
    usb: USB_FS<'static>,
    dp: GPIO20<'static>,
    dm: GPIO19<'static>,
}

/// Build the USB device and start its tasks except mass storage, which the caller starts with
/// the returned transport and processor (its task depends on the disk type).
#[allow(
    clippy::large_stack_frames,
    reason = "Moves the USB parts into statics once at startup on the main stack, as main did before"
)]
fn start_usb(
    spawner: Spawner,
    pins: UsbPins,
    mode: UsbMode,
    identity: &UsbIdentity,
    inquiry: Identity,
) -> (&'static mut MassStorage, &'static mut Processor) {
    info!(
        "Starting USB ({:?}, {:04x}:{:04x}). Further logs go to CDC-ACM and UART",
        mode, identity.vid, identity.pid
    );
    logger::disable_jtag();
    let parts = usb::build(pins.usb, pins.dp, pins.dm, mode, identity);
    static USB_DEVICE: StaticCell<embassy_usb::UsbDevice<'static, UsbDriver>> = StaticCell::new();
    static MSC: StaticCell<MassStorage> = StaticCell::new();
    static PROCESSOR: StaticCell<Processor> = StaticCell::new();
    let device = USB_DEVICE.init(parts.device);
    let msc = MSC.init(parts.msc);
    let processor = PROCESSOR.init(Processor::new(mode.command_set(), inquiry, &usb::HOST));
    spawner.spawn(usb_device_task(device).expect("Failed to spawn usb_device_task"));
    #[cfg(feature = "dev-cdc")]
    spawner.spawn(cdc_task(parts.cdc).expect("Failed to spawn cdc_task"));
    (msc, processor)
}

fn leak_str(cell: &'static StaticCell<String<32>>, s: &str) -> &'static str {
    let mut out = String::new();
    let _ = out.push_str(s);
    cell.init(out).as_str()
}

struct Panel {
    idle: IdleTimer,
    next_power_check: u64,
    bus: cores3::Bus,
    lcd: display::Lcd,
    frame: &'static mut Frame,
    targets: Targets,
    down: bool,
    released: u8,
    file_touch: Option<FileTouch>,
    protect_start: Option<Instant>,
}
impl Panel {
    fn check_power(&mut self, timeout: Timeout, blocked: bool) {
        let busy = self.down || blocked || usb::HOST.is_busy();
        if busy {
            self.idle.reset();
        }
        let now = Instant::now().as_millis();
        if now < self.next_power_check {
            return;
        }
        self.next_power_check = now + 250;
        let powered = power::vbus_good(&mut self.bus).ok();
        // Sample VBUS even during transfers so a subsequent disconnect is recognized.
        if self.idle.poll(now, powered, timeout) && !busy {
            self.idle.reset();
            if let Err(e) = power::shutdown(&mut self.bus) {
                log::warn!("Power off failed: {e:?}");
            }
        }
    }

    fn enter_download_mode(&mut self) -> ! {
        // Finish the entire LCD transfer before resetting. Do not yield to the
        // storage task between the idle check and USB disconnect.
        flush(&mut self.lcd, self.frame, 0, 240);
        system::reboot_to_download_mode()
    }
    fn tap(&mut self) -> Option<Action> {
        match touch::read(&mut self.bus) {
            Ok(Some((x, y))) => {
                self.released = 0;
                if !self.down {
                    self.down = true;
                    let hit = self.targets.hit(x, y);
                    info!("Touch {x},{y}: {hit:?}");
                    self.file_touch = self.targets.file_touch(x, y, Instant::now().as_millis());
                    if self.file_touch.is_some() {
                        return self.targets.scrolling.then_some(Action::Drag(0));
                    }
                    if hit == Some(Action::Protect) {
                        self.protect_start = Some(Instant::now());
                    } else {
                        return hit;
                    }
                } else if let Some(touch) = &mut self.file_touch {
                    return touch.update(&self.targets, x, y, Instant::now().as_millis());
                } else if let Some(start) = self.protect_start {
                    if self.targets.hit(x, y) != Some(Action::Protect) {
                        self.protect_start = None;
                    } else if start.elapsed().as_millis() >= 800 {
                        self.protect_start = None;
                        return Some(Action::EnterRam);
                    }
                }
            }
            Ok(None) if self.down => {
                // A USB transfer may have delayed polling past the hold threshold.
                if self.released == 0
                    && self.protect_start.is_some_and(|t| t.elapsed().as_millis() >= 800)
                {
                    self.protect_start = None;
                    return Some(Action::EnterRam);
                }
                self.released += 1;
                if self.released >= 3 {
                    self.down = false;
                    if let Some(touch) = self.file_touch.take() {
                        return touch.release(&self.targets, Instant::now().as_millis());
                    }
                    if self.protect_start.take().is_some() {
                        return Some(Action::Protect);
                    }
                }
            }
            _ => {}
        }
        None
    }
    async fn show(&mut self, start: u16, end: u16) {
        // Release SPI and return to the USB task between stripes.
        for y in (start..end).step_by(12) {
            flush(&mut self.lcd, self.frame, y, (y + 12).min(end));
            embassy_futures::yield_now().await;
        }
    }
}

async fn reader(
    spawner: Spawner,
    card: display::Card,
    pins: UsbPins,
    mut panel: Panel,
    timeout: Timeout,
) -> ! {
    static READER: StaticCell<RefCell<SdReader>> = StaticCell::new();
    let blocks = sd::initialize(&card);
    let disk: &'static RefCell<SdReader> = READER.init(RefCell::new(ReaderDisk::new(card, blocks)));
    let (msc, processor) = start_usb(
        spawner,
        pins,
        UsbMode::ScsiBot,
        &UsbIdentity::READER,
        READER_IDENTITY,
    );
    spawner.spawn(reader_msc_task(msc, processor, disk).unwrap());
    #[derive(Clone, Copy, PartialEq)]
    enum Screen {
        Sharing,
        Confirm,
        Waiting,
        #[cfg(feature = "dev-cdc")]
        Download,
    }
    let mut previous = None;
    let mut screen = Screen::Sharing;
    loop {
        #[cfg(feature = "dev-cdc")]
        if let Ok(cmd) = usb::cdc::DEV_COMMANDS.try_receive()
            && cmd.as_str() == "download"
        {
            screen = Screen::Download;
        }
        if !usb::HOST.is_busy() {
            if usb::HOST.take_eject_request() {
                disk.borrow_mut().eject();
            }
            match screen {
                Screen::Waiting => system::reboot(),
                #[cfg(feature = "dev-cdc")]
                Screen::Download => {
                    View::new(panel.frame, &mut panel.targets, Theme::Sky).download_mode();
                    panel.enter_download_mode();
                }
                _ => {}
            }
        }
        let state = disk.borrow().state();
        if previous != Some((state, screen)) {
            previous = Some((state, screen));
            let mut v = View::new(panel.frame, &mut panel.targets, Theme::Sky);
            match screen {
                Screen::Sharing => {
                    let status = match state {
                        ReaderState::Ready => "SD shared with PC",
                        ReaderState::Failed => "Check SD card",
                        ReaderState::Ejected => "Ejected by PC",
                    };
                    v.dialog("SD reader", status, "Back to floppy mode", None);
                }
                Screen::Confirm => v.dialog(
                    "SD reader",
                    "Leave reader mode?",
                    if state == ReaderState::Ready {
                        "Eject SD on PC to avoid data loss"
                    } else {
                        "Return to floppy mode"
                    },
                    Some("Restart"),
                ),
                Screen::Waiting => v.wait_for_usb("SD reader"),
                #[cfg(feature = "dev-cdc")]
                Screen::Download => v.wait_for_usb("Download"),
            }
            panel.show(0, 240).await;
        }
        match panel.tap() {
            Some(Action::Cancel) if screen == Screen::Sharing => screen = Screen::Confirm,
            Some(Action::Cancel) => screen = Screen::Sharing,
            Some(Action::Confirm) if screen == Screen::Confirm => screen = Screen::Waiting,
            _ => {}
        }
        panel.check_power(timeout, false);
        Timer::after_millis(12).await;
    }
}

#[allow(
    clippy::large_stack_frames,
    reason = "Construct the browser and UI once on the main stack before starting USB"
)]
#[esp_rtos::main]
async fn main(spawner: Spawner) -> ! {
    static FRAME: ConstStaticCell<Frame> = ConstStaticCell::new(Frame::new());
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let timg = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timg.timer0, p.FROM_CPU_INTR0);
    logger::init(p.UART1, p.GPIO2);
    // CoreS3 uses quad PSRAM. Probing octal also reconfigures GPIO35..37
    // shared by the LCD and SD card.
    #[cfg(feature = "image-cache")]
    let ram = esp_hal::psram::Psram::new(
        p.PSRAM,
        esp_hal::psram::PsramConfig {
            mode: esp_hal::psram::PsramMode::QuadSpi,
            ..Default::default()
        },
    );
    let mut bus = cores3::bus(p.I2C0, p.GPIO12, p.GPIO11);
    power::reset(&mut bus).expect("CoreS3 display reset");
    power::sd_power(&mut bus).expect("ALDO4");
    let (lcd, card) = display::init(display::Pins {
        spi: p.SPI2,
        dma: p.DMA_CH1,
        cs: p.GPIO3,
        dc: p.GPIO35,
        sd_cs: p.GPIO4,
        sck: p.GPIO36,
        mosi: p.GPIO37,
    });
    let mut panel = Panel {
        idle: IdleTimer::default(),
        next_power_check: 0,
        bus,
        lcd,
        frame: FRAME.take(),
        targets: Targets::default(),
        down: false,
        released: 0,
        file_touch: None,
        protect_start: None,
    };
    panel.check_power(Timeout::Off, false); // Observe VBUS before SD initialization.
    View::new(panel.frame, &mut panel.targets, Theme::Sky).notice("Floppy Deck   Checking SD...");
    panel.show(0, 240).await;
    power::backlight(&mut panel.bus).expect("DLDO1");
    let pins = UsbPins {
        usb: p.USB_FS,
        dp: p.GPIO20,
        dm: p.GPIO19,
    };
    if let Some(timeout) = system::take_reader_request() {
        reader(spawner, card, pins, panel, timeout).await;
    }
    static CARD: StaticCell<display::Card> = StaticCell::new();
    let card = CARD.init(card);
    static SD: StaticCell<SharedSd> = StaticCell::new();
    static IMAGE: StaticCell<RefCell<SdImage>> = StaticCell::new();
    static APP: StaticCell<Drive> = StaticCell::new();
    let sd: &'static SharedSd = SD.init_with(|| RefCell::new(Browser::new(card)));
    let disk = ImageDisk::new(sd);
    #[cfg(feature = "image-cache")]
    let disk = {
        use embedded_sdmmc::Block;
        let (base, bytes) = ram.raw_parts();
        let count = (bytes / size_of::<Block>()).min(2880);
        if count == 0 {
            log::warn!("PSRAM unavailable, reading directly from SD");
            disk
        } else {
            // SAFETY: the sole PSRAM peripheral is owned here for the rest of main.
            // No allocator uses this mapping. Initialize before forming the slice.
            let ptr = base.cast::<Block>();
            let cache = unsafe {
                ptr.write_bytes(0, count);
                core::slice::from_raw_parts_mut(ptr, count)
            };
            disk.with_cache(cache)
        }
    };
    let image: &'static RefCell<SdImage> = IMAGE.init_with(|| RefCell::new(disk));
    let app = APP.init_with(|| Drive::new(sd, image));
    app.mount_card();
    app.battery = power::battery(&mut panel.bus);
    app.audio = power::speaker(&mut panel.bus).is_ok();
    if app.audio {
        spawner.spawn(
            sound_task(AudioPins {
                i2s: p.I2S0,
                dma: p.DMA_CH0,
                bclk: p.GPIO34,
                ws: p.GPIO33,
                dout: p.GPIO13,
            })
            .unwrap(),
        );
    }
    info!(
        "Floppy Deck ready: audio={} battery={:?} touch={:?}",
        app.audio,
        app.battery,
        touch::read(&mut panel.bus)
    );
    static MANUFACTURER: StaticCell<String<32>> = StaticCell::new();
    static PRODUCT: StaticCell<String<32>> = StaticCell::new();
    let identity = UsbIdentity {
        vid: app.config.usb_vid,
        pid: app.config.usb_pid,
        manufacturer: leak_str(&MANUFACTURER, &app.config.usb_manufacturer),
        product: leak_str(&PRODUCT, &app.config.usb_product),
        ..UsbIdentity::DEFAULT
    };
    let mode = UsbMode::from_name(&app.config.usb_mode).unwrap_or(UsbMode::UfiCbi);
    let (msc, processor) = start_usb(spawner, pins, mode, &identity, IDENTITY);
    spawner.spawn(msc_task(msc, processor, image).unwrap());
    let mut last = Instant::now();
    loop {
        usb::sense_trace::sample();
        app.tick();
        // A host eject can invalidate the previous screen before it is redrawn.
        if let Some(a) = panel.tap()
            && !app.redraw
        {
            #[cfg(feature = "dev-cdc")]
            if !matches!(a, Action::Drag(_)) {
                info!("Action {a:?}");
            }
            app.act(a);
        }
        panel.check_power(app.config.auto_off, app.creating());
        if last.elapsed().as_secs() >= 5 {
            let b = power::battery(&mut panel.bus);
            if app.battery != b {
                app.battery = b;
                app.redraw = true;
            }
            last = Instant::now();
        }
        #[cfg(feature = "dev-cdc")]
        if let Ok(cmd) = usb::cdc::DEV_COMMANDS.try_receive() {
            match cmd.as_str() {
                "download" if !app.flashing() => {
                    app.act(Action::Download);
                    app.act(Action::Confirm);
                }
                "perf" => usb::perf::PERF.log(),
                "perf reset" => usb::perf::PERF.reset(),
                "cache on" | "cache off" if !usb::HOST.is_busy() => {
                    let active = image.borrow_mut().bypass_cache(cmd.as_str() == "cache off");
                    info!("cache={} speed_emulation={}", active, sound::speed_emulation());
                }
                "status" => info!(
                    "link={:?} sof={} connected={} entries={} mounted={} audio={} battery={:?}",
                    usb::HOST.link_state(),
                    usb::frame_number(),
                    app.usb_connected,
                    sd.borrow().entries().len(),
                    image.borrow().mounted().is_some(),
                    app.audio,
                    app.battery
                ),
                _ => {}
            }
        }
        if let Some((start, end)) = app.draw(panel.frame, &mut panel.targets) {
            if app.flashing() {
                panel.enter_download_mode();
            }
            panel.show(start, end).await;
            // show already yielded between stripes. Sample the next drag point immediately.
            if panel.file_touch.is_some() || app.scrolling() {
                continue;
            }
        }
        if app.filling() && !usb::HOST.is_busy() {
            embassy_futures::yield_now().await;
        } else {
            Timer::after_millis(if app.creating() { 2 } else { 10 }).await;
        }
    }
}
