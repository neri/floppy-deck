use embedded_hal_bus::spi::ExclusiveDevice;
use esp_hal::{
    Blocking,
    delay::Delay,
    gpio::{Level, Output, OutputConfig},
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

type Device = ExclusiveDevice<Spi<'static, Blocking>, Output<'static>, Delay>;
pub type Lcd = mipidsi::Display<
    SpiInterface<'static, Device, Output<'static>>,
    ILI9342CRgb565,
    mipidsi::NoResetPin,
>;
pub struct Pins {
    pub spi: SPI2<'static>,
    pub cs: GPIO3<'static>,
    pub sd_cs: GPIO4<'static>,
    pub dc: GPIO35<'static>,
    pub sck: GPIO36<'static>,
    pub mosi: GPIO37<'static>,
}

// GPIO35 doubles as SD MISO. Keep the card deselected for the LCD's lifetime.
pub fn init(p: Pins) -> (Lcd, Output<'static>) {
    static BUFFER: StaticCell<[u8; 1024]> = StaticCell::new();
    let sd = Output::new(p.sd_cs, Level::High, OutputConfig::default());
    let cs = Output::new(p.cs, Level::High, OutputConfig::default());
    let dc = Output::new(p.dc, Level::High, OutputConfig::default());
    let spi = Spi::new(p.spi, Config::default().with_frequency(Rate::from_mhz(40)))
        .unwrap()
        .with_sck(p.sck)
        .with_mosi(p.mosi);
    let dev = ExclusiveDevice::new(spi, cs, Delay::new()).unwrap();
    let interface = SpiInterface::new(dev, dc, BUFFER.init([0; 1024]));
    let lcd = mipidsi::Builder::new(ILI9342CRgb565, interface)
        .color_order(ColorOrder::Bgr)
        .invert_colors(ColorInversion::Inverted)
        .init(&mut Delay::new())
        .unwrap();
    (lcd, sd)
}
