//! Flash-independent update logic. Metadata is the only record of a bootable image.

pub const PACKET_SIZE: usize = 64;
const VALID_MARKER: [u8; 4] = *b"I2C1";
const RECORD_SIZE: usize = 12;

pub trait Storage {
    const APP_START: u32;
    const META_START: u32;
    const PAGE_SIZE: u32;
    const CAPACITY: u32 = Self::META_START - Self::APP_START;

    fn erase(&mut self, address: u32) -> bool;
    fn program(&mut self, address: u32, data: &[u8]) -> bool;
    fn read(&self, address: u32, data: &mut [u8]) -> bool;
}

struct Upload {
    length: u32,
    crc: u32,
    written: u32,
}

pub struct Update<S> {
    storage: S,
    valid: bool,
    upload: Option<Upload>,
}

impl<S: Storage> Update<S> {
    pub fn new(storage: S) -> Self {
        let mut record = [0; RECORD_SIZE];
        let valid = storage.read(S::META_START, &mut record)
            && record[..4] == VALID_MARKER
            && verify(&storage, le_word(&record[4..8]), le_word(&record[8..12]));
        Self {
            storage,
            valid,
            upload: None,
        }
    }

    pub fn valid(&self) -> bool {
        self.valid
    }

    pub fn begin(&mut self, length: u32, crc: u32) -> bool {
        if !(4..=S::CAPACITY).contains(&length) {
            return false;
        }
        // Erase the boot record before touching the application. If power is
        // lost during the upload, the loader will stay available on reset.
        self.upload = None;
        self.valid = false;
        if !self.storage.erase(S::META_START) {
            return false;
        }
        self.upload = Some(Upload {
            length,
            crc,
            written: 0,
        });
        true
    }

    pub fn write(&mut self, offset: u32, data: &[u8]) -> bool {
        let Some(upload) = self.upload.as_mut() else {
            return false;
        };
        // Fixed-size packets keep page erases aligned and bound all writes.
        let expected = (upload.length - upload.written).min(PACKET_SIZE as u32);
        if offset != upload.written || expected == 0 || data.len() != expected as usize {
            return false;
        }
        let address = S::APP_START + offset;
        let mut padded = [0xff; PACKET_SIZE];
        padded[..data.len()].copy_from_slice(data);
        if (offset.is_multiple_of(S::PAGE_SIZE) && !self.storage.erase(address))
            || !self
                .storage
                .program(address, &padded[..data.len().next_multiple_of(2)])
        {
            self.upload = None;
            return false;
        }
        upload.written += expected;
        true
    }

    pub fn finish(&mut self) -> bool {
        let Some(upload) = self.upload.take() else {
            return false;
        };
        if upload.written != upload.length || !verify(&self.storage, upload.length, upload.crc) {
            return false;
        }
        let mut fields = [0; 8];
        fields[..4].copy_from_slice(&upload.length.to_le_bytes());
        fields[4..].copy_from_slice(&upload.crc.to_le_bytes());
        self.valid = self.storage.program(S::META_START + 4, &fields)
            && self.storage.program(S::META_START, &VALID_MARKER);
        self.valid
    }
}

fn le_word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().unwrap())
}

fn verify<S: Storage>(storage: &S, length: u32, crc: u32) -> bool {
    if !(4..=S::CAPACITY).contains(&length) {
        return false;
    }
    let mut buffer = [0; PACKET_SIZE];
    if !storage.read(S::APP_START, &mut buffer[..4]) || !entry_jump(le_word(&buffer[..4]), length) {
        return false;
    }
    let mut calculated = u32::MAX;
    for offset in (0..length).step_by(PACKET_SIZE) {
        let bytes = &mut buffer[..(length - offset).min(PACKET_SIZE as u32) as usize];
        if !storage.read(S::APP_START + offset, bytes) {
            return false;
        }
        calculated = crc32_step(calculated, bytes);
    }
    !calculated == crc
}

// qingke-rt puts a RISC-V JAL x0 instruction at the start of the image.
fn entry_jump(inst: u32, length: u32) -> bool {
    let displacement = ((inst >> 31) << 20)
        | ((inst >> 12) & 0xff) << 12
        | ((inst >> 20) & 1) << 11
        | ((inst >> 21) & 0x3ff) << 1;
    inst & 0xfff == 0x06f && displacement >= 4 && displacement + 2 <= length
}

fn crc32_step(mut state: u32, bytes: &[u8]) -> u32 {
    for &byte in bytes {
        state ^= u32::from(byte);
        for _ in 0..8 {
            state = (state >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(state & 1));
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: u32 = 4096;
    const META: u32 = 3 * 4096;
    const END: usize = 4 * 4096;

    struct FakeFlash {
        bytes: [u8; END],
        interrupted: Option<u32>,
    }

    impl FakeFlash {
        fn new() -> Self {
            let mut bytes = [0xff; END];
            bytes[..APP as usize].fill(0xa5);
            Self {
                bytes,
                interrupted: None,
            }
        }
    }

    impl Storage for FakeFlash {
        const APP_START: u32 = APP;
        const META_START: u32 = META;
        const PAGE_SIZE: u32 = 4096;

        fn erase(&mut self, address: u32) -> bool {
            assert!(address >= APP && address.is_multiple_of(Self::PAGE_SIZE));
            self.bytes[address as usize..(address + Self::PAGE_SIZE) as usize].fill(0xff);
            true
        }

        fn program(&mut self, address: u32, data: &[u8]) -> bool {
            assert!(address >= APP && address.is_multiple_of(2) && data.len().is_multiple_of(2));
            for (offset, byte) in data.iter().enumerate() {
                if self.interrupted == Some(address + offset as u32) {
                    return false;
                }
                let old = &mut self.bytes[address as usize + offset];
                assert_eq!(*old & byte, *byte, "write over a non-erased byte");
                *old = *byte;
            }
            true
        }

        fn read(&self, address: u32, data: &mut [u8]) -> bool {
            data.copy_from_slice(&self.bytes[address as usize..address as usize + data.len()]);
            true
        }
    }

    fn image<const N: usize>() -> [u8; N] {
        let mut data = [0x91; N];
        data[..4].copy_from_slice(&0x0040_006fu32.to_le_bytes()); // j +4
        data
    }

    fn install(update: &mut Update<FakeFlash>, data: &[u8]) {
        assert!(update.begin(data.len() as u32, !crc32_step(u32::MAX, data)));
        for (i, chunk) in data.chunks(PACKET_SIZE).enumerate() {
            assert!(update.write((i * PACKET_SIZE) as u32, chunk));
        }
        assert!(update.finish());
    }

    #[test]
    fn crc_matches_standard_test_vector() {
        assert_eq!(!crc32_step(u32::MAX, b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn app_survives_reset_with_odd_tail_across_pages() {
        let mut loader = Update::new(FakeFlash::new());
        assert!(!loader.valid());
        let data = image::<4097>();
        install(&mut loader, &data);
        assert_eq!(
            &loader.storage.bytes[APP as usize..APP as usize + data.len()],
            &data
        );
        assert_eq!(loader.storage.bytes[APP as usize + data.len()], 0xff);
        assert!(
            loader.storage.bytes[..APP as usize]
                .iter()
                .all(|&byte| byte == 0xa5)
        );
        assert!(Update::new(loader.storage).valid());
    }

    #[test]
    fn interruption_invalidates_old_app_and_retry_works() {
        let mut loader = Update::new(FakeFlash::new());
        let data = image::<128>();
        install(&mut loader, &data);
        assert!(loader.begin(128, !crc32_step(u32::MAX, &data)));
        assert!(loader.write(0, &data[..64]));
        let mut reset = Update::new(loader.storage);
        assert!(!reset.valid());
        assert!(!reset.write(64, &data[64..]));
        install(&mut reset, &data);
        assert!(Update::new(reset.storage).valid());
    }

    #[test]
    fn fails_closed_if_marker_write_is_interrupted() {
        let mut loader = Update::new(FakeFlash::new());
        let data = image::<8>();
        assert!(loader.begin(8, !crc32_step(u32::MAX, &data)));
        assert!(loader.write(0, &data));
        loader.storage.interrupted = Some(META + 2);
        assert!(!loader.finish());
        assert!(!Update::new(loader.storage).valid());
    }

    #[test]
    fn rejects_wrong_offsets_lengths_and_incomplete_uploads() {
        let mut loader = Update::new(FakeFlash::new());
        let data = image::<65>();
        assert!(!loader.begin(0, 0));
        assert!(!loader.begin(FakeFlash::CAPACITY + 1, 0));
        assert!(loader.begin(65, 0));
        assert!(!loader.write(64, &data[64..]));
        assert!(!loader.write(u32::MAX, &data[..64]));
        assert!(!loader.write(0, &data[..63]));
        assert!(loader.write(0, &data[..64]));
        assert!(!loader.write(0, &data[..64]));
        assert!(!loader.finish());
        assert!(!Update::new(loader.storage).valid());
    }

    #[test]
    fn checks_entry_and_flash_contents_before_marking_valid() {
        let mut loader = Update::new(FakeFlash::new());
        let data = image::<8>();
        assert!(loader.begin(8, !crc32_step(u32::MAX, &data)));
        assert!(loader.write(0, &data));
        loader.storage.bytes[APP as usize + 5] ^= 1;
        assert!(!loader.finish());
        let invalid = [0; 8];
        assert!(loader.begin(8, !crc32_step(u32::MAX, &invalid)));
        assert!(loader.write(0, &invalid));
        assert!(!loader.finish());
        assert!(!Update::new(loader.storage).valid());
    }

    #[test]
    fn reset_rejects_a_previously_valid_image_if_contents_change() {
        let mut loader = Update::new(FakeFlash::new());
        install(&mut loader, &image::<8>());
        loader.storage.bytes[APP as usize + 7] ^= 1;
        assert!(!Update::new(loader.storage).valid());
    }
}
