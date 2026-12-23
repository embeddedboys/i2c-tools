#![no_std]
#![no_main]

#[path = "pixel-sand/scene.rs"]
mod scene;

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant};
use i2c_tools::LedMatrix;
use panic_halt as _;

const STEP: Duration = Duration::from_millis(72);

#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let mut led = LedMatrix::new(ch32_hal::init(config));
    let mut sand = scene::Sand::new(0x9287_EB51);
    let mut next_step = Instant::now();

    loop {
        let now = Instant::now();
        if now >= next_step {
            sand.step();
            next_step = now + STEP;
        }
        led.scan_brightness(sand.frame()).await;
    }
}
