#![no_std]
#![no_main]

mod flash;
mod update;
mod usb;

use ch32_hal::pac::{RCC, SYSTICK, rcc::vals::Sw, systick::vals::Stclk};
use ch32_hal::rcc::{self, APBPrescaler, Pll, PllMul, PllPreDiv};
use core::arch::asm;
use panic_halt as _;
use update::{Storage, Update};
use usb::{Request, Usb};

const TICKS_PER_MS: u32 = 96_000;
const BOOT_WINDOW: u32 = 4_000 * TICKS_PER_MS;
const REBOOT_DELAY: u32 = 100 * TICKS_PER_MS;
const REBOOT_LIMIT: u32 = 500 * TICKS_PER_MS;

struct Flash;

impl Storage for Flash {
    const APP_START: u32 = flash::APP_START;
    const META_START: u32 = flash::META_START;
    const PAGE_SIZE: u32 = flash::PAGE_SIZE;

    fn erase(&mut self, address: u32) -> bool {
        flash::erase_page(address).is_ok()
    }

    fn program(&mut self, address: u32, data: &[u8]) -> bool {
        flash::program(address, data).is_ok()
    }

    fn read(&self, address: u32, data: &mut [u8]) -> bool {
        flash::read(address, data).is_ok()
    }
}

#[ch32_hal::entry]
fn main() -> ! {
    // The loader polls USB. Leave Embassy timers and peripheral IRQs disabled.
    restore_hsi();
    let mut clock = rcc::Config::SYSCLK_FREQ_96MHZ_HSE;
    // This board has an 8 MHz crystal. The HAL's preset uses a 6x PLL.
    clock.pll = Some(Pll {
        prediv: PllPreDiv::DIV1,
        mul: PllMul::MUL12,
    });
    clock.apb1_pre = APBPrescaler::DIV2;
    unsafe { rcc::init(clock) };
    flash::init().expect("Flash configuration");
    SYSTICK.ctlr().write(|w| {
        w.set_stclk(Stclk::HCLK);
        w.set_ste(true);
    });
    let mut update = Update::new(Flash);
    let mut usb = unsafe { Usb::new() };
    let started = now();
    let mut allow_auto_boot = update.valid();
    let mut reboot_requested = None;
    let mut reboot_acknowledged = None;

    loop {
        if let Some(request) = usb.poll() {
            if reboot_requested.is_none() {
                match handle(&mut update, &mut usb, &request) {
                    Action::Update => allow_auto_boot = false,
                    Action::Reboot => reboot_requested = Some(now()),
                    Action::None => {}
                }
            } else {
                usb.stall();
            }
        }
        if let Some(requested) = reboot_requested {
            if usb.idle() && reboot_acknowledged.is_none() {
                reboot_acknowledged = Some(now());
            }
            if reboot_acknowledged.is_some_and(|ack| elapsed(ack) >= REBOOT_DELAY)
                || elapsed(requested) >= REBOOT_LIMIT
            {
                start_app(&mut usb);
            }
        }
        if reboot_requested.is_none()
            && allow_auto_boot
            && update.valid()
            && elapsed(started) >= BOOT_WINDOW
        {
            start_app(&mut usb);
        }
    }
}

fn now() -> u32 {
    SYSTICK.cntl().read()
}

fn elapsed(start: u32) -> u32 {
    now().wrapping_sub(start)
}

enum Action {
    None,
    Update,
    Reboot,
}

fn handle(update: &mut Update<Flash>, usb: &mut Usb, request: &Request) -> Action {
    let data = request.data();
    let mut action = Action::None;
    let accepted = match (
        request.request_type,
        request.request,
        request.value,
        request.index,
        request.length,
    ) {
        (0xc0, 1, 0, 0, 16) => {
            let mut info = [0; 16];
            info[..4].copy_from_slice(b"I2CL");
            info[4] = 1;
            info[6] = u8::from(update.valid());
            info[8..12].copy_from_slice(&Flash::APP_START.to_le_bytes());
            info[12..16].copy_from_slice(&Flash::CAPACITY.to_le_bytes());
            usb.respond(&info);
            return Action::None;
        }
        (0x40, 2, 0, 0, 8) => {
            let length = u32::from_le_bytes(data[..4].try_into().unwrap());
            let crc = u32::from_le_bytes(data[4..].try_into().unwrap());
            let accepted = update.begin(length, crc);
            if accepted {
                action = Action::Update;
            }
            accepted
        }
        (0x40, 3, offset, 0, 1..=64) => update.write(u32::from(offset), data),
        (0x40, 4, 0, 0, 0) => update.finish(),
        (0x40, 5, 0, 0, 0) if update.valid() => {
            action = Action::Reboot;
            true
        }
        _ => false,
    };
    if accepted {
        usb.ack();
    } else {
        usb.stall();
    }
    action
}

fn start_app(usb: &mut Usb) -> ! {
    usb.disconnect();
    qingke::register::gintenr::set_disable();
    SYSTICK.ctlr().write(|_| {});
    SYSTICK.sr().write(|_| {});
    SYSTICK.cnt().write_value(0);
    // The app's RCC init expects it can turn off and reconfigure PLL safely.
    restore_hsi();
    // Enter the application's reset code. It reinitializes SP, GP, RAM and mtvec.
    unsafe { asm!("jr {entry}", entry = in(reg) Flash::APP_START, options(noreturn)) }
}

fn restore_hsi() {
    RCC.ctlr().modify(|w| w.set_hsion(true));
    while !RCC.ctlr().read().hsirdy() {}
    RCC.cfgr0().modify(|w| w.set_sw(Sw::HSI));
    while RCC.cfgr0().read().sws() != Sw::HSI {}
    RCC.ctlr().modify(|w| {
        w.set_pllon(false);
        w.set_hseon(false);
    });
    while RCC.ctlr().read().pllrdy() || RCC.ctlr().read().hserdy() {}
    RCC.cfgr0().write(|_| {});
}
