#![no_std]
#![no_main]

use ch32_hal::gpio::{Level, Output, Speed};
use ch32_hal::i2c::{Config, I2c};
use embassy_executor::Spawner;
use embassy_time::Timer;
use i2c_tools::{I2C_ADDRESS_MAX, I2C_ADDRESS_MIN, address_to_position};
use panic_halt as _;

#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let p = ch32_hal::init(config);

    let mut i2c = I2c::new_blocking(
        p.I2C1,
        p.PB8,
        p.PB9,
        ch32_hal::time::Hertz(400_000),
        Config::default(),
    );

    let mut columns = [
        Output::new(p.PB5, Level::Low, Speed::Low),
        Output::new(p.PB4, Level::Low, Speed::Low),
        Output::new(p.PB3, Level::Low, Speed::Low),
        Output::new(p.PA15, Level::Low, Speed::Low),
        Output::new(p.PA0, Level::Low, Speed::Low),
        Output::new(p.PA1, Level::Low, Speed::Low),
        Output::new(p.PA12, Level::Low, Speed::Low),
        Output::new(p.PA11, Level::Low, Speed::Low),
        Output::new(p.PA10, Level::Low, Speed::Low),
        Output::new(p.PA9, Level::Low, Speed::Low),
        Output::new(p.PA8, Level::Low, Speed::Low),
        Output::new(p.PB15, Level::Low, Speed::Low),
        Output::new(p.PB14, Level::Low, Speed::Low),
        Output::new(p.PB13, Level::Low, Speed::Low),
        Output::new(p.PB12, Level::Low, Speed::Low),
        Output::new(p.PB11, Level::Low, Speed::Low),
    ];

    let mut rows = [
        Output::new(p.PA3, Level::Low, Speed::Low),
        Output::new(p.PA4, Level::Low, Speed::Low),
        Output::new(p.PA5, Level::Low, Speed::Low),
        Output::new(p.PA6, Level::Low, Speed::Low),
        Output::new(p.PA7, Level::Low, Speed::Low),
        Output::new(p.PB0, Level::Low, Speed::Low),
        Output::new(p.PB1, Level::Low, Speed::Low),
        Output::new(p.PB10, Level::Low, Speed::Low),
    ];
    rows.reverse();

    loop {
        // Probe the address only, without sending data into a device register.
        let found_position = (I2C_ADDRESS_MIN..=I2C_ADDRESS_MAX)
            .find(|&address| i2c.blocking_write(address, &[]).is_ok())
            .and_then(address_to_position);

        if let Some((row, col)) = found_position {
            rows[row].set_high();
            columns[col].set_high();
            Timer::after_millis(500).await;
            columns[col].set_low();
            Timer::after_millis(500).await;
            rows[row].set_low();
        } else {
            Timer::after_millis(500).await;
        }
    }
}
