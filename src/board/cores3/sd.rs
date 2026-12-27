//! CID checks leave an initialized card alone. Recovery requires an idle USB data path.
use super::display::Card;
use embedded_hal::spi::SpiDevice;
use embedded_sdmmc::embedded_sdmmc_types::sdcard::{crc7, crc16};
use embedded_sdmmc::{Block, BlockDevice, BlockIdx};

pub fn initialize(card: &Card) -> Option<u32> {
    let blocks = initialize_slow(card)?;
    if enable_high_speed(card) {
        log::info!("SD High Speed: 40 MHz");
        return Some(blocks);
    }
    // A truncated CMD6 reply can leave the card in a data transfer.
    // Restart in SPI mode before using the default clock.
    let blocks = initialize_slow(card)?;
    card.spi(|dev| dev.set_sd_speed(false));
    log::info!("SD default clock: 20 MHz");
    Some(blocks)
}

fn initialize_slow(card: &Card) -> Option<u32> {
    card.mark_card_uninit();
    if !probe(card) {
        // A warm reboot may have interrupted CMD18 without cycling SD power.
        stop_read(card);
        if !probe(card) {
            log::warn!("SD did not enter idle state");
            return None;
        }
    }
    u32::try_from(card.num_bytes().ok()? / 512).ok()
}

/// Card identification register (CID). It holds the card's serial number, so it tells cards apart.
pub type Cid = [u8; 16];

/// Bytes to clock after a command while waiting for R1 (N_CR is at most 8 bytes).
const R1_WINDOW: usize = 8;
/// Bytes to clock while waiting for the CID data token. N_CX is at most 8 bytes; leave headroom.
const TOKEN_WINDOW: usize = 32;
const DATA_START_BLOCK: u8 = 0xFE;

/// Whether a card answers CMD0 (GO_IDLE_STATE). Used to notice insertion; there is no card-detect pin.
///
/// Runs at the init clock and leaves the card in the idle state, so call this only while no card is
/// mounted. With no card, MISO stays high and this returns false after about 0.5ms (unlike the
/// library's init, which retries for seconds).
fn probe(card: &Card) -> bool {
    card.spi(|dev| {
        dev.clocks();
        let mut buf = [0xFF; 6 + R1_WINDOW];
        buf[..6].copy_from_slice(&command(0, 0));
        let ok = SpiDevice::transfer_in_place(dev, &mut buf).is_ok();
        // R1 = idle state only (a stuck-low MISO reads 0x00 and does not count)
        ok && r1(&buf[6..]) == Some(0x01)
    })
}

/// CMD6 group 1, function 1. Leave the other five groups unchanged.
/// Check support before switching, then check the selected function at 400 kHz.
fn enable_high_speed(card: &Card) -> bool {
    const CHECK: u32 = 0x00ff_fff1;
    const SWITCH: u32 = CHECK | (1 << 31);
    let Some(status) = read_register::<64>(card, 6, CHECK) else {
        return false;
    };
    // Version 1 of the status includes a busy mask for each function group.
    if status[13] & 2 == 0 || (status[17] == 1 && status[29] & 2 != 0) {
        return false;
    }
    if !matches!(read_register::<64>(card, 6, SWITCH), Some(s) if s[16] & 0x0f == 1) {
        return false;
    }

    // Test both the short CPU path and a CRC-checked DMA read before mounting.
    card.spi(|dev| dev.set_sd_speed(true));
    if read_cid(card).is_some() && card.read(&mut [Block::new()], BlockIdx(0)).is_ok() {
        return true;
    }
    log::warn!("SD 40 MHz read failed, reverting to 20 MHz");
    false
}

pub fn read_cid(card: &Card) -> Option<Cid> {
    read_register(card, 10, 0)
}

/// A failed CMD18 may return from embedded-sdmmc before CMD12. Stop the
/// stream at the slower clock, then require a valid CID before reusing LBAs.
/// Called between USB commands with no open files. If CMD12 alone fails,
/// reinitialize the SPI card and verify its identity before resuming.
pub fn recover_cache_read(card: &Card, expected: Cid) -> bool {
    card.spi(|dev| dev.set_sd_speed(false));
    stop_read(card);
    if let Some(cid) = read_cid(card) {
        return cid == expected;
    }
    log::warn!("SD stream unresponsive, restarting at default speed");
    if initialize_slow(card).is_none() {
        return false;
    }
    card.spi(|dev| dev.set_sd_speed(false));
    read_cid(card) == Some(expected)
}

fn stop_read(card: &Card) -> bool {
    card.spi(|dev| {
        let mut stop = [0xff; 6 + 1 + R1_WINDOW + 32];
        stop[..6].copy_from_slice(&command(12, 0));
        // CMD12 has a stuff byte before R1 and may hold MISO low afterwards.
        // A single-block read may already be idle, so validate with CMD10.
        dev.transfer_in_place(&mut stop).is_ok()
    })
}

/// Read the R1 response, data token, payload and CRC with CS held low.
/// Leave at least eight clocks after the CRC before changing the SPI clock.
fn read_register<const N: usize>(card: &Card, index: u8, arg: u32) -> Option<[u8; N]> {
    card.spi(|dev| {
        let mut storage = [0xFF; 7 + R1_WINDOW + TOKEN_WINDOW + 64 + 2 + 1];
        let buf = &mut storage[..7 + R1_WINDOW + TOKEN_WINDOW + N + 2 + 1];
        buf[1..7].copy_from_slice(&command(index, arg));
        dev.transfer_in_place(buf).ok()?;
        let rest = &buf[7..];
        let r1_at = rest[..R1_WINDOW].iter().position(|&b| b & 0x80 == 0)?;
        if rest[r1_at] != 0 {
            return None;
        }
        let after = &rest[r1_at + 1..];
        let token = after[..TOKEN_WINDOW].iter().position(|&b| b != 0xFF)?;
        if after[token] != DATA_START_BLOCK {
            return None;
        }
        let (data, crc) = after[token + 1..].split_at(N);
        if crc16(data) != u16::from_be_bytes([crc[0], crc[1]]) {
            return None;
        }
        data.try_into().ok()
    })
}

/// A 6-byte SPI-mode command frame. The CRC is always valid because the driver turns CRC checking on.
fn command(index: u8, arg: u32) -> [u8; 6] {
    let a = arg.to_be_bytes();
    let mut frame = [0x40 | index, a[0], a[1], a[2], a[3], 0];
    frame[5] = (crc7(&frame[..5]) << 1) | 1;
    frame
}

/// The first R1 response (a byte with the top bit clear) in `window`.
fn r1(window: &[u8]) -> Option<u8> {
    window.iter().copied().find(|&b| b & 0x80 == 0)
}
