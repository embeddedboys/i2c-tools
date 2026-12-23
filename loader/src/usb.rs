//! Polled USBFS device transport on PB6 (D−) and PB7 (D+).
//!
//! Only EP0 is enabled. The loader's vendor requests use at most one 64-byte
//! data packet each. Standard device requests are handled internally.

use ch32_hal::pac::{
    self,
    rcc::vals::Usbpre,
    usb::{Usbd, regs::UsbIntFg},
};
use core::{
    ptr::{addr_of_mut, read_volatile, write_volatile},
    sync::atomic::{Ordering, compiler_fence},
};

const MAX_PACKET: usize = 64;
const ACK: u8 = 0;
const NAK: u8 = 2;
const STALL: u8 = 3;
const TOKEN_OUT: u8 = 0;
const TOKEN_IN: u8 = 2;
const TOKEN_SETUP: u8 = 3;

const DEVICE_DESCRIPTOR: [u8; 18] = [
    18,
    1,
    0x00,
    0x02, // USB 2.0, full speed only
    0,
    0,
    0,
    MAX_PACKET as u8, // Class at interface level
    0x09,
    0x12,
    0x01,
    0x00, // pid.codes 1209:0001, development use only
    0x00,
    0x01,
    1,
    2,
    0,
    1, // Device release and string/configuration indexes
];
const CONFIGURATION_DESCRIPTOR: [u8; 18] = [
    9, 2, 18, 0, 1, 1, 0, 0x80, 50, // Configuration 1, bus powered, 100 mA
    9, 4, 0, 0, 0, 0xff, 0, 0, 0, // Interface 0, vendor class, EP0 only
];
const LANGUAGES: [u8; 4] = [4, 3, 0x09, 0x04]; // English (United States)
const MANUFACTURER: [u8; MAX_PACKET] = string_descriptor(b"Embedded Boys");
const PRODUCT: [u8; MAX_PACKET] = string_descriptor(b"i2c-tools USB Loader");

const fn string_descriptor(ascii: &[u8]) -> [u8; MAX_PACKET] {
    let mut descriptor = [0; MAX_PACKET];
    descriptor[0] = (2 + 2 * ascii.len()) as u8;
    descriptor[1] = 3;
    let mut i = 0;
    while i < ascii.len() {
        descriptor[2 + 2 * i] = ascii[i];
        i += 1;
    }
    descriptor
}

#[repr(align(4))]
struct DmaBuffer([u8; MAX_PACKET]);
static mut EP0_BUFFER: DmaBuffer = DmaBuffer([0; MAX_PACKET]);

#[derive(Clone, Copy)]
struct Setup {
    request_type: u8,
    request: u8,
    value: u16,
    index: u16,
    length: u16,
}

impl Setup {
    fn from_bytes(bytes: [u8; 8]) -> Self {
        Self {
            request_type: bytes[0],
            request: bytes[1],
            value: u16::from_le_bytes([bytes[2], bytes[3]]),
            index: u16::from_le_bytes([bytes[4], bytes[5]]),
            length: u16::from_le_bytes([bytes[6], bytes[7]]),
        }
    }

    fn request(self, payload: [u8; MAX_PACKET]) -> Request {
        Request {
            request_type: self.request_type,
            request: self.request,
            value: self.value,
            index: self.index,
            length: self.length,
            payload,
        }
    }
}

pub struct Request {
    pub request_type: u8,
    pub request: u8,
    pub value: u16,
    pub index: u16,
    pub length: u16,
    payload: [u8; MAX_PACKET],
}

impl Request {
    pub fn data(&self) -> &[u8] {
        if self.request_type == 0x40 {
            &self.payload[..usize::from(self.length)]
        } else {
            &[]
        }
    }
}

#[derive(Clone, Copy)]
enum StatusAction {
    None,
    Address(u8),
    Configure(u8),
}

#[derive(Clone, Copy)]
enum Stage {
    Idle,
    OutData(Setup),
    AwaitInReply(u16),
    AwaitOutReply,
    InData { send_zlp: bool },
    InStatus(StatusAction),
    OutStatus,
    Stalled,
}

pub struct Usb {
    regs: Usbd,
    stage: Stage,
    configuration: u8,
    active: bool,
}

impl Usb {
    /// # Safety
    /// The external 8 MHz clock must be driving a locked 96 MHz PLL. The
    /// caller must exclusively own USBFS, including its EP0 DMA buffer and IRQ.
    pub unsafe fn new() -> Self {
        unsafe {
            qingke::pfic::disable_interrupt(pac::Interrupt::USBHD as u8);
            qingke::pfic::unpend_interrupt(pac::Interrupt::USBHD as u8);
        }
        pac::RCC.cfgr0().modify(|r| r.set_usbpre(Usbpre::DIV2));
        // The PAC calls this gate OTG_EN. On the V203C8 it is USBFS, bit 12.
        pac::RCC.ahbpcenr().modify(|r| r.set_otg_en(true));
        let regs = unsafe { Usbd::from_ptr(pac::USBFS.as_ptr()) };
        regs.ctrl().write(|r| {
            r.set_reset_sie(true);
            r.set_clr_all(true);
        });
        qingke::riscv::asm::delay(960); // 10 us at 96 MHz, as in WCH's USBFS init
        regs.ctrl().write(|_| {});
        regs.udev_ctrl().write(|r| r.set_pd_dis(true));

        // WCH's manual calls EP0_DMA a word register. Pass the full SRAM address.
        unsafe { write_volatile(regs.as_ptr().cast::<u32>().add(4), dma_ptr() as u32) };

        let mut usb = Self {
            regs,
            stage: Stage::Idle,
            configuration: 0,
            active: true,
        };
        usb.bus_reset();
        regs.int_fg().write_value(UsbIntFg(0x1f));
        // Enable sources inside USBFS, but leave its PFIC IRQ masked. With
        // INT_BUSY set, hardware NAKs traffic while TRANSFER is pending.
        regs.int_en().write(|r| {
            r.set_transfer(true);
            r.set_bus_rst(true);
        });
        regs.ctrl().write(|r| {
            r.set_int_busy(true);
            r.set_dma_en(true);
            r.set_dev_pu_en(true);
        });
        regs.udev_ctrl().write(|r| {
            r.set_pd_dis(true);
            r.set_port_en(true);
        });
        usb
    }

    pub fn idle(&self) -> bool {
        matches!(self.stage, Stage::Idle | Stage::Stalled)
            && (!self.active || !self.regs.int_fg().read().transfer())
    }

    pub fn disconnect(&mut self) {
        self.regs.udev_ctrl().write(|r| r.set_pd_dis(true));
        self.regs.ctrl().write(|_| {});
        self.regs.int_en().write(|_| {});
        self.regs.int_fg().write_value(UsbIntFg(0x1f));
        unsafe { qingke::pfic::unpend_interrupt(pac::Interrupt::USBHD as u8) };
        pac::RCC.ahbpcenr().modify(|r| r.set_otg_en(false));
        self.active = false;
        self.stage = Stage::Idle;
        self.configuration = 0;
    }

    pub fn poll(&mut self) -> Option<Request> {
        if !self.active {
            return None;
        }
        let flags = self.regs.int_fg().read();
        if flags.bus_rst() || flags.fifo_ov() {
            self.bus_reset();
            self.regs.int_fg().write_value(UsbIntFg(flags.0 & 0x1f));
            return None;
        }
        if !flags.transfer() || matches!(self.stage, Stage::AwaitInReply(_) | Stage::AwaitOutReply)
        {
            return None;
        }

        let status = self.regs.int_st().read();
        let result = if status.mask_token() == TOKEN_SETUP {
            // USBFS does not provide a meaningful endpoint field for SETUP.
            self.setup()
        } else if status.mask_uis_endp() == 0 {
            match status.mask_token() {
                TOKEN_IN if !status.is_nak() => {
                    self.in_complete();
                    None
                }
                TOKEN_OUT if status.tog_ok() && !status.is_nak() => self.out_complete(),
                _ => None,
            }
        } else {
            None
        };
        if result.is_none() {
            self.clear_transfer();
        }
        result
    }

    /// Send up to one packet of vendor IN data, limited to the requested size.
    pub fn respond(&mut self, data: &[u8]) {
        if let Stage::AwaitInReply(requested) = self.stage {
            self.send_data(data, requested);
        } else {
            self.stall_ep0();
        }
        self.clear_transfer();
    }

    fn send_data(&mut self, data: &[u8], requested: u16) {
        let length = data.len().min(usize::from(requested));
        if length > MAX_PACKET {
            self.stall_ep0();
            return;
        }
        self.stage = Stage::InData {
            send_zlp: length == MAX_PACKET && usize::from(requested) > length,
        };
        for (index, byte) in data[..length].iter().enumerate() {
            // INT_BUSY holds the shared EP0 buffer until TRANSFER is cleared.
            // Volatile access is required because DMA also sees the buffer.
            unsafe { write_volatile(dma_ptr().add(index), *byte) };
        }
        compiler_fence(Ordering::Release);
        self.tx_packet(length as u8, true);
    }

    /// Complete a vendor OUT request with a zero-length IN status packet.
    pub fn ack(&mut self) {
        if matches!(self.stage, Stage::AwaitOutReply) {
            self.in_status(StatusAction::None);
        } else {
            self.stall_ep0();
        }
        self.clear_transfer();
    }

    pub fn stall(&mut self) {
        self.stall_ep0();
        self.clear_transfer();
    }

    fn clear_transfer(&self) {
        self.regs.int_fg().write(|r| r.set_transfer(true));
    }

    fn stall_ep0(&mut self) {
        self.set_tx(STALL, true);
        self.set_rx(STALL, true);
        self.stage = Stage::Stalled;
    }

    fn bus_reset(&mut self) {
        self.regs.dev_ad().write(|_| {});
        self.regs.uep4_1_mod().write(|_| {});
        self.regs.uep2_3_mod().write(|_| {});
        self.regs.uep5_6_mod().write(|_| {});
        self.regs.uep7_mod().write(|_| {});
        self.configuration = 0;
        self.complete();
    }

    fn setup(&mut self) -> Option<Request> {
        // Another SETUP aborts the previous control transfer, including stalls.
        self.set_tx(NAK, true);
        self.set_rx(NAK, true);
        // The USBFS SETUP event identifies a fixed eight-byte packet in EP0
        // DMA. RX_LEN is used for OUT data packets and can be stale at SETUP.
        let setup = Setup::from_bytes(read_packet::<8>(8));
        match setup.request_type {
            0xc0 if self.configuration != 0 && setup.length != 0 => {
                self.stage = Stage::AwaitInReply(setup.length);
                Some(setup.request([0; MAX_PACKET]))
            }
            0x40 if self.configuration != 0 => match usize::from(setup.length) {
                0 => {
                    self.stage = Stage::AwaitOutReply;
                    Some(setup.request([0; MAX_PACKET]))
                }
                1..=MAX_PACKET => {
                    self.stage = Stage::OutData(setup);
                    self.set_rx(ACK, true);
                    None
                }
                _ => {
                    self.stall_ep0();
                    None
                }
            },
            _ => {
                self.standard_request(setup);
                None
            }
        }
    }

    fn standard_request(&mut self, setup: Setup) {
        let Setup {
            request_type,
            request,
            value,
            index,
            length,
        } = setup;
        match (request_type, request, value, index, length) {
            (0x80, 6, 0x0100, 0, 1..) => self.send_data(&DEVICE_DESCRIPTOR, length),
            (0x80, 6, 0x0200, 0, 1..) => self.send_data(&CONFIGURATION_DESCRIPTOR, length),
            (0x80, 6, 0x0300, 0, 1..) => self.send_data(&LANGUAGES, length),
            (0x80, 6, 0x0301, 0x0409, 1..) => {
                self.send_data(&MANUFACTURER[..MANUFACTURER[0] as usize], length)
            }
            (0x80, 6, 0x0302, 0x0409, 1..) => {
                self.send_data(&PRODUCT[..PRODUCT[0] as usize], length)
            }
            (0x00, 5, 0..=127, 0, 0) if self.configuration == 0 => {
                self.in_status(StatusAction::Address(value as u8));
            }
            (0x00, 9, 0..=1, 0, 0) if self.regs.dev_ad().read().mask_usb_addr() != 0 => {
                self.in_status(StatusAction::Configure(value as u8));
            }
            (0x80, 8, 0, 0, 1) => self.send_data(&[self.configuration], length),
            (0x80, 0, 0, 0, 2) | (0x82, 0, 0, 0 | 0x80, 2) => self.send_data(&[0, 0], length),
            (0x81, 0, 0, 0, 2) if self.configuration != 0 => self.send_data(&[0, 0], length),
            (0x81, 10, 0, 0, 1) if self.configuration != 0 => self.send_data(&[0], length),
            (0x01, 11, 0, 0, 0) if self.configuration != 0 => self.in_status(StatusAction::None),
            _ => self.stall_ep0(),
        }
    }

    fn in_complete(&mut self) {
        match self.stage {
            Stage::InData { send_zlp: true } => {
                self.stage = Stage::InData { send_zlp: false };
                self.tx_packet(0, false); // DATA0 following the full DATA1 packet
            }
            Stage::InData { send_zlp: false } => {
                self.stage = Stage::OutStatus;
                self.set_tx(NAK, false);
                self.set_rx(ACK, true);
            }
            Stage::InStatus(action) => {
                match action {
                    StatusAction::Address(address) => {
                        self.regs.dev_ad().write(|r| r.set_mask_usb_addr(address));
                    }
                    StatusAction::Configure(configuration) => self.configuration = configuration,
                    StatusAction::None => {}
                }
                self.complete();
            }
            _ => {}
        }
    }

    fn out_complete(&mut self) -> Option<Request> {
        let length = self.regs.rx_len().read().rx_len();
        match self.stage {
            Stage::OutData(setup) if length == setup.length => {
                let payload = read_packet::<MAX_PACKET>(usize::from(length));
                self.stage = Stage::AwaitOutReply;
                self.set_rx(ACK, false); // ACK a duplicate DATA1 without consuming it again.
                Some(setup.request(payload))
            }
            Stage::OutStatus if length == 0 => {
                self.complete();
                None
            }
            Stage::Idle => None,
            _ => {
                self.stall_ep0();
                None
            }
        }
    }

    fn in_status(&mut self, action: StatusAction) {
        self.stage = Stage::InStatus(action);
        self.tx_packet(0, true);
    }

    fn complete(&mut self) {
        self.set_rx(ACK, false);
        self.set_tx(NAK, false);
        self.stage = Stage::Idle;
    }

    fn tx_packet(&self, length: u8, data1: bool) {
        self.regs.uep_t_len(0).write_value(length);
        self.set_tx(ACK, data1);
    }

    fn set_tx(&self, response: u8, data1: bool) {
        self.regs.uep_tx_ctrl(0).write(|r| {
            r.set_mask_t_res(response);
            r.set_t_tog(data1);
        });
    }

    fn set_rx(&self, response: u8, data1: bool) {
        self.regs.uep_rx_ctrl(0).write(|r| {
            r.set_mask_r_res(response);
            r.set_r_tog(data1);
        });
    }
}

fn dma_ptr() -> *mut u8 {
    unsafe { addr_of_mut!(EP0_BUFFER.0).cast() }
}

fn read_packet<const N: usize>(length: usize) -> [u8; N] {
    let mut packet = [0; N];
    compiler_fence(Ordering::Acquire);
    for (index, byte) in packet[..length].iter_mut().enumerate() {
        // INT_BUSY holds the USB engine while this transfer is pending.
        *byte = unsafe { read_volatile(dma_ptr().add(index)) };
    }
    packet
}
