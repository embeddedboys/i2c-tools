#!/usr/bin/env python3
"""Package a relocated i2c-tools ELF for the Type-C loader."""

import argparse
from pathlib import Path
import struct
import zlib

if __package__:
    from .usb_loader import APP_BASE, APP_CAPACITY, PACKAGE_HEADER
else:
    from usb_loader import APP_BASE, APP_CAPACITY, PACKAGE_HEADER

ELF_HEADER = struct.Struct("<16sHHIIIIIHHHHHH")
PROGRAM_HEADER = struct.Struct("<8I")
RAM_BASE = 0x20000000
RAM_END = RAM_BASE + 20 * 1024


def pack_app(elf: bytes) -> bytes:
    if len(elf) < ELF_HEADER.size:
        raise ValueError("Incomplete ELF header.")
    ident, kind, machine, version, entry, phoff, _, _, _, phsize, count, *_ = (
        ELF_HEADER.unpack_from(elf)
    )
    if ident[:7] != b"\x7fELF\x01\x01\x01" or (kind, machine, version) != (2, 243, 1):
        raise ValueError("Expected a little-endian 32-bit RISC-V executable.")
    if entry != APP_BASE:
        raise ValueError(f"Build with --features usb-app. The entry must be {APP_BASE:#010x}.")
    if phsize != PROGRAM_HEADER.size or phoff < ELF_HEADER.size or phoff + count * phsize > len(elf):
        raise ValueError("Invalid ELF program header table.")

    segments = []
    entry_seen = False
    vectors_seen = False
    for index in range(count):
        kind, offset, vaddr, paddr, size, memsize, flags, _ = PROGRAM_HEADER.unpack_from(
            elf, phoff + index * phsize,
        )
        if kind != 1 or size == 0:  # PT_LOAD with bytes to store in Flash
            continue
        if size > memsize or offset + size > len(elf):
            raise ValueError("A segment points beyond the ELF file.")
        if not APP_BASE <= paddr < paddr + size <= APP_BASE + APP_CAPACITY:
            raise ValueError("An ELF load segment falls outside the application partition.")
        if vaddr != paddr and not RAM_BASE <= vaddr < vaddr + memsize <= RAM_END:
            raise ValueError("A relocated segment falls outside SRAM.")
        entry_seen |= paddr == vaddr == APP_BASE and bool(flags & 1) and size >= 4
        vectors_seen |= vaddr == RAM_BASE and bool(flags & 1) and size >= 64
        segments.append((paddr, elf[offset : offset + size]))
    if not (entry_seen and vectors_seen):
        raise ValueError("The ELF must include startup code and a relocatable SRAM vector table.")

    image = bytearray()
    for paddr, segment in sorted(segments):
        gap = paddr - APP_BASE - len(image)
        if gap < 0:
            raise ValueError("The ELF has overlapping Flash segments.")
        image.extend(b"\xff" * gap)
        image.extend(segment)
    jump = int.from_bytes(image[:4], "little")
    displacement = ((jump >> 31) << 20 | ((jump >> 12) & 0xff) << 12
                    | ((jump >> 20) & 1) << 11 | ((jump >> 21) & 0x3ff) << 1)
    if jump & 0xfff != 0x06f or not 4 <= displacement <= len(image) - 2:
        raise ValueError("The application entry is missing its startup jump.")
    return PACKAGE_HEADER.pack(b"I2CA", APP_BASE, len(image), zlib.crc32(image)) + image


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf", type=Path, help="an app built with --features usb-app")
    parser.add_argument("output", type=Path, help="destination .i2capp file")
    args = parser.parse_args()
    if args.output.suffix != ".i2capp" or args.output.resolve() == args.elf.resolve():
        parser.error("Choose a separate output path ending in .i2capp.")
    try:
        package = pack_app(args.elf.read_bytes())
        args.output.write_bytes(package)
    except (OSError, ValueError) as exc:
        parser.exit(1, f"Error: {exc}\n")
    print(f"{args.output} contains {len(package) - PACKAGE_HEADER.size} application bytes.")


if __name__ == "__main__":
    main()
