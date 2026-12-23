#![no_std]
#![no_main]

#[path = "rotating-cube/scene.rs"]
mod scene;

use embassy_executor::Spawner;
use embassy_time::Instant;
use i2c_tools::{LedMatrix, MAX_BRIGHTNESS};
use panic_halt as _;

const FRAME_MS: u64 = 32;

#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let mut led = LedMatrix::new(ch32_hal::init(config));

    let start = Instant::now();
    let mut frame_number = 0;
    let mut frame = scene::render(0, MAX_BRIGHTNESS);
    loop {
        led.scan_brightness(&frame).await;

        let next_frame = start.elapsed().as_millis() / FRAME_MS;
        if next_frame != frame_number {
            frame_number = next_frame;
            let phase = (frame_number * FRAME_MS % u64::from(scene::LOOP_MS)) as u32;
            frame = scene::render(phase, MAX_BRIGHTNESS);
        }
    }
}
