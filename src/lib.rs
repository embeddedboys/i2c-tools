#![no_std]

use ch32_hal::gpio::{Level, Output, Speed};
use embassy_time::{Duration, Instant, Timer};

mod led_layout;

pub use led_layout::{
    COLS, Fb, I2C_ADDRESS_MAX, I2C_ADDRESS_MIN, ROWS, VALID_LED_COUNT, address_has_led,
    address_to_position, led_exists,
};

pub type ColPin = Output<'static>;
pub type RowPin = Output<'static>;

const ROW_US: u64 = 500;
const PWM_STEP_US: u64 = 16;

/// Highest supported LED brightness. Zero means off.
pub const MAX_BRIGHTNESS: u8 = (ROW_US / PWM_STEP_US) as u8 - 1;

/// Per-LED brightness in the same row and column order as [`Fb`].
pub type BrightnessFrame = [[u8; COLS]; ROWS];

pub struct LedMatrix {
    pub columns: [ColPin; COLS],
    pub rows: [RowPin; ROWS],
}

impl LedMatrix {
    pub fn new(p: ch32_hal::Peripherals) -> Self {
        Self::new_with_i2c_pins(p).0
    }

    /// Initialize the matrix and return the unused I²C1 pins (SCL, SDA).
    pub fn new_with_i2c_pins(
        p: ch32_hal::Peripherals,
    ) -> (
        Self,
        ch32_hal::Peri<'static, ch32_hal::peripherals::PB8>,
        ch32_hal::Peri<'static, ch32_hal::peripherals::PB9>,
    ) {
        let matrix = Self {
            columns: [
                Output::new(p.PB5, Level::Low, Speed::Low),
                Output::new(p.PB4, Level::Low, Speed::Low),
                Output::new(p.PB3, Level::Low, Speed::Low),
                Output::new(p.PA15, Level::Low, Speed::Low),
                Output::new(p.PA0, Level::Low, Speed::Low),
                Output::new(p.PA1, Level::Low, Speed::Low),
                Output::new(p.PA12, Level::Low, Speed::Low),
                Output::new(p.PA11, Level::Low, Speed::Low),
                Output::new(p.PA10, Level::Low, Speed::Low),
                Output::new(p.PA9, Level::Low, Speed::Low),
                Output::new(p.PA8, Level::Low, Speed::Low),
                Output::new(p.PB15, Level::Low, Speed::Low),
                Output::new(p.PB14, Level::Low, Speed::Low),
                Output::new(p.PB13, Level::Low, Speed::Low),
                Output::new(p.PB12, Level::Low, Speed::Low),
                Output::new(p.PB11, Level::Low, Speed::Low),
            ],
            rows: [
                Output::new(p.PB10, Level::Low, Speed::Low),
                Output::new(p.PB1, Level::Low, Speed::Low),
                Output::new(p.PB0, Level::Low, Speed::Low),
                Output::new(p.PA7, Level::Low, Speed::Low),
                Output::new(p.PA6, Level::Low, Speed::Low),
                Output::new(p.PA5, Level::Low, Speed::Low),
                Output::new(p.PA4, Level::Low, Speed::Low),
                Output::new(p.PA3, Level::Low, Speed::Low),
            ],
        };
        (matrix, p.PB8, p.PB9)
    }

    /// Scan the framebuffer once across all rows.
    /// Positions without a fitted LED are ignored.
    pub async fn scan_once(&mut self, fb: &Fb) {
        for row in 0..ROWS {
            for col in 0..COLS {
                if fb[row][col] && led_exists(row, col) {
                    self.columns[col].set_high();
                }
            }
            self.rows[row].set_high();
            Timer::after_micros(ROW_US).await;
            self.rows[row].set_low();
            for col in self.columns.iter_mut() {
                col.set_low();
            }
        }
    }

    /// Scan a brightness frame once with pulse-width modulation within each row.
    /// Positions without an LED are ignored. Values above [MAX_BRIGHTNESS] are clamped.
    pub async fn scan_brightness(&mut self, frame: &BrightnessFrame) {
        for (row, requested) in frame.iter().enumerate() {
            let mut levels = [0; COLS];
            let mut cutoff = u8::MAX;
            for (col, &level) in requested.iter().enumerate() {
                if level != 0 && led_exists(row, col) {
                    let level = level.min(MAX_BRIGHTNESS);
                    levels[col] = level;
                    self.columns[col].set_high();
                    cutoff = cutoff.min(level);
                }
            }

            let start = Instant::now();
            if cutoff != u8::MAX {
                self.rows[row].set_high();
                // Use deadlines from the same row start so software overhead
                // between pulses doesn't accumulate into the row time.
                while cutoff != u8::MAX {
                    let on_time = Duration::from_micros(u64::from(cutoff) * PWM_STEP_US);
                    Timer::at(start + on_time).await;

                    let mut next_cutoff = u8::MAX;
                    for (col, &level) in levels.iter().enumerate() {
                        if level == cutoff {
                            self.columns[col].set_low();
                        } else if level > cutoff {
                            next_cutoff = next_cutoff.min(level);
                        }
                    }
                    cutoff = next_cutoff;
                }
                self.rows[row].set_low();
            }
            Timer::at(start + Duration::from_micros(ROW_US)).await;
        }
    }

    /// Scan the framebuffer N times for visual persistence.
    pub async fn scan(&mut self, fb: &Fb, repeats: u32) {
        for _ in 0..repeats {
            self.scan_once(fb).await;
        }
    }
}

/// Xorshift32 PRNG
pub struct Rng(pub u32);

impl Rng {
    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// 5x8 bitmap font for ASCII 0x20..0x7E.
/// Each character is 5 columns, one byte per column, MSB = top row.
pub mod font {
    pub const FONT_W: usize = 5;
    pub const CHAR_SPACING: usize = 1;

    const GLYPHS: [[u8; FONT_W]; 95] = [
        [0x00, 0x00, 0x00, 0x00, 0x00], // ' '
        [0x00, 0x00, 0x5F, 0x00, 0x00], // '!'
        [0x00, 0x07, 0x00, 0x07, 0x00], // '"'
        [0x14, 0x7F, 0x14, 0x7F, 0x14], // '#'
        [0x24, 0x2A, 0x7F, 0x2A, 0x12], // '$'
        [0x23, 0x13, 0x08, 0x64, 0x62], // '%'
        [0x36, 0x49, 0x55, 0x22, 0x50], // '&'
        [0x00, 0x05, 0x03, 0x00, 0x00], // '''
        [0x00, 0x1C, 0x22, 0x41, 0x00], // '('
        [0x00, 0x41, 0x22, 0x1C, 0x00], // ')'
        [0x08, 0x2A, 0x1C, 0x2A, 0x08], // '*'
        [0x08, 0x08, 0x3E, 0x08, 0x08], // '+'
        [0x00, 0x50, 0x30, 0x00, 0x00], // ','
        [0x08, 0x08, 0x08, 0x08, 0x08], // '-'
        [0x00, 0x60, 0x60, 0x00, 0x00], // '.'
        [0x20, 0x10, 0x08, 0x04, 0x02], // '/'
        [0x3E, 0x51, 0x49, 0x45, 0x3E], // '0'
        [0x00, 0x42, 0x7F, 0x40, 0x00], // '1'
        [0x42, 0x61, 0x51, 0x49, 0x46], // '2'
        [0x21, 0x41, 0x45, 0x4B, 0x31], // '3'
        [0x18, 0x14, 0x12, 0x7F, 0x10], // '4'
        [0x27, 0x45, 0x45, 0x45, 0x39], // '5'
        [0x3C, 0x4A, 0x49, 0x49, 0x30], // '6'
        [0x01, 0x71, 0x09, 0x05, 0x03], // '7'
        [0x36, 0x49, 0x49, 0x49, 0x36], // '8'
        [0x06, 0x49, 0x49, 0x29, 0x1E], // '9'
        [0x00, 0x36, 0x36, 0x00, 0x00], // ':'
        [0x00, 0x56, 0x36, 0x00, 0x00], // ';'
        [0x00, 0x08, 0x14, 0x22, 0x41], // '<'
        [0x14, 0x14, 0x14, 0x14, 0x14], // '='
        [0x41, 0x22, 0x14, 0x08, 0x00], // '>'
        [0x02, 0x01, 0x51, 0x09, 0x06], // '?'
        [0x32, 0x49, 0x79, 0x41, 0x3E], // '@'
        [0x7E, 0x11, 0x11, 0x11, 0x7E], // 'A'
        [0x7F, 0x49, 0x49, 0x49, 0x36], // 'B'
        [0x3E, 0x41, 0x41, 0x41, 0x22], // 'C'
        [0x7F, 0x41, 0x41, 0x22, 0x1C], // 'D'
        [0x7F, 0x49, 0x49, 0x49, 0x41], // 'E'
        [0x7F, 0x09, 0x09, 0x01, 0x01], // 'F'
        [0x3E, 0x41, 0x41, 0x51, 0x32], // 'G'
        [0x7F, 0x08, 0x08, 0x08, 0x7F], // 'H'
        [0x00, 0x41, 0x7F, 0x41, 0x00], // 'I'
        [0x20, 0x40, 0x41, 0x3F, 0x01], // 'J'
        [0x7F, 0x08, 0x14, 0x22, 0x41], // 'K'
        [0x7F, 0x40, 0x40, 0x40, 0x40], // 'L'
        [0x7F, 0x02, 0x04, 0x02, 0x7F], // 'M'
        [0x7F, 0x04, 0x08, 0x10, 0x7F], // 'N'
        [0x3E, 0x41, 0x41, 0x41, 0x3E], // 'O'
        [0x7F, 0x09, 0x09, 0x09, 0x06], // 'P'
        [0x3E, 0x41, 0x51, 0x21, 0x5E], // 'Q'
        [0x7F, 0x09, 0x19, 0x29, 0x46], // 'R'
        [0x46, 0x49, 0x49, 0x49, 0x31], // 'S'
        [0x01, 0x01, 0x7F, 0x01, 0x01], // 'T'
        [0x3F, 0x40, 0x40, 0x40, 0x3F], // 'U'
        [0x1F, 0x20, 0x40, 0x20, 0x1F], // 'V'
        [0x7F, 0x20, 0x18, 0x20, 0x7F], // 'W'
        [0x63, 0x14, 0x08, 0x14, 0x63], // 'X'
        [0x03, 0x04, 0x78, 0x04, 0x03], // 'Y'
        [0x61, 0x51, 0x49, 0x45, 0x43], // 'Z'
        [0x00, 0x00, 0x7F, 0x41, 0x41], // '['
        [0x02, 0x04, 0x08, 0x10, 0x20], // '\'
        [0x41, 0x41, 0x7F, 0x00, 0x00], // ']'
        [0x04, 0x02, 0x01, 0x02, 0x04], // '^'
        [0x40, 0x40, 0x40, 0x40, 0x40], // '_'
        [0x00, 0x01, 0x02, 0x04, 0x00], // '`'
        [0x20, 0x54, 0x54, 0x54, 0x78], // 'a'
        [0x7F, 0x48, 0x44, 0x44, 0x38], // 'b'
        [0x38, 0x44, 0x44, 0x44, 0x20], // 'c'
        [0x38, 0x44, 0x44, 0x48, 0x7F], // 'd'
        [0x38, 0x54, 0x54, 0x54, 0x18], // 'e'
        [0x08, 0x7E, 0x09, 0x01, 0x02], // 'f'
        [0x08, 0x14, 0x54, 0x54, 0x3C], // 'g'
        [0x7F, 0x08, 0x04, 0x04, 0x78], // 'h'
        [0x00, 0x44, 0x7D, 0x40, 0x00], // 'i'
        [0x20, 0x40, 0x44, 0x3D, 0x00], // 'j'
        [0x00, 0x7F, 0x10, 0x28, 0x44], // 'k'
        [0x00, 0x41, 0x7F, 0x40, 0x00], // 'l'
        [0x7C, 0x04, 0x18, 0x04, 0x78], // 'm'
        [0x7C, 0x08, 0x04, 0x04, 0x78], // 'n'
        [0x38, 0x44, 0x44, 0x44, 0x38], // 'o'
        [0x7C, 0x14, 0x14, 0x14, 0x08], // 'p'
        [0x08, 0x14, 0x14, 0x18, 0x7C], // 'q'
        [0x7C, 0x08, 0x04, 0x04, 0x08], // 'r'
        [0x48, 0x54, 0x54, 0x54, 0x20], // 's'
        [0x04, 0x3F, 0x44, 0x40, 0x20], // 't'
        [0x3C, 0x40, 0x40, 0x20, 0x7C], // 'u'
        [0x1C, 0x20, 0x40, 0x20, 0x1C], // 'v'
        [0x3C, 0x40, 0x30, 0x40, 0x3C], // 'w'
        [0x44, 0x28, 0x10, 0x28, 0x44], // 'x'
        [0x0C, 0x50, 0x50, 0x50, 0x3C], // 'y'
        [0x44, 0x64, 0x54, 0x4C, 0x44], // 'z'
        [0x00, 0x08, 0x36, 0x41, 0x00], // '{'
        [0x00, 0x00, 0x7F, 0x00, 0x00], // '|'
        [0x00, 0x41, 0x36, 0x08, 0x00], // '}'
        [0x08, 0x08, 0x2A, 0x1C, 0x08], // '~'
    ];

    pub fn glyph(ch: char) -> &'static [u8; FONT_W] {
        let idx = ch as usize;
        if idx >= 0x20 && idx <= 0x7E {
            &GLYPHS[idx - 0x20]
        } else {
            &GLYPHS[0]
        }
    }
}
