#![no_std]
#![no_main]

#[path = "i2c-address-map/state.rs"]
mod state;

use ch32_hal::gpio::{Level, OutputOpenDrain, Speed};
use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, block_for};
use i2c_tools::{LedMatrix, MAX_BRIGHTNESS};
use panic_halt as _;
use state::{AddressMap, ProbeResult, sweep_addresses};

const HALF_PERIOD: Duration = Duration::from_micros(5);
const PROBE_TIMEOUT: Duration = Duration::from_micros(250);

/// A short address-only probe on PB8/PB9. Use an otherwise idle, single-master
/// I²C bus with pull-up resistors. A released GPIO never drives a line high.
struct AddressProbe {
    scl: OutputOpenDrain<'static>,
    sda: OutputOpenDrain<'static>,
}

impl AddressProbe {
    fn probe(&mut self, address: u8) -> ProbeResult {
        let result = self.transfer(address, Instant::now() + PROBE_TIMEOUT);
        // Release both outputs even if the clock is stuck or arbitration was lost.
        self.sda.set_high();
        self.scl.set_high();
        match result {
            Ok(true) => ProbeResult::Ack,
            Ok(false) => ProbeResult::Nack,
            Err(()) => ProbeResult::BusUnavailable,
        }
    }

    fn idle(&self) -> bool {
        self.scl.is_high() && self.sda.is_high()
    }

    fn raise_clock(&mut self, deadline: Instant) -> Result<(), ()> {
        self.scl.set_high();
        // A slave may hold SCL low to stretch the clock. Use one deadline for
        // the whole probe so a series of stretches cannot extend a display gap.
        while Instant::now() < deadline {
            if self.scl.is_high() {
                return Ok(());
            }
        }
        Err(())
    }

    fn transfer(&mut self, address: u8, deadline: Instant) -> Result<bool, ()> {
        if !self.idle() {
            return Err(());
        }
        block_for(HALF_PERIOD);
        if !self.idle() {
            return Err(());
        }

        // START: lower SDA while SCL is high. Send only the address and write bit.
        self.sda.set_low();
        block_for(HALF_PERIOD);
        self.scl.set_low();
        let address_byte = address << 1;
        for bit in (0..8).rev() {
            let released = address_byte & (1 << bit) != 0;
            self.sda.set_level(Level::from(released));
            block_for(HALF_PERIOD);
            self.raise_clock(deadline)?;
            block_for(HALF_PERIOD);
            if released && self.sda.is_low() {
                return Err(()); // Another driver asserted SDA. Do not send STOP.
            }
            self.scl.set_low();
        }

        // Ninth clock: the device pulls SDA low to acknowledge its address.
        self.sda.set_high();
        block_for(HALF_PERIOD);
        self.raise_clock(deadline)?;
        block_for(HALF_PERIOD);
        let acknowledged = self.sda.is_low();
        self.scl.set_low();

        // Always issue STOP after a completed ACK or NACK. No data byte is sent.
        self.sda.set_low();
        block_for(HALF_PERIOD);
        self.raise_clock(deadline)?;
        block_for(HALF_PERIOD);
        self.sda.set_high();
        block_for(HALF_PERIOD);
        if self.idle() {
            Ok(acknowledged)
        } else {
            Err(())
        }
    }
}

#[embassy_executor::main(entry = "ch32_hal::entry")]
async fn main(_spawner: Spawner) -> ! {
    let mut config = ch32_hal::Config::default();
    config.rcc = ch32_hal::rcc::Config::SYSCLK_FREQ_144MHZ_HSE;
    let (mut led, scl, sda) = LedMatrix::new_with_i2c_pins(ch32_hal::init(config));
    let mut bus = AddressProbe {
        scl: OutputOpenDrain::new(scl, Level::High, Speed::Low),
        sda: OutputOpenDrain::new(sda, Level::High, Speed::Low),
    };
    let mut map = AddressMap::new();

    loop {
        for address in sweep_addresses() {
            let now_ms = Instant::now().as_millis();
            led.scan_brightness(&map.frame(now_ms, MAX_BRIGHTNESS))
                .await;
            // Every row is off before the bounded bus probe starts.
            map.observe(address, bus.probe(address), Instant::now().as_millis());
        }
    }
}
