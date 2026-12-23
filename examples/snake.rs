#![no_std]
#![no_main]

use embassy_executor::Spawner;
use i2c_tools::{COLS, Fb, LedMatrix, ROWS, Rng};
use panic_halt as _;

const GRID_SIZE: usize = COLS * ROWS;
const INITIAL_LENGTH: usize = 3;
const MOVE_INTERVAL: u32 = 15;
const FOOD_BLINK_FRAMES: u32 = 80;
const DIRECTIONS: [(i8, i8); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

#[derive(Copy, Clone, PartialEq)]
struct Pos {
    x: i8,
    y: i8,
}

impl Pos {
    fn step(self, dx: i8, dy: i8) -> Self {
        Self {
            x: (self.x + dx + COLS as i8) % COLS as i8,
            y: (self.y + dy + ROWS as i8) % ROWS as i8,
        }
    }

    fn distance_to(self, other: Self) -> i32 {
        let dx = (self.x - other.x).unsigned_abs() as usize;
        let dy = (self.y - other.y).unsigned_abs() as usize;
        (dx.min(COLS - dx) + dy.min(ROWS - dy)) as i32
    }

    fn index(self) -> usize {
        self.y as usize * COLS + self.x as usize
    }

    fn from_index(index: usize) -> Self {
        Self {
            x: (index % COLS) as i8,
            y: (index / COLS) as i8,
        }
    }
}

struct Snake {
    body: [Pos; GRID_SIZE],
    length: usize,
    direction: (i8, i8),
    rng: Rng,
}

impl Snake {
    fn new() -> Self {
        let mut body = [Pos { x: 0, y: 0 }; GRID_SIZE];
        body[0] = Pos { x: 8, y: 4 };
        body[1] = Pos { x: 7, y: 4 };
        body[2] = Pos { x: 6, y: 4 };
        Self {
            body,
            length: INITIAL_LENGTH,
            direction: (1, 0),
            rng: Rng(0x1234_5678),
        }
    }

    fn reset(&mut self) {
        self.body = [Pos { x: 0, y: 0 }; GRID_SIZE];
        self.body[0] = Pos { x: 8, y: 4 };
        self.body[1] = Pos { x: 7, y: 4 };
        self.body[2] = Pos { x: 6, y: 4 };
        self.length = INITIAL_LENGTH;
        self.direction = (1, 0);
    }

    fn head(&self) -> Pos {
        self.body[0]
    }

    fn tail(&self) -> Pos {
        self.body[self.length - 1]
    }

    fn occupies(&self, position: Pos) -> bool {
        self.body[..self.length].contains(&position)
    }

    /// Return whether a move hits a segment that remains in place.
    fn would_hit(&self, next: Pos, growing: bool) -> bool {
        let segments_that_stay = if growing {
            self.length
        } else {
            self.length.saturating_sub(1)
        };
        self.body[..segments_that_stay].contains(&next)
    }

    fn move_forward(&mut self, growing: bool) {
        if growing && self.length < GRID_SIZE {
            self.length += 1;
        }
        for index in (1..self.length).rev() {
            self.body[index] = self.body[index - 1];
        }
        self.body[0] = self.head().step(self.direction.0, self.direction.1);
    }

    /// Return the length of a shortest path to target on the current board.
    /// The tail may be used as a target because it moves away on the next step.
    fn path_length(&self, target: Pos, allow_tail_target: bool) -> Option<u8> {
        let mut blocked = [[false; COLS]; ROWS];
        let blocked_segments = if allow_tail_target {
            self.length.saturating_sub(1)
        } else {
            self.length
        };

        for segment in &self.body[..blocked_segments] {
            blocked[segment.y as usize][segment.x as usize] = true;
        }

        let start = self.head();
        let start_index = start.index();
        let target_index = target.index();
        blocked[start.y as usize][start.x as usize] = false;
        if allow_tail_target && target == self.tail() {
            blocked[target.y as usize][target.x as usize] = false;
        }

        let mut distance = [u8::MAX; GRID_SIZE];
        let mut queue = [0_u8; GRID_SIZE];
        let mut queue_head = 0;
        let mut queue_tail = 1;
        queue[0] = start_index as u8;
        distance[start_index] = 0;

        while queue_head < queue_tail {
            let current_index = queue[queue_head] as usize;
            queue_head += 1;
            if current_index == target_index {
                return Some(distance[current_index]);
            }

            let current = Pos::from_index(current_index);
            for &(dx, dy) in &DIRECTIONS {
                let next = current.step(dx, dy);
                let next_index = next.index();
                if distance[next_index] != u8::MAX {
                    continue;
                }
                if blocked[next.y as usize][next.x as usize] && next_index != target_index {
                    continue;
                }

                distance[next_index] = distance[current_index].saturating_add(1);
                queue[queue_tail] = next_index as u8;
                queue_tail += 1;
            }
        }

        None
    }

    /// Count how much open space remains after a candidate move.
    fn reachable_space(&self, start: Pos) -> usize {
        let mut visited = [[false; COLS]; ROWS];
        for segment in &self.body[..self.length.saturating_sub(1)] {
            visited[segment.y as usize][segment.x as usize] = true;
        }

        let mut stack = [Pos { x: 0, y: 0 }; GRID_SIZE];
        let mut stack_len = 1;
        let mut reachable = 0;
        stack[0] = start;
        visited[start.y as usize][start.x as usize] = true;

        while stack_len > 0 {
            stack_len -= 1;
            let position = stack[stack_len];
            reachable += 1;

            for &(dx, dy) in &DIRECTIONS {
                let neighbor = position.step(dx, dy);
                let cell = &mut visited[neighbor.y as usize][neighbor.x as usize];
                if !*cell {
                    *cell = true;
                    stack[stack_len] = neighbor;
                    stack_len += 1;
                }
            }
        }

        reachable
    }

    fn after_move(&self, direction: (i8, i8), growing: bool) -> Self {
        let mut projected = Self {
            body: self.body,
            length: self.length,
            direction,
            rng: Rng(self.rng.0),
        };
        projected.move_forward(growing);
        projected
    }

    /// Plan like a strong player. Prefer a safe food route, then follow the
    /// tail, then choose the move that leaves the largest open area.
    fn choose_direction(&mut self, food: Pos) -> Option<(i8, i8)> {
        let reverse = (-self.direction.0, -self.direction.1);
        let mut best_food: Option<(i32, (i8, i8))> = None;
        let mut best_tail: Option<(i32, (i8, i8))> = None;
        let mut best_open: Option<(i32, (i8, i8))> = None;

        for &(dx, dy) in &DIRECTIONS {
            if self.length > 1 && (dx, dy) == reverse {
                continue;
            }

            let next = self.head().step(dx, dy);
            let growing = next == food;
            if self.would_hit(next, growing) {
                continue;
            }

            let projected = self.after_move((dx, dy), growing);
            let space = projected.reachable_space(projected.head()) as i32;
            let tail_path = projected.path_length(projected.tail(), true);
            let food_path = if growing {
                Some(0)
            } else {
                projected.path_length(food, false)
            };
            let heading_bonus = if (dx, dy) == self.direction { 18 } else { 0 };
            let jitter = (self.rng.next() % 5) as i32;

            let open_score = space * 8 - next.distance_to(food) * 2 + heading_bonus + jitter;
            if best_open.is_none_or(|(score, _)| open_score > score) {
                best_open = Some((open_score, (dx, dy)));
            }

            if let Some(tail_steps) = tail_path {
                let tail_score = space * 5 - tail_steps as i32 * 3 + heading_bonus + jitter;
                if best_tail.is_none_or(|(score, _)| tail_score > score) {
                    best_tail = Some((tail_score, (dx, dy)));
                }
            }

            // Filling the last cell has no reachable tail afterward, so treat
            // that move as a valid finish instead of rejecting it as unsafe.
            if tail_path.is_some() || projected.length == GRID_SIZE {
                if let Some(food_steps) = food_path {
                    let food_score =
                        100_000 - food_steps as i32 * 100 + space * 3 + heading_bonus + jitter;
                    if best_food.is_none_or(|(score, _)| food_score > score) {
                        best_food = Some((food_score, (dx, dy)));
                    }
                }
            }
        }

        best_food
            .or(best_tail)
            .or(best_open)
            .map(|(_, direction)| direction)
    }

    /// Pick a random empty cell for the next piece of food.
    fn spawn_food(&mut self) -> Option<Pos> {
        let empty_cells = GRID_SIZE - self.length;
        if empty_cells == 0 {
            return None;
        }

        let mut target = self.rng.next() as usize % empty_cells;
        for cell in 0..GRID_SIZE {
            let position = Pos {
                x: (cell % COLS) as i8,
                y: (cell / COLS) as i8,
            };
            if !self.occupies(position) {
                if target == 0 {
                    return Some(position);
                }
                target -= 1;
            }
        }
        None
    }

    fn draw(&self, food: Option<Pos>, frame: u32) -> Fb {
        let mut fb = [[false; COLS]; ROWS];
        for segment in &self.body[..self.length] {
            fb[segment.y as usize][segment.x as usize] = true;
        }

        let food_visible = (frame / FOOD_BLINK_FRAMES) % 2 == 0;
        if food_visible {
            if let Some(position) = food {
                fb[position.y as usize][position.x as usize] = true;
            }
        }
        fb
    }
}

async fn flash_game_over(led: &mut LedMatrix) {
    let on = [[true; COLS]; ROWS];
    let off = [[false; COLS]; ROWS];

    for _ in 0..2 {
        for _ in 0..24 {
            led.scan_once(&on).await;
        }
        for _ in 0..24 {
            led.scan_once(&off).await;
        }
    }
}

#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let p = ch32_hal::init(config);

    let mut led = LedMatrix::new(p);
    let mut snake = Snake::new();
    let mut food = snake.spawn_food();
    let mut frame = 0_u32;

    loop {
        let fb = snake.draw(food, frame);
        led.scan_once(&fb).await;
        frame = frame.wrapping_add(1);

        if frame % MOVE_INTERVAL != 0 {
            continue;
        }

        let Some(current_food) = food else {
            flash_game_over(&mut led).await;
            snake.reset();
            food = snake.spawn_food();
            frame = 0;
            continue;
        };

        let Some(direction) = snake.choose_direction(current_food) else {
            flash_game_over(&mut led).await;
            snake.reset();
            food = snake.spawn_food();
            frame = 0;
            continue;
        };

        snake.direction = direction;
        let next = snake.head().step(direction.0, direction.1);
        let eating = next == current_food;
        snake.move_forward(eating);

        if eating {
            if snake.length == GRID_SIZE {
                flash_game_over(&mut led).await;
                snake.reset();
                food = snake.spawn_food();
                frame = 0;
                continue;
            }
            food = snake.spawn_food();
        }
    }
}
