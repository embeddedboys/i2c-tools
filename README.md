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
rustup target add riscv32imac-unknown-none-elf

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

With a WCH-Link(E) probe connected to your target and then:

```bash
cargo run -r
```

### Run examples

see examples dir

```bash
cargo run -r --example i2c-ssd1306
```
