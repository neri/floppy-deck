//! The LCD and SD slot share SPI2. GPIO35 is LCD D/C **and** SD MISO.
//! Both clients run on the same executor. Never yield inside a transaction.
use core::cell::{Cell, RefCell};
use embedded_hal::spi::{ErrorType, Operation, SpiBus, SpiDevice};
use embedded_hal_bus::spi::RefCellDevice;
use esp_hal::{
    Blocking,
    delay::Delay,
    gpio::{Flex, InputConfig, Level, Output, OutputConfig, Pull},
    peripherals::{DMA_CH1, GPIO3, GPIO4, GPIO35, GPIO36, GPIO37, SPI2},
    spi::master::{Config, Spi, SpiDma},
    time::Rate,
};
use mipidsi::{
    interface::SpiInterface,
    models::ILI9342CRgb565,
    options::{ColorInversion, ColorOrder},
};
use static_cell::StaticCell;

// LCD and high-speed SD share a clock rate but require different pin and DMA settings.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Lcd,
    Init,
    Sd,
    HighSpeed,
}

impl Target {
    fn config(self) -> Config {
        let rate = match self {
            Self::Init => Rate::from_khz(400),
            Self::Sd => Rate::from_mhz(20),
            Self::HighSpeed | Self::Lcd => Rate::from_mhz(40),
        };
        // Each SD sector payload is transferred separately, even in a multi-block read.
        let threshold = match self {
            Self::Sd | Self::HighSpeed => embedded_sdmmc::Block::LEN,
            Self::Lcd | Self::Init => usize::MAX,
        };
        Config::default()
            .with_frequency(rate)
            .with_min_async_transfer_size(threshold)
    }
}

type Bus = SpiDma<'static, Blocking>;
type Device = RefCellDevice<'static, Bus, Output<'static>, Delay>;
type Pin = RefCell<Flex<'static>>;
pub type Lcd =
    mipidsi::Display<SpiInterface<'static, Client, Dc>, ILI9342CRgb565, mipidsi::NoResetPin>;
pub type Card = embedded_sdmmc::SdCard<Client, Delay>;

pub struct Pins {
    pub dma: DMA_CH1<'static>,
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
    target: Cell<Target>,
}
pub struct Client {
    shared: &'static Shared,
    device: Device,
    target: Target,
}
impl Client {
    fn select(&self) {
        let s = self.shared;
        if s.target.get() == self.target {
            return;
        }
        let mut spi = s.bus.borrow_mut();
        if self.target == Target::Lcd {
            // Give SD eight trailing clocks with both CS high before driving MISO.
            SpiBus::write(&mut *spi, &[0xff]).unwrap();
            SpiBus::flush(&mut *spi).unwrap();
        }
        spi.apply_config(&self.target.config()).unwrap();
        s.target.set(self.target);
    }
    pub(super) fn clocks(&mut self) {
        self.target = Target::Init;
        self.select();
        let mut spi = self.shared.bus.borrow_mut();
        SpiBus::write(&mut *spi, &[0xff; 10]).unwrap();
        SpiBus::flush(&mut *spi).unwrap();
    }
    pub(super) fn set_sd_speed(&mut self, high: bool) {
        self.target = if high { Target::HighSpeed } else { Target::Sd };
    }
}
impl ErrorType for Client {
    type Error = <Device as ErrorType>::Error;
}
impl SpiDevice for Client {
    fn transaction(&mut self, ops: &mut [Operation<'_, u8>]) -> Result<(), Self::Error> {
        self.select();
        if self.target != Target::Lcd {
            // embedded-sdmmc reads each sector with one full-duplex operation.
            // DMA in both directions on PSRAM can starve SPI2's TX FIFO at 40 MHz.
            // Keep the DMA buffer on the internal RAM stack, including the dummy TX bytes.
            if self.target == Target::HighSpeed
                && let [Operation::TransferInPlace(bytes)] = ops
                && bytes.len() == embedded_sdmmc::Block::LEN
            {
                let mut sector = [0; embedded_sdmmc::Block::LEN];
                sector.copy_from_slice(bytes);
                self.device.transfer_in_place(&mut sector)?;
                bytes.copy_from_slice(&sector);
                return Ok(());
            }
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
    let spi = Spi::new(p.spi, Target::Init.config())
        .unwrap()
        .with_sck(p.sck)
        .with_mosi(p.mosi)
        .with_miso(dc.peripheral_input())
        .with_dma(p.dma);
    dc.apply_input_config(&InputConfig::default().with_pull(Pull::Up));
    let shared: &'static Shared = SHARED.init(Shared {
        bus: RefCell::new(spi),
        dc: RefCell::new(dc),
        target: Cell::new(Target::Init),
    });
    let client = |pin, target| Client {
        shared,
        device: RefCellDevice::new(&shared.bus, pin, Delay::new()).unwrap(),
        target,
    };
    let card = Card::new(client(sd, Target::Init), Delay::new());
    let interface = SpiInterface::new(
        client(cs, Target::Lcd),
        Dc(&shared.dc),
        BUFFER.init([0; 1024]),
    );
    let lcd = mipidsi::Builder::new(ILI9342CRgb565, interface)
        .color_order(ColorOrder::Bgr)
        .invert_colors(ColorInversion::Inverted)
        .init(&mut Delay::new())
        .unwrap();
    (lcd, card)
}
