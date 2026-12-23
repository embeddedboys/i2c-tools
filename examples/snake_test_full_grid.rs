//! Fill the populated LEDs in I2C address order for a hardware display test.
#![no_std]
#![no_main]

use embassy_executor::Spawner;
use i2c_tools::{COLS, Fb, I2C_ADDRESS_MAX, I2C_ADDRESS_MIN, LedMatrix, ROWS, address_to_position};
use panic_halt as _;

const SCANS_PER_LED: u32 = 18;
const SCANS_PER_BLINK_HALF: u32 = 125;

#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let p = ch32_hal::init(config);

    let mut led = LedMatrix::new(p);
    let mut filled: Fb = [[false; COLS]; ROWS];
    let blank: Fb = [[false; COLS]; ROWS];

    for (row, col) in (I2C_ADDRESS_MIN..=I2C_ADDRESS_MAX).filter_map(address_to_position) {
        filled[row][col] = true;
        led.scan(&filled, SCANS_PER_LED).await;
    }

    loop {
        led.scan(&blank, SCANS_PER_BLINK_HALF).await;
        led.scan(&filled, SCANS_PER_BLINK_HALF).await;
    }
}
