"""The packer preserves Flash load addresses and rejects standalone ELFs."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from tools.pack_usb_app import ELF_HEADER, PROGRAM_HEADER, RAM_BASE, pack_app
from tools.usb_loader import APP_BASE, APP_CAPACITY, read_package


def make_elf(*, entry=APP_BASE, vectors=APP_BASE + 4, tail=APP_BASE + 68):
    jump = b'\x6f\x00\x40\x04'  # j +68
    parts = [(APP_BASE, APP_BASE, jump), (RAM_BASE, vectors, bytes(range(64)))]
    parts.append((tail, tail, b'\x01\x00'))
    header = ELF_HEADER.pack(
        b'\x7fELF\x01\x01\x01'.ljust(16, b'\0'), 2, 243, 1, entry,
        ELF_HEADER.size, 0, 0, ELF_HEADER.size, PROGRAM_HEADER.size, 3, 0, 0, 0,
    )
    program_headers, data = bytearray(), bytearray()
    for vaddr, paddr, segment in parts:
        offset = ELF_HEADER.size + 3 * PROGRAM_HEADER.size + len(data)
        program_headers.extend(PROGRAM_HEADER.pack(1, offset, vaddr, paddr,
                                                   len(segment), len(segment), 5, 4))
        data.extend(segment)
    return header + program_headers + data


class PackerTests(unittest.TestCase):
    def test_includes_ram_vectors_at_their_flash_load_address(self):
        with TemporaryDirectory() as directory:
            path = Path(directory) / 'test.i2capp'
            path.write_bytes(pack_app(make_elf(tail=APP_BASE + 70)))
            self.assertEqual(read_package(path).payload,
                             b'\x6f\x00\x40\x04' + bytes(range(64)) + b'\xff\xff\x01\x00')

    def test_rejects_standalone_entry(self):
        with self.assertRaisesRegex(ValueError, '--features usb-app'):
            pack_app(make_elf(entry=0))

    def test_rejects_partition_overflow(self):
        with self.assertRaisesRegex(ValueError, 'outside the application partition'):
            pack_app(make_elf(tail=APP_BASE + APP_CAPACITY - 1))

    def test_rejects_overlaps(self):
        with self.assertRaisesRegex(ValueError, 'overlapping Flash segments'):
            pack_app(make_elf(vectors=APP_BASE + 2))

    def test_rejects_truncated_elf(self):
        with self.assertRaisesRegex(ValueError, 'beyond the ELF file'):
            pack_app(make_elf()[:-1])
