//! CoreS3 reset, SD supply, backlight, fuel gauge and speaker controls.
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

pub fn sd_power(bus: &mut Bus) -> Result<(), Error> {
    update(bus, AXP, 0x95, 0x1f, 28)?; // ALDO4, 3.3 V
    update(bus, AXP, 0x90, 8, 8)?;
    Delay::new().delay_millis(10);
    Ok(())
}

pub fn vbus_good(bus: &mut Bus) -> Result<bool, Error> {
    let mut status = [0];
    bus.write_read(AXP, &[0x00], &mut status)?;
    Ok(status[0] & (1 << 5) != 0)
}

pub fn shutdown(bus: &mut Bus) -> Result<(), Error> {
    // AXP2101 common configuration, software power-off.
    update(bus, AXP, 0x10, 1, 1)
}

pub fn battery(bus: &mut Bus) -> Option<u8> {
    let mut value = [0];
    bus.write_read(AXP, &[0], &mut value).ok()?;
    if value[0] & 8 == 0 {
        return None;
    }
    bus.write_read(AXP, &[0xa4], &mut value).ok()?;
    (value[0] <= 100).then_some(value[0])
}

// AW88298: 16 kHz, 16-bit stereo bus, no boost. See M5Unified CoreS3 speaker callback.
pub fn speaker(bus: &mut Bus) -> Result<(), Error> {
    update(bus, AW, 0x02, 4, 4)?;
    update(bus, AW, 0x04, 4, 0)?;
    Delay::new().delay_millis(10);
    for (reg, value) in [
        (0x61, 0x0673u16),
        (4, 0x4040),
        (5, 8),
        (6, 0x14c3),
        (0x0c, 0x0064),
    ] {
        let [hi, lo] = value.to_be_bytes();
        bus.write(0x36u8, &[reg, hi, lo])?;
    }
    Ok(())
}
