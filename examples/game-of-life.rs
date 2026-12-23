#![no_std]
#![no_main]

use embassy_executor::Spawner;
use i2c_tools::{COLS, Fb, LedMatrix, ROWS, Rng, VALID_LED_COUNT, led_exists};
use panic_halt as _;

/// Grid dimensions match the LED matrix
const W: usize = COLS;
const H: usize = ROWS;

/// Number of scan repeats per frame for persistence
const SCAN_REPEATS: u32 = 10;

/// Game of Life rules:
/// - Birth: exactly 3 live neighbors
/// - Survival: 2 or 3 live neighbors
/// - All else: die
const BIRTH: usize = 3;
const SURVIVE_MIN: usize = 2;
const SURVIVE_MAX: usize = 3;
const GENERATION_INTERVAL: u32 = 8;
const SEED_DENSITY_PERCENT: u32 = 24;
const MIN_LIVE_CELLS: usize = 4;
const MAX_LIVE_CELLS: usize = VALID_LED_COUNT * 3 / 4;
const STAGNANT_GENERATION_LIMIT: u8 = 6;
const MAX_GENERATIONS: u16 = 180;

type Grid = Fb;

/// Count live neighbors for cell (r, c) on a toroidal board.
fn count_neighbors(grid: &Grid, r: usize, c: usize) -> usize {
    let mut count = 0;
    for dr in -1..=1 {
        for dc in -1..=1 {
            if dr == 0 && dc == 0 {
                continue;
            }
            let nr = (r as isize + dr).rem_euclid(H as isize) as usize;
            let nc = (c as isize + dc).rem_euclid(W as isize) as usize;
            if led_exists(nr, nc) && grid[nr][nc] {
                count += 1;
            }
        }
    }
    count
}

/// Advance one generation using Conway's rules.
fn next_gen(grid: &Grid) -> Grid {
    let mut next = [[false; COLS]; ROWS];
    for r in 0..H {
        for c in 0..W {
            if !led_exists(r, c) {
                continue;
            }
            let n = count_neighbors(grid, r, c);
            next[r][c] = match (grid[r][c], n) {
                (true, SURVIVE_MIN..=SURVIVE_MAX) | (false, BIRTH) => true,
                _ => false,
            };
        }
    }
    next
}

/// Count live cells so we can replace dead, overcrowded, or boring scenes.
fn live_count(grid: &Grid) -> usize {
    let mut count = 0;
    for row in grid {
        for &cell in row {
            if cell {
                count += 1;
            }
        }
    }
    count
}

fn grids_equal(left: &Grid, right: &Grid) -> bool {
    for r in 0..H {
        for c in 0..W {
            if left[r][c] != right[r][c] {
                return false;
            }
        }
    }
    true
}

/// Seed the grid with a sparse random pattern and guaranteed activity.
fn random_seed(rng: &mut Rng) -> Grid {
    let mut grid = [[false; COLS]; ROWS];
    for r in 0..H {
        for c in 0..W {
            if led_exists(r, c) && (rng.next() % 100) < SEED_DENSITY_PERCENT {
                grid[r][c] = true;
            }
        }
    }

    // Keep a small moving seed even when the random pattern is sparse.
    let center_row = H / 2;
    let center_col = W / 2;
    grid[center_row][center_col.saturating_sub(1)] = true;
    grid[center_row][center_col] = true;
    grid[center_row][(center_col + 1).min(W - 1)] = true;

    grid
}

#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let p = ch32_hal::init(config);

    let mut led = LedMatrix::new(p);
    let mut rng = Rng(0xCAFE_BABE);

    let mut grid = random_seed(&mut rng);
    let mut previous_grid = grid;
    let mut scan_frames = 0_u32;
    let mut generations = 0_u16;
    let mut stagnant_generations = 0_u8;

    loop {
        // Grid already has the exact framebuffer type, so no copy is needed.
        led.scan(&grid, SCAN_REPEATS).await;
        scan_frames += 1;
        if scan_frames < GENERATION_INTERVAL {
            continue;
        }
        scan_frames = 0;

        let next = next_gen(&grid);
        let population = live_count(&next);
        let repeated = grids_equal(&next, &grid) || grids_equal(&next, &previous_grid);
        if repeated {
            stagnant_generations = stagnant_generations.saturating_add(1);
        } else {
            stagnant_generations = 0;
        }

        previous_grid = grid;
        grid = next;
        generations = generations.saturating_add(1);

        let should_restart = population < MIN_LIVE_CELLS
            || population > MAX_LIVE_CELLS
            || stagnant_generations >= STAGNANT_GENERATION_LIMIT
            || generations >= MAX_GENERATIONS;
        if should_restart {
            grid = random_seed(&mut rng);
            previous_grid = grid;
            generations = 0;
            stagnant_generations = 0;
        }
    }
}
