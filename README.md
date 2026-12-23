# i2c-tools Business Card

> This project is inspired by [I2CDetect Business Card](https://hackaday.io/project/196148-i2cdetect-business-card).

In this project, we are using a RISC-V based CH32V203 MCU to scan the I2C bus. With a USB device controller, we can develop PC-side software to enable additional applications, such as `i2ctransfer`, and more.

### Physical LED layout

The 16-column, 8-row framebuffer follows the 7-bit address table shown by `i2cdetect`. The board has **112 fitted LEDs**.

| Address range | Fitted LEDs |
| --- | --- |
| `0x00..=0x07` | None (row 0, columns 0–7) |
| `0x08..=0x77` | 112 |
| `0x78..=0x7f` | None (row 7, columns 8–15) |

Rows and columns are zero-based. The shared layout in [src/led_layout.rs](src/led_layout.rs) provides `VALID_LED_COUNT` for capacity, `led_exists(row, col)` for usable positions and `address_to_position(address)` for address mapping. `LedMatrix::scan_once` skips the empty positions.

### TODO

- [x] Basic one-time scan
- [x] Continuous scan
- [ ] refactor and build leds lib
- [ ] PC-side software support
- [ ] linux usb to i2c adapter driver
- [ ] linux MFD (Multi-Function Device) driver (GPIO/I2C/SPI/UART)

### Build

install dependencies

```bash
rustup target add riscv32imc-unknown-none-elf

cargo install --locked wlink
```

```bash
cargo build -r
```

### Test the LED layout

The layout tests run on the host without a board.

```bash
mkdir -p target
rustc --edition 2024 --test src/led_layout.rs -o target/led-layout-tests
./target/led-layout-tests
```

### Flash firmware

#### WCH-Link

With a WCH-Link(E) probe connected to your target and then:

```bash
cargo run -r
```

#### Type-C updates with the project loader

The [loader](loader/) runs on the CH32V203C8T6 and uses the board's own Type-C
connector (D+ on PB7 and D− on PB6). The first installation needs WCH-Link.
Updates then use a USB data cable, Python 3.10 or later, and the libusb 1.0 runtime.

**First installation erases the existing firmware.** With WCH-Link connected,
build and install the loader in its own Cargo invocation.

```bash
cargo build --locked -r -p i2c-tools-loader
wlink flash --erase target/riscv32imc-unknown-none-elf/release/i2c-tools-loader
```

Build a USB update package. This example uses the all-on LED test.

```bash
cargo build --locked -r --features usb-app --example led-self-test --target-dir target/usb-app
python3 -m tools.pack_usb_app \
  target/usb-app/riscv32imc-unknown-none-elf/release/examples/led-self-test \
  target/led-self-test.i2capp
```

Connect the board's Type-C port to the computer and start the upload. If the
utility is waiting, press SW1 on the board. The loader waits four seconds on
each startup if an app is already installed and stays available if there is
no valid app. For a status check use `python3 tools/usb_loader.py info`.

```bash
python3 tools/usb_loader.py flash target/led-self-test.i2capp
```

The loader reads back and checks the app before starting it. If the transfer is
interrupted, reconnect or reset the board and run the same command again from
the start. An interrupted upload can erase the previous app. The loader stays
in its own Flash region so it can receive the replacement. A CRC catches
corruption. This development loader accepts unsigned firmware from the USB host.

The loader uses the shared [pid.codes development ID][pid-codes] `1209:0001`.
A distributed product needs an assigned USB identity. On Linux, install
[`70-i2c-tools-loader.rules`](70-i2c-tools-loader.rules) in `/etc/udev/rules.d/`
if the tool reports a USB permissions error. Reload the udev rules and reconnect
the board. The rule grants access to the active local user.

| Flash address | Size | Contents |
| --- | --- | --- |
| `0x08000000..0x08003000` | 12 KiB | Resident loader |
| `0x08003000..0x0800f000` | 48 KiB | Application |
| `0x0800f000..0x08010000` | 4 KiB | Image length, CRC, and validity marker |

Ranges exclude their upper address. USB applications use interrupt vectors in
SRAM. Always build the loader and the `usb-app` target separately. The regular
`cargo run -r` and `cargo run -r --example NAME` WCH-Link paths overwrite the
loader. Use the package workflow to keep it installed.

[pid-codes]: https://pid.codes/1209/0001/

### Run examples

See [examples](examples) for the full list. With the WCH-Link connected, use
`cargo run -r --example NAME` to build and flash an example.

| Example | What it shows |
| --- | --- |
| `rotating-cube` | A solid cube with three shades to separate the visible faces. |
| `pixel-sand` | Bright falling grains pile up, settle, and drain before the next round. |
| `rain-ripples` | Raindrops send out rings that spread and fade. |
| `maze-solver` | A new maze each round, with a bright explorer and a highlighted solution. |
| `led-self-test` | All 112 fitted LEDs stay lit so missing or dim LEDs are easy to spot. |
| `i2c-address-map` | A live map of responding I²C addresses. New devices briefly glow brighter. |

The animation and LED test examples need only the board. To try the I²C map,
connect a device to PB8 (SCL) and PB9 (SDA), with a common ground and the usual
I²C pull-ups. Use the board as the only bus master. The map sends an address and
checks for an acknowledgement without sending register data.

```bash
cargo run -r --example i2c-ssd1306
```

#### Rotating cube

A rotating solid cube uses different brightness levels for its top and two visible walls. The animation stays within the six complete LED rows and needs no extra hardware.

```bash
cargo run -r --example rotating-cube
```

To check the rendering on the host, run the scene tests.

```bash
mkdir -p target
rustc --edition 2024 --test examples/rotating-cube/scene.rs -o target/rotating-cube-tests
./target/rotating-cube-tests
```
