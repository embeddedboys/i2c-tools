#![no_std]
#![no_main]

#[path = "rain-ripples/scene.rs"]
mod scene;

use embassy_executor::Spawner;
use embassy_time::Instant;
use i2c_tools::{COLS, LedMatrix, MAX_BRIGHTNESS, ROWS, Rng};
use panic_halt as _;
use scene::{MIN_DROP_GAP_MS, Ripple};

const FRAME_MS: u64 = 32;
const DROP_GAP_VARIATION_MS: u32 = 551;

#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let mut led = LedMatrix::new(ch32_hal::init(config));
    let mut rng = Rng(0x45ED_6A29);

    let mut ripples = [None; 2];
    let mut next_slot = 0;
    let mut next_drop_ms = 0;
    let mut next_frame_ms = 0;
    let mut frame = [[0; COLS]; ROWS];
    let start = Instant::now();

    loop {
        let now = start.elapsed().as_millis();
        if now >= next_frame_ms {
            if now >= next_drop_ms {
                // Leave room around each impact so the early rings stay on-screen.
                let row = 2 + rng.next() as usize % (ROWS - 4);
                let col = 3 + rng.next() as usize % (COLS - 6);
                ripples[next_slot] = Some(Ripple::new(row, col, now));
                next_slot ^= 1;
                next_drop_ms =
                    now + MIN_DROP_GAP_MS + u64::from(rng.next() % DROP_GAP_VARIATION_MS);
            }
            frame = scene::render(&ripples, now, MAX_BRIGHTNESS);
            next_frame_ms = now + FRAME_MS;
        }
        led.scan_brightness(&frame).await;
    }
}
