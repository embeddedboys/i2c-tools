//! Ordinary CH32V203 Flash operations for the USB loader.
//!
//! Call these functions from the loader polling loop. No interrupt or other
//! code may access the Flash controller while an operation is in progress.
//! Initialize the controller with the loader's 96 MHz SYSCLK before using it.

use ch32_hal::pac::{FLASH, flash::regs};
use core::ptr::{read_volatile, write_volatile};

pub const PAGE_SIZE: u32 = 4096;
pub const APP_START: u32 = 0x0800_3000;
pub const META_START: u32 = 0x0800_f000;
pub const FLASH_END: u32 = 0x0801_0000;

const KEY1: u32 = 0x4567_0123;
const KEY2: u32 = 0xcdef_89ab;
// Unlike most NOR Flash, CH32V203 does not read back all ones after an erase.
// WCH CH32FV2x_V3x reference manual v2.5, sections 32.4.3 and 32.5.4.
const ERASED: u16 = 0xe339;
const ERASED_WORD: u32 = 0xe339_e339;

// The same bank serves instructions and writes. Instruction fetch may stall
// until the current operation finishes, so this is only a poll count limit.
const BUSY_POLLS: u32 = 1_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    OutOfRange,
    Unaligned,
    Locked,
    Busy,
    ReadMode,
    WriteProtected,
    Incomplete,
    NotErased,
    Verify,
}

fn range_check(address: u32, length: usize) -> Result<(), Error> {
    let length = u32::try_from(length).map_err(|_| Error::OutOfRange)?;
    let end = address.checked_add(length).ok_or(Error::OutOfRange)?;
    let in_application = (APP_START..META_START).contains(&address) && end <= META_START;
    let in_metadata = (META_START..FLASH_END).contains(&address) && end <= FLASH_END;
    if !in_application && !in_metadata {
        return Err(Error::OutOfRange);
    }
    Ok(())
}

fn wait_idle() -> Result<regs::Statr, Error> {
    for _ in 0..BUSY_POLLS {
        let status = FLASH.statr().read();
        if !status.bsy() {
            return Ok(status);
        }
    }
    Err(Error::Busy)
}

fn clear_status() {
    // These status bits are write-one-to-clear. Never read-modify-write STATR.
    FLASH.statr().write(|w| {
        w.set_wrprterr(true);
        w.set_eop(true);
    });
}

fn check_completion() -> Result<(), Error> {
    let status = wait_idle()?;
    clear_status();
    if status.wrprterr() {
        return Err(Error::WriteProtected);
    }
    if !status.eop() {
        return Err(Error::Incomplete);
    }
    Ok(())
}

struct Unlocked;

impl Unlocked {
    fn acquire() -> Result<Self, Error> {
        wait_idle()?;
        if FLASH.ctlr().read().lock() {
            FLASH.keyr().write(|w| w.set_keyr(KEY1));
            FLASH.keyr().write(|w| w.set_keyr(KEY2));
            if FLASH.ctlr().read().lock() {
                return Err(Error::Locked);
            }
        }
        FLASH.ctlr().modify(|w| {
            w.set_pg(false);
            w.set_per(false);
        });
        clear_status();
        Ok(Self)
    }
}

impl Drop for Unlocked {
    fn drop(&mut self) {
        // A timed-out operation may still be running, and CTLR cannot be
        // written while Busy. The next acquire waits and clears both modes.
        if FLASH.statr().read().bsy() {
            return;
        }
        FLASH.ctlr().modify(|w| {
            w.set_pg(false);
            w.set_per(false);
            w.set_flock(true);
            w.set_lock(true);
        });
    }
}

pub fn init() -> Result<(), Error> {
    // The manual requires Flash access <= 60 MHz and enhanced reads off
    // before erasing or programming. With 96 MHz SYSCLK, SCKMOD=0 gives
    // 48 MHz. Changing EHMOD/SCKMOD requires both controller locks open.
    let control = FLASH.ctlr().read();
    if !control.sckmode() && !control.enhancemode() && !FLASH.statr().read().enhance_mod_sta() {
        return Ok(());
    }
    let _unlocked = Unlocked::acquire()?;
    if FLASH.ctlr().read().flock() {
        FLASH.modekeyr().write(|w| w.set_modekeyr(KEY1));
        FLASH.modekeyr().write(|w| w.set_modekeyr(KEY2));
        if FLASH.ctlr().read().flock() {
            return Err(Error::Locked);
        }
    }
    FLASH.ctlr().modify(|w| {
        w.set_sckmode(false);
        w.set_enhancemode(false);
    });
    FLASH.ctlr().modify(|w| w.set_rsenact(true));
    for _ in 0..BUSY_POLLS {
        if !FLASH.ctlr().read().sckmode() && !FLASH.statr().read().enhance_mod_sta() {
            return Ok(());
        }
    }
    Err(Error::ReadMode)
}

pub fn erase_page(address: u32) -> Result<(), Error> {
    if !address.is_multiple_of(PAGE_SIZE) {
        return Err(Error::Unaligned);
    }
    range_check(address, PAGE_SIZE as usize)?;

    {
        let _unlocked = Unlocked::acquire()?;
        FLASH.ctlr().modify(|w| w.set_per(true));
        FLASH.addr().write(|w| w.set_far(address));
        FLASH.ctlr().modify(|w| w.set_strt(true));
        check_completion()?;
    }

    for address in (address..address + PAGE_SIZE).step_by(4) {
        // SAFETY: Erase address and full page were validated above.
        if unsafe { read_volatile(address as *const u32) } != ERASED_WORD {
            return Err(Error::Verify);
        }
    }
    Ok(())
}

pub fn program(address: u32, data: &[u8]) -> Result<(), Error> {
    if !address.is_multiple_of(2) || !data.len().is_multiple_of(2) {
        return Err(Error::Unaligned);
    }
    range_check(address, data.len())?;

    let halfwords = data.chunks_exact(2).enumerate().map(|(i, bytes)| {
        (
            (address as usize + i * 2) as *mut u16,
            u16::from_le_bytes([bytes[0], bytes[1]]),
        )
    });

    // Check the whole packet before programming any part of it. Matching
    // halfwords may be sent again if the host missed the prior status reply.
    let mut needs_programming = false;
    for (ptr, value) in halfwords.clone() {
        // SAFETY: All halfword addresses are aligned and in the checked range.
        let old = unsafe { read_volatile(ptr) };
        if old != value {
            if old != ERASED {
                return Err(Error::NotErased);
            }
            needs_programming = true;
        }
    }
    if !needs_programming {
        return Ok(());
    }

    let _unlocked = Unlocked::acquire()?;
    for (ptr, value) in halfwords {
        // SAFETY: All halfword addresses are aligned and in the checked range.
        if unsafe { read_volatile(ptr) } == value {
            continue;
        }
        FLASH.ctlr().modify(|w| w.set_pg(true));
        // SAFETY: The address was checked and the controller is unlocked and
        // configured for a single aligned halfword program operation.
        unsafe { write_volatile(ptr, value) };
        check_completion()?;
        FLASH.ctlr().modify(|w| w.set_pg(false));
        // SAFETY: The operation has finished and the address is valid.
        if unsafe { read_volatile(ptr) } != value {
            return Err(Error::Verify);
        }
    }
    Ok(())
}

pub fn read(address: u32, output: &mut [u8]) -> Result<(), Error> {
    range_check(address, output.len())?;
    for (i, byte) in output.iter_mut().enumerate() {
        // SAFETY: Each byte is in the checked Flash range. Volatile reads
        // avoid retaining references into memory that can be programmed.
        *byte = unsafe { read_volatile((address as usize + i) as *const u8) };
    }
    Ok(())
}
