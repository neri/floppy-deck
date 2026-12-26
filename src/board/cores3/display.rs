//! The LCD and SD slot share SPI2. GPIO35 is LCD D/C **and** SD MISO.
//! Both clients run on the same executor. Never yield inside a transaction.
use core::cell::{Cell, RefCell};
use embedded_hal::spi::{ErrorType, Operation, SpiBus, SpiDevice};
use embedded_hal_bus::spi::RefCellDevice;
use esp_hal::{
    Blocking,
    delay::Delay,
    gpio::{Flex, InputConfig, Level, Output, OutputConfig, Pull},
    peripherals::{GPIO3, GPIO4, GPIO35, GPIO36, GPIO37, SPI2},
    spi::master::{Config, Spi},
    time::Rate,
};
use mipidsi::{
    interface::SpiInterface,
    models::ILI9342CRgb565,
    options::{ColorInversion, ColorOrder},
};
use static_cell::StaticCell;

const LCD: Rate = Rate::from_mhz(40);
const INIT: Rate = Rate::from_khz(400);
const SD: Rate = Rate::from_mhz(16);
type Bus = Spi<'static, Blocking>;
type Device = RefCellDevice<'static, Bus, Output<'static>, Delay>;
type Pin = RefCell<Flex<'static>>;
pub type Lcd =
    mipidsi::Display<SpiInterface<'static, Client, Dc>, ILI9342CRgb565, mipidsi::NoResetPin>;
pub type Card = embedded_sdmmc::SdCard<Client, Delay>;

pub struct Pins {
    pub spi: SPI2<'static>,
    pub cs: GPIO3<'static>,
    pub sd_cs: GPIO4<'static>,
    pub dc: GPIO35<'static>,
    pub sck: GPIO36<'static>,
    pub mosi: GPIO37<'static>,
}

struct Shared {
    bus: RefCell<Bus>,
    dc: Pin,
    rate: Cell<Rate>,
}
pub struct Client {
    shared: &'static Shared,
    device: Device,
    rate: Rate,
}
impl Client {
    fn select(&self) {
        let s = self.shared;
        if s.rate.get() == self.rate {
            return;
        }
        let mut spi = s.bus.borrow_mut();
        if self.rate == LCD {
            // Give SD eight trailing clocks with both CS high before driving MISO.
            SpiBus::write(&mut *spi, &[0xff]).unwrap();
            SpiBus::flush(&mut *spi).unwrap();
        }
        spi.apply_config(&Config::default().with_frequency(self.rate))
            .unwrap();
        s.rate.set(self.rate);
    }
    pub(super) fn clocks(&mut self) {
        self.rate = INIT;
        self.select();
        let mut spi = self.shared.bus.borrow_mut();
        SpiBus::write(&mut *spi, &[0xff; 10]).unwrap();
        SpiBus::flush(&mut *spi).unwrap();
    }
    pub(super) fn speed_up(&mut self) {
        self.rate = SD;
    }
}
impl ErrorType for Client {
    type Error = <Device as ErrorType>::Error;
}
impl SpiDevice for Client {
    fn transaction(&mut self, ops: &mut [Operation<'_, u8>]) -> Result<(), Self::Error> {
        self.select();
        if self.rate != LCD {
            return self.device.transaction(ops);
        }
        let mut pin = self.shared.dc.borrow_mut();
        pin.set_output_enable(true);
        let result = self.device.transaction(ops);
        pin.set_output_enable(false);
        result
    }
}
// Latch the level while high impedance; Client drives it only during LCD transfers.
pub struct Dc(&'static Pin);
impl embedded_hal::digital::ErrorType for Dc {
    type Error = core::convert::Infallible;
}
impl embedded_hal::digital::OutputPin for Dc {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        self.0.borrow_mut().set_low();
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        self.0.borrow_mut().set_high();
        Ok(())
    }
}
pub fn init(p: Pins) -> (Lcd, Card) {
    static BUFFER: StaticCell<[u8; 1024]> = StaticCell::new();
    static SHARED: StaticCell<Shared> = StaticCell::new();
    let sd = Output::new(p.sd_cs, Level::High, OutputConfig::default());
    let cs = Output::new(p.cs, Level::High, OutputConfig::default());
    let mut dc = Flex::new(p.dc);
    dc.set_output_enable(false);
    dc.set_high();
    let spi = Spi::new(p.spi, Config::default().with_frequency(INIT))
        .unwrap()
        .with_sck(p.sck)
        .with_mosi(p.mosi)
        .with_miso(dc.peripheral_input());
    dc.apply_input_config(&InputConfig::default().with_pull(Pull::Up));
    let shared: &'static Shared = SHARED.init(Shared {
        bus: RefCell::new(spi),
        dc: RefCell::new(dc),
        rate: Cell::new(INIT),
    });
    let client = |pin, rate| Client {
        shared,
        device: RefCellDevice::new(&shared.bus, pin, Delay::new()).unwrap(),
        rate,
    };
    let card = Card::new(client(sd, INIT), Delay::new());
    let interface = SpiInterface::new(client(cs, LCD), Dc(&shared.dc), BUFFER.init([0; 1024]));
    let lcd = mipidsi::Builder::new(ILI9342CRgb565, interface)
        .color_order(ColorOrder::Bgr)
        .invert_colors(ColorInversion::Inverted)
        .init(&mut Delay::new())
        .unwrap();
    (lcd, card)
}
