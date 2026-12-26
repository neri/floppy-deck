//! Only change the LCD and touch controls. Keep other rails and expansion outputs intact.
use super::Bus;
use esp_hal::{delay::Delay, i2c::master::Error};

const AXP: u8 = 0x34;
const AW: u8 = 0x58;
const TOUCH_RST: u8 = 1;
const LCD_RST: u8 = 2;
const DLDO1: u8 = 0x80;

fn update(bus: &mut Bus, addr: u8, reg: u8, mask: u8, value: u8) -> Result<(), Error> {
    let mut old = [0];
    bus.write_read(addr, &[reg], &mut old)?;
    bus.write(addr, &[reg, (old[0] & !mask) | (value & mask)])
}

pub fn reset(bus: &mut Bus) -> Result<(), Error> {
    let mut id = [0];
    bus.write_read(AW, &[0x10], &mut id)?;
    assert_eq!(id[0], 0x23, "AW9523B not detected");
    update(bus, AXP, 0x90, DLDO1, 0)?;
    // AW9523B output latches, GPIO mode and direction, P0.0 and P1.1.
    for (port, mask) in [(0, TOUCH_RST), (1, LCD_RST)] {
        update(bus, AW, 0x02 + port, mask, 0)?;
        update(bus, AW, 0x12 + port, mask, mask)?;
        update(bus, AW, 0x04 + port, mask, 0)?;
    }
    update(bus, AW, 0x11, 0x10, 0x10)?; // P0 push-pull
    Delay::new().delay_millis(20);
    update(bus, AW, 0x02, TOUCH_RST, TOUCH_RST)?;
    update(bus, AW, 0x03, LCD_RST, LCD_RST)?;
    Delay::new().delay_millis(150);
    Ok(())
}

pub fn backlight(bus: &mut Bus) -> Result<(), Error> {
    bus.write(AXP, &[0x99, 22])?; // DLDO1 2.7 V
    update(bus, AXP, 0x90, DLDO1, DLDO1)
}
