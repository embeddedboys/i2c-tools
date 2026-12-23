#![cfg_attr(not(test), no_std)]
#![cfg_attr(not(test), no_main)]

#[cfg(test)]
#[allow(dead_code)]
#[path = "../src/led_layout.rs"]
mod led_layout;

#[cfg(not(test))]
use i2c_tools::{COLS, ROWS, led_exists};
#[cfg(test)]
use led_layout::{COLS, ROWS, led_exists};

// Keep the same reduced duty cycle as the original all-on test pattern.
const TEST_BRIGHTNESS: u8 = 13;

fn all_on_frame() -> [[u8; COLS]; ROWS] {
    core::array::from_fn(|row| {
        core::array::from_fn(|col| {
            if led_exists(row, col) {
                TEST_BRIGHTNESS
            } else {
                0
            }
        })
    })
}

#[cfg(not(test))]
#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: embassy_executor::Spawner) -> ! {
    use i2c_tools::LedMatrix;
    use panic_halt as _;

    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let mut led = LedMatrix::new(ch32_hal::init(config));
    let frame = all_on_frame();

    loop {
        led.scan_brightness(&frame).await;
    }
}

#[cfg(test)]
#[test]
fn all_on_frame_lights_exactly_the_fitted_leds() {
    let frame = all_on_frame();
    assert_eq!(
        frame.iter().flatten().filter(|&&level| level != 0).count(),
        led_layout::VALID_LED_COUNT
    );
    for (row, levels) in frame.iter().enumerate() {
        for (col, &level) in levels.iter().enumerate() {
            assert_eq!(
                level,
                if led_exists(row, col) {
                    TEST_BRIGHTNESS
                } else {
                    0
                }
            );
        }
    }
}
