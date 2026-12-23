#[cfg(test)]
#[allow(dead_code)]
#[path = "../../src/led_layout.rs"]
mod led_layout;

#[cfg(not(test))]
use i2c_tools::{COLS, ROWS, led_exists};
#[cfg(test)]
use led_layout::{COLS, ROWS, led_exists};

pub const MIN_DROP_GAP_MS: u64 = 1_000;

const SUBPIXELS: u32 = 64;
const MAX_RADIUS: u32 = 6 * SUBPIXELS;
const WAVE_MS: u32 = 1_620;
const ECHO_DELAY_MS: u32 = 300;
const ECHO_ATTACK_MS: u32 = 120;
const LIFETIME_MS: u32 = WAVE_MS + ECHO_DELAY_MS;

// Two slots can hold all live ripples at the minimum spacing.
const _: () = assert!(2 * MIN_DROP_GAP_MS >= LIFETIME_MS as u64);

#[derive(Clone, Copy)]
pub struct Ripple {
    row: usize,
    col: usize,
    started_ms: u64,
}

impl Ripple {
    pub fn new(row: usize, col: usize, started_ms: u64) -> Self {
        assert!(led_exists(row, col));
        Self {
            row,
            col,
            started_ms,
        }
    }
}

struct Wave {
    radius: u32,
    width: u32,
    strength: u32,
}

impl Wave {
    fn new(age_ms: u32, width: u32, peak: u32) -> Option<Self> {
        if age_ms >= WAVE_MS {
            return None;
        }

        // The wave travels quickly at first and then slows as it fades.
        let radius = MAX_RADIUS * age_ms * (2 * WAVE_MS - age_ms) / (WAVE_MS * WAVE_MS);
        let strength = peak * (WAVE_MS - age_ms);
        Some(Self {
            radius,
            width,
            strength,
        })
    }

    fn sample(&self, distance: u32) -> u8 {
        let coverage = self.width.saturating_sub(distance.abs_diff(self.radius));
        let scale = self.width * WAVE_MS;
        ((self.strength * coverage + scale / 2) / scale) as u8
    }
}

pub fn render(ripples: &[Option<Ripple>], now_ms: u64, max_brightness: u8) -> [[u8; COLS]; ROWS] {
    let mut frame = [[0; COLS]; ROWS];
    for ripple in ripples.iter().flatten() {
        let Some(age_ms) = now_ms.checked_sub(ripple.started_ms) else {
            continue;
        };
        if age_ms >= u64::from(LIFETIME_MS) {
            continue;
        }
        let age_ms = age_ms as u32;
        let peak = u32::from(max_brightness);
        let main = Wave::new(age_ms, 61, peak);
        let echo = age_ms.checked_sub(ECHO_DELAY_MS).and_then(|age| {
            let level = peak * age.min(ECHO_ATTACK_MS) / (3 * ECHO_ATTACK_MS);
            Wave::new(age, 54, level)
        });

        for (row, pixels) in frame.iter_mut().enumerate() {
            for (col, pixel) in pixels.iter_mut().enumerate() {
                if led_exists(row, col) {
                    let dx = col.abs_diff(ripple.col) as u32;
                    let dy = row.abs_diff(ripple.row) as u32;
                    let distance = ((dx * dx + dy * dy) * SUBPIXELS * SUBPIXELS).isqrt();
                    for wave in [main.as_ref(), echo.as_ref()].into_iter().flatten() {
                        *pixel = (*pixel).max(wave.sample(distance));
                    }
                }
            }
        }
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEAK: u8 = 30;

    #[test]
    fn ripple_starts_at_impact_expands_and_fades() {
        let drops = [Some(Ripple::new(3, 8, 100))];
        assert_eq!(render(&drops, 99, PEAK), [[0; COLS]; ROWS]);
        let impact = render(&drops, 100, PEAK);
        assert_eq!(impact[3][8], PEAK);
        assert_eq!(
            impact.iter().flatten().filter(|&&pixel| pixel > 0).count(),
            1
        );

        let early = render(&drops, 340, PEAK);
        assert_eq!(early[3][8], 0);
        assert!(early[3][6] > 12 && early[3][6] == early[3][10]);
        assert_eq!(early[3][4], 0);
        let late = render(&drops, 760, PEAK);
        assert!(late[3][4] > late[3][6]);

        let after_main = render(&drops, 100 + u64::from(WAVE_MS), PEAK);
        assert!(after_main[3][2..=3].iter().any(|&pixel| pixel > 0));
        assert_eq!(
            render(&drops, 100 + u64::from(LIFETIME_MS), PEAK),
            [[0; COLS]; ROWS]
        );
    }

    #[test]
    fn overlapping_ripples_respect_the_physical_layout_and_brightness_limit() {
        let drops = [
            Some(Ripple::new(1, 6, 0)),
            Some(Ripple::new(6, 9, MIN_DROP_GAP_MS)),
        ];
        for now in (0..3_000).step_by(32) {
            for (row, pixels) in render(&drops, now, PEAK).iter().enumerate() {
                for (col, &pixel) in pixels.iter().enumerate() {
                    assert!(pixel <= PEAK);
                    assert!(pixel == 0 || led_exists(row, col));
                }
            }
        }
    }
}
