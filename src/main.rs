#![no_std]
#![no_main]

mod model;
use embedded_graphics::pixelcolor::{Rgb565, raw::RawU16};
use esp_backtrace as _;
use esp_hal::{clock::CpuClock, delay::Delay, time::Instant};
use esp_println::println;
use floppy_deck::{
    board::cores3::{self, display, power, touch},
    ui::{Frame, Targets},
};
use static_cell::ConstStaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

fn flush(lcd: &mut display::Lcd, frame: &Frame, start: u16, end: u16) {
    let bytes = &frame.data()[start as usize * 640..end as usize * 640];
    let pixels = bytes
        .chunks_exact(2)
        .map(|b| Rgb565::from(RawU16::new(u16::from_be_bytes([b[0], b[1]]))));
    lcd.set_pixels(0, start, 319, end - 1, pixels).unwrap();
}

#[esp_hal::main]
fn main() -> ! {
    static FRAME: ConstStaticCell<Frame> = ConstStaticCell::new(Frame::new());
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let mut bus = cores3::bus(p.I2C0, p.GPIO12, p.GPIO11);
    power::reset(&mut bus).expect("CoreS3 display reset");
    let (mut lcd, _sd) = display::init(display::Pins {
        spi: p.SPI2,
        cs: p.GPIO3,
        dc: p.GPIO35,
        sd_cs: p.GPIO4,
        sck: p.GPIO36,
        mosi: p.GPIO37,
    });
    let frame = FRAME.take();
    let mut app = model::Mock::default();
    let mut targets = Targets::default();
    app.draw(frame, &mut targets);
    flush(&mut lcd, frame, 0, 240);
    power::backlight(&mut bus).expect("DLDO1");
    println!("CoreS3 mock ready, touch: {:?}", touch::read(&mut bus));
    let mut last = Instant::now();
    let mut status = last;
    let mut down = false;
    let mut released = 0;
    let mut errors = 0u32;
    loop {
        match touch::read(&mut bus) {
            Ok(Some((x, y))) => {
                released = 0;
                if !down {
                    down = true;
                    let hit = targets.hit(x, y);
                    println!("touch {x},{y}: {hit:?}");
                    if let Some(action) = hit {
                        app.act(action);
                        app.draw(frame, &mut targets);
                        flush(&mut lcd, frame, 0, 240);
                        last = Instant::now();
                    }
                }
            }
            Ok(None) if down => {
                released += 1;
                if released >= 3 {
                    down = false;
                }
            }
            Ok(None) => {}
            Err(_) => errors = errors.saturating_add(1),
        }
        if last.elapsed().as_millis() >= app.interval() {
            if app.advance(frame) {
                flush(&mut lcd, frame, 128, 180);
            }
            last = Instant::now();
        }
        if status.elapsed().as_millis() >= 5000 {
            println!("CoreS3 mock running, touch I2C errors: {errors}");
            status = Instant::now();
        }
        Delay::new().delay_millis(10);
    }
}
