# i2c-tools USB loader

See the [project README](../README.md#type-c-updates-with-the-project-loader)
for installation and update commands. The loader uses the CH32V203C8T6 USBFS
port on PB6 and PB7 and handles full-speed device enumeration on endpoint zero.

## Protocol version 1

Use vendor control transfers to the device on endpoint zero. Set `wIndex` to
zero for all requests. Multibyte numbers are little-endian.

| Request | USB direction and type | `bRequest` | `wValue` | Data |
| --- | --- | --- | --- | --- |
| INFO | `0xc0` | 1 | 0 | 16-byte reply with `I2CL`, 16-bit protocol version, 16-bit flags, 32-bit app base, and 32-bit capacity. Flag bit 0 means a valid app. |
| BEGIN | `0x40` | 2 | 0 | 32-bit image length, then 32-bit CRC-32 of the image. |
| WRITE | `0x40` | 3 | Byte offset from app base | 64 bytes, except the final packet can be shorter. Send offsets in order starting at zero. |
| FINISH | `0x40` | 4 | 0 | No data. The loader reads back the image from Flash and writes the boot record. |
| REBOOT | `0x40` | 5 | 0 | No data. The loader acknowledges the request, disconnects USB and starts the app. |

The loader sends a USB stall for a rejected request. Restart failed uploads
from BEGIN. The loader erases the boot record before touching the application
pages. After a complete upload passes readback, it saves the image length and
CRC at `0x0800f004` and `0x0800f008`. It writes the marker `I2C1` last, at
`0x0800f000`. Startup checks both the record and the full app image.

The host `.i2capp` file starts with a 16-byte header containing `I2CA`, a
32-bit load address, a 32-bit image length and a 32-bit CRC. The header stays on
the host. The rest is the Flash image including the load copy of the SRAM
interrupt table. Both header and boot record use the ZIP/zlib CRC-32 variant.

## Host tests

Run from the repository root. These tests simulate Flash and USB transfers.

```bash
mkdir -p target
rustc --edition 2024 --test loader/src/update.rs -o target/usb-update-tests
./target/usb-update-tests
python3 -B -m unittest discover -s tests
```
