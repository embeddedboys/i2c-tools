/// Number of columns in the I2C address grid.
pub const COLS: usize = 16;
/// Number of rows in the I2C address grid.
pub const ROWS: usize = 8;

/// First address with a physical LED. Addresses 0x00 through 0x07 are reserved.
pub const I2C_ADDRESS_MIN: u8 = 0x08;
/// Last address with a physical LED. Addresses 0x78 through 0x7f are reserved.
pub const I2C_ADDRESS_MAX: u8 = 0x77;

/// Number of LEDs fitted on the board.
pub const VALID_LED_COUNT: usize = I2C_ADDRESS_MAX as usize - I2C_ADDRESS_MIN as usize + 1;

/// Framebuffer matching the full 7-bit address grid, including unpopulated positions.
pub type Fb = [[bool; COLS]; ROWS];

/// Return whether the given address has a physical LED.
#[inline]
pub const fn address_has_led(address: u8) -> bool {
    address >= I2C_ADDRESS_MIN && address <= I2C_ADDRESS_MAX
}

/// Convert a populated address to a zero-based (row, column) pair.
#[inline]
pub const fn address_to_position(address: u8) -> Option<(usize, usize)> {
    if address_has_led(address) {
        let index = address as usize;
        Some((index / COLS, index % COLS))
    } else {
        None
    }
}

/// Return whether a zero-based framebuffer position has a physical LED.
#[inline]
pub const fn led_exists(row: usize, col: usize) -> bool {
    row < ROWS && col < COLS && address_has_led((row * COLS + col) as u8)
}

const _: () = {
    assert!(COLS == 16 && ROWS == 8);
    assert!(VALID_LED_COUNT == 112);
    assert!(!led_exists(0, 7) && led_exists(0, 8));
    assert!(led_exists(7, 7) && !led_exists(7, 8));
};

#[cfg(all(test, not(target_os = "none")))]
mod tests {
    use super::*;

    #[test]
    fn address_maps_to_a_fitted_led_only_in_the_populated_range() {
        for address in 0..=u8::MAX {
            let fitted = (0x08..=0x77).contains(&address);
            let index = usize::from(address);
            assert_eq!(address_has_led(address), fitted, "address {address:#04x}");
            assert_eq!(
                address_to_position(address),
                fitted.then_some((index / 16, index % 16))
            );
        }
    }

    #[test]
    fn framebuffer_has_112_leds_and_two_empty_half_rows() {
        let mut count = 0;
        for row in 0..ROWS {
            for col in 0..COLS {
                let fitted = match row {
                    0 => col >= 8,
                    7 => col < 8,
                    _ => true,
                };
                assert_eq!(led_exists(row, col), fitted, "row {row}, column {col}");
                count += usize::from(fitted);
            }
        }
        assert_eq!(count, VALID_LED_COUNT);
        assert!(!led_exists(ROWS, 0));
        assert!(!led_exists(0, COLS));
        assert!(!led_exists(usize::MAX, usize::MAX));
    }
}
