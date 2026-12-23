#[cfg(test)]
#[allow(dead_code)]
#[path = "../../src/led_layout.rs"]
mod led_layout;

#[cfg(not(test))]
use i2c_tools::{COLS, ROWS, led_exists};
#[cfg(test)]
use led_layout::{COLS, ROWS, led_exists};

pub const LOOP_MS: u32 = 6_400;

// Projected coordinates use 32 units per LED. Sample four positions per axis.
const SUBPIXELS: i32 = 32;
const SAMPLE_OFFSETS: [i32; 4] = [-12, -4, 4, 12];

#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[derive(Clone, Copy)]
struct Edge {
    x: i32,
    y: i32,
    constant: i32,
}

impl Edge {
    fn between(a: Point, b: Point) -> Self {
        let x = a.y - b.y;
        let y = b.x - a.x;
        Self {
            x,
            y,
            constant: -x * a.x - y * a.y,
        }
    }

    fn at(self, p: Point) -> i32 {
        self.x * p.x + self.y * p.y + self.constant
    }
}

struct Face {
    edges: [Edge; 4],
    level: u32,
}

impl Face {
    fn new(mut corners: [Point; 4], level: u32) -> Option<Self> {
        let area = Edge::between(corners[0], corners[1]).at(corners[2]);
        if area == 0 {
            return None;
        }
        if area < 0 {
            corners.reverse();
        }
        Some(Self {
            edges: core::array::from_fn(|i| Edge::between(corners[i], corners[(i + 1) % 4])),
            level,
        })
    }

    fn covers(&self, p: Point) -> bool {
        self.edges.iter().all(|edge| edge.at(p) >= 0)
    }
}

fn axis_sign(corner: usize, axis: usize) -> f32 {
    if corner & (1 << axis) == 0 { -1.0 } else { 1.0 }
}

/// Approximate sin(turns * TAU) with a polynomial over one quarter turn.
fn sin_turns(turns: f32) -> f32 {
    let wrapped = turns - turns as i32 as f32;
    let half = if wrapped < 0.0 {
        wrapped + 1.0
    } else {
        wrapped
    };
    let (position, sign) = if half >= 0.5 {
        (half - 0.5, -1.0)
    } else {
        (half, 1.0)
    };
    let angle = position.min(0.5 - position) * core::f32::consts::TAU;
    let squared = angle * angle;
    sign * angle * (1.0 - squared * (1.0 / 6.0 - squared * (1.0 / 120.0 - squared / 5040.0)))
}

fn project(corner: usize, yaw: (f32, f32), pitch: (f32, f32)) -> Point {
    let (sy, cy) = yaw;
    let (sp, cp) = pitch;
    let [x, y, z] = core::array::from_fn(|axis| axis_sign(corner, axis));

    let across = x * cy + z * sy;
    let rotated_z = z * cy - x * sy;
    let up = y * cp - rotated_z * sp;
    let col = (COLS - 1) as f32 / 2.0 + across * 3.25;
    let row = (ROWS - 1) as f32 / 2.0 - up * 1.75;
    Point {
        x: (col * SUBPIXELS as f32 + 0.5) as i32,
        y: (row * SUBPIXELS as f32 + 0.5) as i32,
    }
}

pub fn render(elapsed_ms: u32, max_brightness: u8) -> [[u8; COLS]; ROWS] {
    let yaw_turns = 0.125 + (elapsed_ms % LOOP_MS) as f32 / LOOP_MS as f32;
    // Keep the top visible even while one wall is passing edge-on.
    let pitch_turns = 32.0 / 360.0;
    let yaw = (sin_turns(yaw_turns), sin_turns(yaw_turns + 0.25));
    let pitch = (sin_turns(pitch_turns), sin_turns(pitch_turns + 0.25));
    let corners: [Point; 8] = core::array::from_fn(|corner| project(corner, yaw, pitch));

    let normal_right = [yaw.1, 0.0, yaw.0];
    let normal_depth = [-yaw.0 * pitch.1, pitch.0, yaw.1 * pitch.1];
    // Orthographic projection leaves only one face of each opposite pair visible.
    let faces: [Option<Face>; 3] = core::array::from_fn(|axis| {
        let positive = normal_depth[axis] > 0.0;
        let base = if positive { 1 << axis } else { 0 };
        let u = 1 << ((axis + 1) % 3);
        let v = 1 << ((axis + 2) % 3);
        let side = if positive { 1.0 } else { -1.0 };
        // Overhead light makes the top brightest. Light from the left splits the walls.
        let shade = if axis == 1 {
            1.0
        } else {
            0.43 - 0.32 * side * normal_right[axis]
        };
        Face::new(
            [
                corners[base],
                corners[base | u],
                corners[base | u | v],
                corners[base | v],
            ],
            (shade * f32::from(max_brightness) + 0.5) as u32,
        )
    });

    let first_col = (corners.iter().map(|p| p.x).min().unwrap() / SUBPIXELS) as usize;
    let last_col =
        (corners.iter().map(|p| p.x).max().unwrap() as usize).div_ceil(SUBPIXELS as usize);
    let mut frame = [[0; COLS]; ROWS];
    let samples = (SAMPLE_OFFSETS.len() * SAMPLE_OFFSETS.len()) as u32;
    for (row, pixels) in frame.iter_mut().enumerate().take(ROWS - 1).skip(1) {
        for (col, pixel) in pixels
            .iter_mut()
            .enumerate()
            .take(last_col + 1)
            .skip(first_col)
        {
            if !led_exists(row, col) {
                continue;
            }
            let mut sum = 0;
            for dy in SAMPLE_OFFSETS {
                for dx in SAMPLE_OFFSETS {
                    let point = Point {
                        x: col as i32 * SUBPIXELS + dx,
                        y: row as i32 * SUBPIXELS + dy,
                    };
                    let mut level = 0;
                    for face in faces.iter().flatten() {
                        if face.covers(point) {
                            // At a shared edge, count the sample only once.
                            level = level.max(face.level);
                        }
                    }
                    sum += level;
                }
            }
            *pixel = ((sum + samples / 2) / samples) as u8;
        }
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_approximation_is_accurate_for_full_rotations() {
        for step in -1000..1000 {
            let turns = step as f32 / 400.0;
            assert!((sin_turns(turns) - (turns * core::f32::consts::TAU).sin()).abs() < 0.001);
        }
    }

    #[test]
    fn rotation_keeps_the_cube_in_the_full_rows_with_visible_shading() {
        let max = 30;
        let mut first = render(0, max);
        let mut changed_frames = 0;
        for phase in (0..LOOP_MS).step_by(32) {
            let frame = render(phase, max);
            let mut bright_pixels = 0;
            let mut shaded_pixels = 0;
            for (row, pixels) in frame.iter().enumerate() {
                for (col, &pixel) in pixels.iter().enumerate() {
                    assert!(pixel <= max);
                    if pixel != 0 {
                        assert!((1..ROWS - 1).contains(&row) && led_exists(row, col));
                        bright_pixels += usize::from(pixel >= max * 2 / 3);
                        shaded_pixels += usize::from((max / 5..max * 2 / 3).contains(&pixel));
                    }
                }
            }
            assert!(bright_pixels >= 4 && shaded_pixels >= 12, "phase {phase}");
            changed_frames += usize::from(first != frame);
            first = frame;
        }
        assert!(changed_frames >= (LOOP_MS / 32) as usize * 3 / 4);
        assert_eq!(render(0, max), render(LOOP_MS, max));
        assert_eq!(render(100, 0), [[0; COLS]; ROWS]);
    }
}
