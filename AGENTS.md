# LED layout

The 16 by 8 framebuffer mirrors the 7-bit I2C address table. The board has 112 LEDs at addresses `0x08..=0x77`. Addresses `0x00..=0x07` and `0x78..=0x7f` have no LED fitted. In zero-based coordinates, these are row 0 columns 0–7 and row 7 columns 8–15.

Use `VALID_LED_COUNT` for the number of usable cells, `address_to_position(address)` to map an address, and `led_exists(row, col)` for placement, movement and simulation. `COLS * ROWS` gives the size of the framebuffer. Keep LED geometry in [src/led_layout.rs](src/led_layout.rs).
