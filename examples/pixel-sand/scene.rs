#[cfg(test)]
#[allow(dead_code)]
#[path = "../../src/led_layout.rs"]
mod led_layout;

#[cfg(not(test))]
use i2c_tools::{COLS, ROWS, Rng, VALID_LED_COUNT, led_exists};
#[cfg(test)]
use led_layout::{COLS, ROWS, VALID_LED_COUNT, led_exists};

#[cfg(test)]
struct Rng(u32);

#[cfg(test)]
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

const MOVING: u8 = 25;
const RESTING: u8 = 9;
const PILE_LIMIT: usize = VALID_LED_COUNT / 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Fill { ticks: u8 },
    Settle { ticks: u8 },
    Drain,
}

pub struct Sand {
    cells: [[u8; COLS]; ROWS],
    phase: Phase,
    rng: Rng,
    reverse: bool,
}

impl Sand {
    pub fn new(seed: u32) -> Self {
        Self {
            cells: [[0; COLS]; ROWS],
            phase: Phase::Fill { ticks: 0 },
            rng: Rng(seed),
            reverse: false,
        }
    }

    pub fn frame(&self) -> &[[u8; COLS]; ROWS] {
        &self.cells
    }

    fn empty(&self, row: usize, col: usize) -> bool {
        led_exists(row, col) && self.cells[row][col] == 0
    }

    fn flow(&mut self, draining: bool) -> usize {
        let mut population = 0;
        // Work from the floor up so each grain moves at most once per step.
        for row in (0..ROWS).rev() {
            for i in 0..COLS {
                let col = if self.reverse { COLS - 1 - i } else { i };
                let level = self.cells[row][col];
                if level == 0 {
                    continue;
                }
                let below = row + 1;
                if draining && !led_exists(below, col) {
                    self.cells[row][col] = 0;
                    continue;
                }

                let next_col = if self.empty(below, col) {
                    Some(col)
                } else {
                    let spread = [col.wrapping_sub(1), col + 1];
                    let first = (self.rng.next() & 1) as usize;
                    [spread[first], spread[1 - first]]
                        .into_iter()
                        .find(|&side| self.empty(below, side))
                };
                if let Some(next_col) = next_col {
                    self.cells[row][col] = 0;
                    self.cells[below][next_col] = MOVING;
                } else {
                    self.cells[row][col] = level.saturating_sub(5).max(RESTING);
                }
                population += 1;
            }
        }
        self.reverse = !self.reverse;
        population
    }

    fn add_grain(&mut self) {
        // Pick a source near the middle of the playable top edge.
        let width = 5;
        let first_col = COLS / 2;
        let offset = self.rng.next() as usize % width;
        if let Some(col) = (0..width)
            .map(|i| first_col + (offset + i) % width)
            .find(|&col| self.empty(0, col))
        {
            self.cells[0][col] = MOVING;
        }
    }

    pub fn step(&mut self) {
        let population = self.flow(self.phase == Phase::Drain);
        self.phase = match self.phase {
            Phase::Fill { ticks } if population >= PILE_LIMIT || ticks >= 115 => {
                Phase::Settle { ticks: 0 }
            }
            Phase::Fill { ticks } => {
                if ticks % 3 != 1 {
                    self.add_grain();
                }
                Phase::Fill { ticks: ticks + 1 }
            }
            Phase::Settle { ticks: 20 } => Phase::Drain,
            Phase::Settle { ticks } => Phase::Settle { ticks: ticks + 1 },
            Phase::Drain if population == 0 => Phase::Fill { ticks: 0 },
            Phase::Drain => Phase::Drain,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_grain_falls_at_most_one_row() {
        let mut sand = Sand::new(9);
        sand.cells[0][COLS / 2] = MOVING;
        assert_eq!(sand.flow(false), 1);
        assert_eq!(sand.cells[1][COLS / 2], MOVING);
        assert_eq!(sand.cells[2][COLS / 2], 0);
    }

    #[test]
    fn grains_slide_around_a_pile_and_voids_count_as_walls() {
        let mut sand = Sand::new(9);
        sand.cells[ROWS - 1][COLS / 2 - 2] = RESTING;
        sand.cells[ROWS - 2][COLS / 2 - 2] = MOVING;
        sand.cells[ROWS - 2][COLS / 2 + 2] = MOVING;
        assert_eq!(sand.flow(false), 3);
        assert_eq!(sand.cells[ROWS - 2][COLS / 2 - 2], 0);
        assert_eq!(sand.cells[ROWS - 2][COLS / 2 + 2], MOVING - 5);
        assert_eq!(sand.cells[ROWS - 1].iter().filter(|&&v| v != 0).count(), 2);
    }

    #[test]
    fn the_pile_repeatedly_fills_and_drains_without_using_voids() {
        for seed in 1..=24 {
            let mut sand = Sand::new(seed);
            let mut cycles = 0;
            let mut highest = 0;
            for _ in 0..1200 {
                let draining = sand.phase == Phase::Drain;
                sand.step();
                let mut count = 0;
                for (row, levels) in sand.frame().iter().enumerate() {
                    for (col, &level) in levels.iter().enumerate() {
                        if level != 0 {
                            assert!(led_exists(row, col));
                            assert!((RESTING..=MOVING).contains(&level));
                            count += 1;
                        }
                    }
                }
                highest = highest.max(count);
                if draining && sand.phase != Phase::Drain {
                    assert_eq!(count, 0);
                    cycles += 1;
                }
            }
            assert!(
                cycles >= 5 && highest >= 35,
                "seed {seed}, cycles {cycles}, peak {highest}"
            );
        }
    }
}
