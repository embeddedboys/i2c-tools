#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant};
use i2c_tools::{
    BrightnessFrame, COLS, I2C_ADDRESS_MIN, LedMatrix, MAX_BRIGHTNESS, ROWS, Rng, VALID_LED_COUNT,
    address_to_position,
};
use panic_halt as _;

const STAR_COUNT: usize = 16;
const BRIGHT_STAR_COUNT: usize = 4;
const UPDATE_MS: u64 = 20;

#[derive(Clone, Copy)]
struct Star {
    address: u8,
    age_ms: u32,
    lifetime_ms: u32,
    peak: u8,
}

impl Star {
    const EMPTY: Self = Self {
        address: 0,
        age_ms: 0,
        lifetime_ms: 0,
        peak: 0,
    };

    fn brightness(self) -> u8 {
        let rise_ms = self.lifetime_ms * 2 / 5;
        let t = if self.age_ms <= rise_ms {
            self.age_ms * 256 / rise_ms
        } else {
            (self.lifetime_ms - self.age_ms) * 256 / (self.lifetime_ms - rise_ms)
        };

        // Smoothstep gives the fade a gentle start and finish at both ends.
        let fade = (t * t * (3 * 256 - 2 * t)) >> 16;
        ((fade * u32::from(self.peak) + 128) >> 8) as u8
    }
}

struct Sky {
    stars: [Star; STAR_COUNT],
    rng: Rng,
}

impl Sky {
    fn new(seed: u32) -> Self {
        let mut sky = Self {
            stars: [Star::EMPTY; STAR_COUNT],
            rng: Rng(seed),
        };
        for index in 0..STAR_COUNT {
            sky.replace_star(index);
            // Begin with stars at different points in their fades.
            sky.stars[index].age_ms = sky.rng.next() % sky.stars[index].lifetime_ms;
        }
        sky
    }

    fn replace_star(&mut self, index: usize) {
        let start = self.rng.next() as usize % VALID_LED_COUNT;
        // Keep the old address occupied until its replacement has a new home.
        let address = (0..VALID_LED_COUNT)
            .map(|offset| I2C_ADDRESS_MIN + ((start + offset) % VALID_LED_COUNT) as u8)
            .find(|address| self.stars.iter().all(|star| star.address != *address))
            .expect("fewer stars than LEDs");

        let (lifetime_ms, peak_min, peak_max) = if index < BRIGHT_STAR_COUNT {
            (3_800 + self.rng.next() % 3_400, 17, MAX_BRIGHTNESS)
        } else {
            (5_200 + self.rng.next() % 4_600, 3, 10)
        };
        let peak = peak_min + (self.rng.next() % u32::from(peak_max - peak_min + 1)) as u8;
        self.stars[index] = Star {
            address,
            age_ms: 0,
            lifetime_ms,
            peak,
        };
    }

    fn advance(&mut self, elapsed_ms: u32) -> BrightnessFrame {
        let mut frame = [[0; COLS]; ROWS];
        for index in 0..STAR_COUNT {
            let star = &mut self.stars[index];
            star.age_ms = star.age_ms.saturating_add(elapsed_ms);
            if star.age_ms >= star.lifetime_ms {
                self.replace_star(index);
            }

            let star = self.stars[index];
            if let Some((row, col)) = address_to_position(star.address) {
                frame[row][col] = star.brightness();
            }
        }
        frame
    }
}

const _: () = assert!(STAR_COUNT < VALID_LED_COUNT);

#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let p = ch32_hal::init(config);

    let mut led = LedMatrix::new(p);
    let mut sky = Sky::new(0xCAFE_BABE);
    let mut frame = sky.advance(0);
    let mut updated_at = Instant::now();

    loop {
        led.scan_brightness(&frame).await;

        let now = Instant::now();
        let elapsed_ms = (now - updated_at).as_millis();
        if elapsed_ms >= UPDATE_MS {
            frame = sky.advance(elapsed_ms as u32);
            updated_at += Duration::from_millis(elapsed_ms);
        }
    }
}
