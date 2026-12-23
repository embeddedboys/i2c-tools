#![no_std]
#![no_main]

#[path = "maze-solver/maze.rs"]
mod maze;

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant};
use i2c_tools::{LedMatrix, Rng};
use maze::Maze;
use panic_halt as _;

const PREVIEW_MS: u64 = 650;
const STEP_MS: u64 = 105;
const SOLVED_MS: u64 = 1800;

#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let mut leds = LedMatrix::new(ch32_hal::init(config));
    let mut rng = Rng(0xC4BA_A512);
    let mut random = || rng.next();

    loop {
        let mut maze = Maze::generate(&mut random);
        let mut hold_ms = PREVIEW_MS;
        loop {
            let frame = maze.frame();
            let until = Instant::now() + Duration::from_millis(hold_ms);
            while Instant::now() < until {
                leds.scan_brightness(&frame).await;
            }

            if maze.solved() {
                break;
            }
            maze.step(&mut random);
            hold_ms = if maze.solved() { SOLVED_MS } else { STEP_MS };
        }
    }
}
