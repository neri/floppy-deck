//! FT6336U, single contact in native landscape coordinates.
use super::Bus;
use esp_hal::i2c::master::Error;

pub fn read(bus: &mut Bus) -> Result<Option<(u16, u16)>, Error> {
    let mut b = [0; 5];
    bus.write_read(0x38u8, &[2], &mut b)?;
    let x = u16::from_be_bytes([b[1] & 15, b[2]]);
    let y = u16::from_be_bytes([b[3] & 15, b[4]]);
    Ok((b[0] & 15 == 1 && x < 320 && y < 240).then_some((x, y)))
}
