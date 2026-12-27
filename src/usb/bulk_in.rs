//! Batch full-size MSC READ packets on the CoreS3's dedicated OTG IN FIFO.
//! Descriptors and short packets still use the driver's 64-byte packet size.
use core::future::{Future, poll_fn};
use core::pin::pin;
use core::task::Poll;
use embassy_usb::driver::{EndpointError, EndpointIn};
use embassy_usb_synopsys_otg::otg_v1::{Otg, regs::Fifo};
use esp_hal::peripherals::USB_FS;

use super::transfer::MAX_PACKET;

// Queue a sector in one transfer. Pushing all eight packets into the
// FIFO at once caused host timeouts on CoreS3. Refill after TXFE instead.
const PACKETS: u16 = 8;
const BYTES: usize = PACKETS as usize * MAX_PACKET;
const INITIAL: usize = 6 * MAX_PACKET;
const FIFO_DEPTH: u16 = (INITIAL / 4) as u16;
const REFILL_WORDS: u16 = ((BYTES - INITIAL) / 4) as u16;
const FIFO_WORDS: u16 = 256; // ESP32-S3 USB_FS

fn registers() -> Otg {
    // SAFETY: the USB driver owns USB_FS for the entire lifetime of these
    // callbacks. Only touch the dedicated MSC IN FIFO while it is idle.
    unsafe { Otg::from_ptr(USB_FS::PTR.cast_mut().cast()) }
}

pub(super) struct ReadFifo(pub usize);

impl embassy_usb::Handler for ReadFifo {
    fn reset(&mut self) {
        // Embassy rebuilds the FIFO layout at each USB reset. Before configuration
        // move just this FIFO into unused space. Enabling the endpoint flushes it.
        let r = registers();
        let ep = self.0;
        critical_section::with(|_| {
            let control = r.diepctl(ep).read();
            if control.usbaep() || control.txfnum() as usize != ep {
                return;
            }
            let ep0 = r.dieptxf0().read();
            let mut end = ep0.sa().saturating_add(ep0.fd());
            // esp-hal's USB_FS driver has seven endpoint slots including EP0.
            for i in 1..7 {
                if i != ep && r.diepctl(i).read().txfnum() as usize == i {
                    let fifo = r.dieptxf(i - 1).read();
                    end = end.max(fifo.sa().saturating_add(fifo.fd()));
                }
            }
            if end > FIFO_WORDS - FIFO_DEPTH {
                return;
            }
            r.dieptxf(ep - 1).write(|w| {
                w.set_sa(FIFO_WORDS - FIFO_DEPTH);
                w.set_fd(FIFO_DEPTH);
            });
        });
    }
}

pub(super) async fn send(ep: &mut impl EndpointIn, data: &[u8]) -> Result<(), EndpointError> {
    let resets = &super::HOST.stats.bus_resets;
    let generation = resets.load(core::sync::atomic::Ordering::Relaxed);
    let index = ep.info().addr.index();
    let r = registers();
    let mut remaining = data;
    let fifo = r.dieptxf(index - 1).read();
    let batched = fifo.fd() == FIFO_DEPTH && fifo.sa() == FIFO_WORDS - FIFO_DEPTH;
    while batched && remaining.len() >= BYTES {
        // The Synopsys driver registers the IN interrupt waker before checking
        // USBAEP in wait_enabled. Register before testing EPENA to avoid missing
        // completion of the preceding transfer. Never spin while waiting for USB.
        let queued = poll_fn(|cx| {
            if resets.load(core::sync::atomic::Ordering::Relaxed) != generation
                || pin!(ep.wait_enabled()).poll(cx).is_pending()
            {
                return Poll::Ready(Err(EndpointError::Disabled));
            }
            if r.diepctl(index).read().epena() {
                return Poll::Pending;
            }
            if r.dtxfsts(index).read().ineptfsav() < FIFO_DEPTH {
                return Poll::Ready(Ok(false));
            }
            // As in the OTG driver, FIFO writes must not be interrupted by
            // other accesses to the USB registers. Only complete packets here.
            critical_section::with(|_| {
                r.dieptsiz(index).write(|w| {
                    w.set_mcnt(1);
                    w.set_pktcnt(PACKETS);
                    w.set_xfrsiz(BYTES as u32);
                });
                r.diepctl(index).modify(|w| {
                    w.set_cnak(true);
                    w.set_epena(true);
                });
                let tx = r.fifo(index);
                for word in remaining[..INITIAL].as_chunks::<4>().0 {
                    tx.write_value(Fifo(u32::from_le_bytes(*word)));
                }
            });
            Poll::Ready(Ok(true))
        })
        .await?;
        if !queued {
            break;
        }
        // The driver clears the FIFO-empty mask and wakes the registered
        // IN task. Keep EPENA set across both writes to the same transfer.
        poll_fn(|cx| {
            if resets.load(core::sync::atomic::Ordering::Relaxed) != generation
                || pin!(ep.wait_enabled()).poll(cx).is_pending()
                || !r.diepctl(index).read().epena()
            {
                return Poll::Ready(Err(EndpointError::Disabled));
            }
            if r.dtxfsts(index).read().ineptfsav() < REFILL_WORDS {
                critical_section::with(|_| {
                    r.diepempmsk()
                        .modify(|w| w.set_ineptxfem(w.ineptxfem() | (1 << index)));
                });
                return Poll::Pending;
            }
            critical_section::with(|_| {
                let tx = r.fifo(index);
                for word in remaining[INITIAL..BYTES].as_chunks::<4>().0 {
                    tx.write_value(Fifo(u32::from_le_bytes(*word)));
                }
            });
            Poll::Ready(Ok(()))
        })
        .await?;
        remaining = &remaining[BYTES..];
    }
    for packet in remaining.chunks(MAX_PACKET) {
        ep.write(packet).await?;
    }
    Ok(())
}
