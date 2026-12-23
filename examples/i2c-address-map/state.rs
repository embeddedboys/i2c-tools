#[cfg(test)]
#[allow(dead_code)]
#[path = "../../src/led_layout.rs"]
mod led_layout;

#[cfg(not(test))]
use i2c_tools::{
    COLS, I2C_ADDRESS_MAX, I2C_ADDRESS_MIN, ROWS, VALID_LED_COUNT, address_to_position,
};
#[cfg(test)]
use led_layout::{
    COLS, I2C_ADDRESS_MAX, I2C_ADDRESS_MIN, ROWS, VALID_LED_COUNT, address_to_position,
};

const HIGHLIGHT_MS: u64 = 600;
const MISSES_TO_REMOVE: u8 = 2;

pub fn sweep_addresses() -> core::ops::RangeInclusive<u8> {
    I2C_ADDRESS_MIN..=I2C_ADDRESS_MAX
}

#[derive(Clone, Copy)]
pub enum ProbeResult {
    Ack,
    Nack,
    BusUnavailable,
}

#[derive(Clone, Copy)]
struct Device {
    present: bool,
    misses: u8,
    first_seen_ms: u64,
}

impl Device {
    const ABSENT: Self = Self {
        present: false,
        misses: 0,
        first_seen_ms: 0,
    };
}

pub struct AddressMap {
    devices: [Device; VALID_LED_COUNT],
}

impl AddressMap {
    pub const fn new() -> Self {
        Self {
            devices: [Device::ABSENT; VALID_LED_COUNT],
        }
    }

    pub fn observe(&mut self, address: u8, result: ProbeResult, now_ms: u64) {
        if !sweep_addresses().contains(&address) {
            return;
        }
        let device = &mut self.devices[usize::from(address - I2C_ADDRESS_MIN)];
        match result {
            ProbeResult::Ack => {
                if !device.present {
                    device.present = true;
                    device.first_seen_ms = now_ms;
                }
                device.misses = 0;
            }
            ProbeResult::Nack if device.present => {
                device.misses += 1;
                if device.misses >= MISSES_TO_REMOVE {
                    *device = Device::ABSENT;
                }
            }
            ProbeResult::Nack | ProbeResult::BusUnavailable => {}
        }
    }

    pub fn frame(&self, now_ms: u64, max_brightness: u8) -> [[u8; COLS]; ROWS] {
        let mut frame = [[0; COLS]; ROWS];
        for (address, device) in sweep_addresses().zip(&self.devices) {
            if device.present {
                let Some((row, col)) = address_to_position(address) else {
                    continue;
                };
                let highlight = now_ms.saturating_sub(device.first_seen_ms) < HIGHLIGHT_MS;
                frame[row][col] = if highlight {
                    max_brightness
                } else {
                    max_brightness / 2
                };
            }
        }
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: u8 = 0x3c;

    fn level(map: &AddressMap, now_ms: u64) -> u8 {
        let (row, col) = address_to_position(ADDRESS).unwrap();
        map.frame(now_ms, 30)[row][col]
    }

    #[test]
    fn highlight_is_not_restarted_by_another_ack() {
        let mut map = AddressMap::new();
        map.observe(ADDRESS, ProbeResult::Ack, 0);
        map.observe(ADDRESS, ProbeResult::Ack, 550);
        assert_eq!(level(&map, 599), 30);
        assert_eq!(level(&map, 600), 15);
    }

    #[test]
    fn transient_misses_and_bus_faults_do_not_hide_a_device() {
        let mut map = AddressMap::new();
        map.observe(ADDRESS, ProbeResult::Ack, 0);
        for _ in 0..10 {
            map.observe(ADDRESS, ProbeResult::BusUnavailable, 700);
        }
        map.observe(ADDRESS, ProbeResult::Nack, 710);
        assert_eq!(level(&map, 711), 15);
        map.observe(ADDRESS, ProbeResult::Ack, 720);
        map.observe(ADDRESS, ProbeResult::Nack, 730);
        assert_eq!(level(&map, 731), 15);
        map.observe(ADDRESS, ProbeResult::Nack, 740);
        assert_eq!(level(&map, 741), 0);
        map.observe(ADDRESS, ProbeResult::Ack, 750);
        assert_eq!(level(&map, 751), 30);
    }

    #[test]
    fn map_covers_exactly_the_fitted_leds() {
        let mut map = AddressMap::new();
        for address in 0..=u8::MAX {
            map.observe(address, ProbeResult::Ack, 0);
        }
        let frame = map.frame(0, 30);
        for (row, levels) in frame.iter().enumerate() {
            for (col, &level) in levels.iter().enumerate() {
                assert_eq!(level == 30, led_layout::led_exists(row, col));
            }
        }
    }
}
