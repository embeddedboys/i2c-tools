#[cfg(test)]
#[allow(dead_code)]
#[path = "../../src/led_layout.rs"]
mod led_layout;

#[cfg(not(test))]
use i2c_tools::{BrightnessFrame, COLS, Fb, MAX_BRIGHTNESS, ROWS, led_exists};
#[cfg(test)]
use led_layout::{COLS, Fb, ROWS, led_exists};

#[cfg(test)]
type BrightnessFrame = [[u8; COLS]; ROWS];
#[cfg(test)]
const MAX_BRIGHTNESS: u8 = 30;

const ROOM_ROWS: usize = 3;
const ROOM_COLS: usize = 7;
const ROOMS: usize = ROOM_ROWS * ROOM_COLS;
// One corridor per link in the maze tree, plus the entrance and exit.
const PATH_CELLS: usize = ROOMS + (ROOMS - 1) + 2;
const TOP: usize = 1;
const LEFT: usize = 0;
const LAST_ROOM_ROW: usize = TOP + 2 * (ROOM_ROWS - 1);
const LAST_ROOM_COL: usize = LEFT + 2 * ROOM_COLS - 1;
const BOTTOM: usize = LAST_ROOM_ROW + 1;
const RIGHT: usize = LAST_ROOM_COL + 1;

const WALL: u8 = MAX_BRIGHTNESS / 3;
const VISITED: u8 = MAX_BRIGHTNESS / 10;
const ACTIVE_PATH: u8 = MAX_BRIGHTNESS / 2;
const EXIT_LIGHT: u8 = MAX_BRIGHTNESS * 2 / 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Cell {
    row: usize,
    col: usize,
}

impl Cell {
    fn adjacent(self, direction: usize, distance: isize) -> Option<Self> {
        let (dr, dc) = [(-1, 0), (0, 1), (1, 0), (0, -1)][direction];
        let row = self.row.checked_add_signed(dr * distance)?;
        let col = self.col.checked_add_signed(dc * distance)?;
        led_exists(row, col).then_some(Self { row, col })
    }

    fn between(self, other: Self) -> Self {
        Self {
            row: (self.row + other.row) / 2,
            col: (self.col + other.col) / 2,
        }
    }
}

const ENTRANCE: Cell = Cell {
    row: TOP,
    col: LEFT,
};
const EXIT: Cell = Cell {
    row: LAST_ROOM_ROW,
    col: RIGHT,
};
const FIRST_ROOM: Cell = Cell {
    row: TOP,
    col: LEFT + 1,
};

pub struct Maze {
    floor: Fb,
    visited: Fb,
    route: [Cell; PATH_CELLS],
    route_len: usize,
}

impl Maze {
    pub fn generate(random: &mut impl FnMut() -> u32) -> Self {
        let mut floor = [[false; COLS]; ROWS];
        floor[FIRST_ROOM.row][FIRST_ROOM.col] = true;
        let mut stack = [FIRST_ROOM; ROOMS];
        let mut len = 1;

        // Walk to an uncarved room when possible, otherwise retrace the stack.
        while len != 0 {
            let current = stack[len - 1];
            let next = choose_adjacent(current, 2, random, |cell| {
                (TOP..=LAST_ROOM_ROW).contains(&cell.row)
                    && (LEFT + 1..=LAST_ROOM_COL).contains(&cell.col)
                    && !floor[cell.row][cell.col]
            });
            if let Some(next) = next {
                let corridor = current.between(next);
                floor[corridor.row][corridor.col] = true;
                floor[next.row][next.col] = true;
                stack[len] = next;
                len += 1;
            } else {
                len -= 1;
            }
        }

        floor[ENTRANCE.row][ENTRANCE.col] = true;
        floor[EXIT.row][EXIT.col] = true;
        let mut visited = [[false; COLS]; ROWS];
        visited[ENTRANCE.row][ENTRANCE.col] = true;
        Self {
            floor,
            visited,
            route: [ENTRANCE; PATH_CELLS],
            route_len: 1,
        }
    }

    fn head(&self) -> Cell {
        self.route[self.route_len - 1]
    }

    pub fn solved(&self) -> bool {
        self.head() == EXIT
    }

    pub fn step(&mut self, random: &mut impl FnMut() -> u32) {
        if self.solved() {
            return;
        }
        let next = choose_adjacent(self.head(), 1, random, |cell| {
            self.floor[cell.row][cell.col] && !self.visited[cell.row][cell.col]
        });
        if let Some(next) = next {
            self.visited[next.row][next.col] = true;
            self.route[self.route_len] = next;
            self.route_len += 1;
        } else {
            // The connected maze always reaches EXIT before the root can be exhausted.
            debug_assert!(self.route_len > 1);
            self.route_len -= 1;
        }
    }

    pub fn frame(&self) -> BrightnessFrame {
        let mut frame = [[0; COLS]; ROWS];
        for (row, pixels) in frame.iter_mut().enumerate().take(BOTTOM + 1).skip(TOP) {
            for (col, pixel) in pixels.iter_mut().enumerate().take(RIGHT + 1).skip(LEFT) {
                if led_exists(row, col) {
                    *pixel = if !self.floor[row][col] {
                        WALL
                    } else if self.visited[row][col] {
                        VISITED
                    } else {
                        0
                    };
                }
            }
        }

        let route_light = if self.solved() {
            MAX_BRIGHTNESS
        } else {
            ACTIVE_PATH
        };
        for cell in &self.route[..self.route_len] {
            frame[cell.row][cell.col] = route_light;
        }
        frame[EXIT.row][EXIT.col] = EXIT_LIGHT;
        let head = self.head();
        frame[head.row][head.col] = MAX_BRIGHTNESS;
        frame
    }
}

fn choose_adjacent(
    source: Cell,
    distance: isize,
    random: &mut impl FnMut() -> u32,
    allowed: impl Fn(Cell) -> bool,
) -> Option<Cell> {
    let mut choices = [source; 4];
    let mut count = 0;
    for direction in 0..4 {
        if let Some(cell) = source
            .adjacent(direction, distance)
            .filter(|&cell| allowed(cell))
        {
            choices[count] = cell;
            count += 1;
        }
    }
    if count == 0 {
        None
    } else {
        Some(choices[random() as usize % count])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(mut state: u32) -> impl FnMut() -> u32 {
        move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        }
    }

    #[test]
    fn passages_form_one_tree_inside_the_fitted_leds() {
        for seed in 1..=100 {
            let maze = Maze::generate(&mut rng(seed));
            let mut queue = [ENTRANCE; PATH_CELLS];
            let mut seen = [[false; COLS]; ROWS];
            seen[ENTRANCE.row][ENTRANCE.col] = true;
            let (mut read, mut end, mut links) = (0, 1, 0);
            while read < end {
                let cell = queue[read];
                read += 1;
                for direction in 0..4 {
                    if let Some(next) = cell
                        .adjacent(direction, 1)
                        .filter(|c| maze.floor[c.row][c.col])
                    {
                        links += 1;
                        if !seen[next.row][next.col] {
                            seen[next.row][next.col] = true;
                            queue[end] = next;
                            end += 1;
                        }
                    }
                }
            }
            assert_eq!(seen, maze.floor);
            assert_eq!(end, PATH_CELLS);
            assert_eq!(links / 2, end - 1);
            assert!(seen[EXIT.row][EXIT.col]);
        }
    }

    #[test]
    fn walker_moves_one_led_at_a_time_and_highlights_its_solution() {
        let mut random = rng(0xC4BA_A512);
        let mut backtracks = 0;
        for _ in 0..100 {
            let mut maze = Maze::generate(&mut random);
            for _ in 0..2 * (PATH_CELLS - 1) {
                if maze.solved() {
                    break;
                }
                let before = maze.head();
                let depth = maze.route_len;
                maze.step(&mut random);
                let after = maze.head();
                assert_eq!(
                    before.row.abs_diff(after.row) + before.col.abs_diff(after.col),
                    1
                );
                assert!(maze.floor[after.row][after.col]);
                backtracks += usize::from(maze.route_len < depth);
            }
            assert!(maze.solved());
            let frame = maze.frame();
            for (row, pixels) in frame.iter().enumerate() {
                for (col, &level) in pixels.iter().enumerate() {
                    assert!(level == 0 || led_exists(row, col));
                    assert_eq!(
                        level == MAX_BRIGHTNESS,
                        maze.route[..maze.route_len].contains(&Cell { row, col })
                    );
                }
            }
        }
        assert!(backtracks > 0);
    }
}
