# Floppy Deck

Firmware that turns an M5Stack CoreS3 into a USB floppy drive emulator.

![Floppy Deck](docs/images/drive-sky.png)

## Quick start

1. Prepare a microSD card with an MBR partition table and a FAT16, FAT32, or exFAT first partition.
2. Create a `FLOPPY` folder at the root of that partition. Copy only raw, headerless floppy images into it. Floppy Deck recognizes 720 KB (737,280 bytes), PC-98 1.25 MB (1,261,568 bytes), and 1.44 MB (1,474,560 bytes) by file size. Any extension works, including no extension.
3. Insert the card into the CoreS3, [flash the firmware](#build-and-flash), and connect the CoreS3 to your PC over USB.
4. Tap **Files**, select an image, then tap **Insert**. On FAT16 and FAT32, tap **+** in **Files** to create a blank FAT12 disk. On exFAT, copy blank images from your PC.

## Touch controls

- **Files** opens the image browser. Select another image and tap **Insert** to swap disks.
- **R/W** and **RO** show the current write protection setting. Tap the button to switch between read/write and read-only access. On exFAT, select **RO** to protect an image because Floppy Deck ignores the file’s read-only attribute.
- **Eject** removes the current image from the virtual drive.
- Tap the disk name to view boot sector information.
- Open the menu in the upper right to change the theme, sound volume, or drive speed. The light theme returns on restart.

Floppy Deck waits for active USB transfers to finish. If the PC has written to the disk, safely eject it on the PC before swapping images or restarting the CoreS3. The PC may still have pending writes.

## SD reader mode

**SD reader mode is intended for occasional maintenance**, such as adding a few images or editing `FLPDECK.CFG`. The CoreS3 is limited to [USB Full Speed](https://docs.espressif.com/projects/esp-iot-solution/en/latest/usb/usb_overview/usb_otg.html) (12 Mbps before overhead), so transfers are much slower than with a typical USB card reader. Use a dedicated reader for everyday use or large transfers.

To copy images without removing the card, tap **Menu → SD reader → Restart**. The PC can now read and write the entire microSD card. When finished, safely eject the card on the PC, then tap **Back → Restart** on the CoreS3 to return to floppy mode.

## Configuration

Floppy Deck reads `FLPDECK.CFG` from the root of the first partition. If the file is missing, the firmware starts with defaults. Use one `key=value` pair per line.

- On **FAT16 and FAT32**, Floppy Deck creates the file on the first save.
- On **exFAT**, create `FLPDECK.CFG` on your PC before saving settings or the last image path. Add a final line starting with `#` and pad it with spaces to bring the file to 1,024 bytes, or 4,096 bytes for long paths. If the file is missing or too small, changes last only until the card is reloaded.

By default, Floppy Deck looks in `/FLOPPY` and reinserts the last image at startup. Set `image_dir` to change the folder or `auto_mount=0` to start with an empty drive. The device also saves `write_protect`, `volume` (0–3), and `speed_emulation`.

### USB settings

The default USB mode is `ufi-cbi`. Other options are `ufi-bot` and `scsi`. Restart the CoreS3 after changing USB settings.

The following example uses TEAC drive IDs for local testing with the standard firmware build. Floppy Deck has been tested on Windows with an exFAT card. Drive letter `A:` is not guaranteed.

```ini
usb_mode=ufi-cbi
usb_vid=0x0644
usb_pid=0x0000
```

The default USB IDs for floppy mode (`1209:0001`) and SD reader mode (`1209:0002`) are for testing only.

## Build and flash

Install the ESP32-S3 Rust toolchain with `espup`, plus `espflash`, Python 3, and `pyserial`.

Connect the CoreS3 over USB. For the first flash, press and hold **RESET** to enter download mode. If Floppy Deck is already running, tap **Menu → Download → Reboot** instead. Keep the USB cable connected while **DOWNLOAD MODE** is displayed.

From the repository root, run the following commands to build and flash the standard firmware.

```sh
source ~/export-esp.sh
cargo run --release --locked
```

For a development build with a USB serial console for logs and reboot commands, use `cargo run --release --locked --features dev-cdc` instead.

See the [hardware guide](docs/HARDWARE.md) and [design notes](docs/DESIGN.md) for more details in Japanese.

## License

Floppy Deck is distributed under the [MIT License](LICENSE). The bundled [Inter font](src/ui/assets/Inter-LICENSE.txt) and [Tabler icons](src/ui/assets/Tabler-LICENSE.txt) are covered by their respective licenses.
