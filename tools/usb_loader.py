#!/usr/bin/env python3
"""Inspect the i2c-tools USB loader or install a verified .i2capp package."""

import argparse
import ctypes as ct
import ctypes.util
from dataclasses import dataclass
from pathlib import Path
import struct
import sys
import time
import zlib


USB_ID = (0x1209, 0x0001)  # pid.codes development VID/PID
PRODUCT = b"i2c-tools USB Loader"
USB_VENDOR_IN = 0xC0
USB_VENDOR_OUT = 0x40
USB_ACCESS_DENIED = -3
USB_NO_DEVICE = -4
CONTROL_TIMEOUT_MS = 5000
DEFAULT_WAIT_SECONDS = 15

INFO, BEGIN, WRITE, FINISH, REBOOT = range(1, 6)
INFO_FORMAT = struct.Struct("<4sHHII")
PACKAGE_HEADER = struct.Struct("<4sIII")
PROTOCOL_VERSION = 1
APP_BASE = 0x08003000
APP_CAPACITY = 0xC000
WRITE_SIZE = 64


class LoaderError(Exception):
    """A package, device, or protocol error that can be shown to the user."""


@dataclass(frozen=True)
class Package:
    payload: bytes
    crc: int


def read_package(path: Path) -> Package:
    if path.suffix.lower() != ".i2capp":
        raise LoaderError("Expected a .i2capp package built for the USB loader.")
    with path.open("rb") as stream:
        data = stream.read(PACKAGE_HEADER.size + APP_CAPACITY + 1)
    if len(data) < PACKAGE_HEADER.size:
        raise LoaderError("Package header is incomplete.")

    magic, base, length, crc = PACKAGE_HEADER.unpack_from(data)
    if magic != b"I2CA" or base != APP_BASE:
        raise LoaderError(f"Expected an i2c-tools package linked at {APP_BASE:#010x}.")
    if not 4 <= length <= APP_CAPACITY:
        raise LoaderError(f"Package size must be between 4 and {APP_CAPACITY} bytes.")
    payload = data[PACKAGE_HEADER.size :]
    if len(payload) != length:
        raise LoaderError("Package payload length does not match its header.")
    if zlib.crc32(payload) != crc:
        raise LoaderError("Package CRC does not match. Rebuild the application package.")
    return Package(payload, crc)


@dataclass(frozen=True)
class LoaderInfo:
    version: int
    app_valid: bool
    app_base: int
    capacity: int

    @classmethod
    def parse(cls, data: bytes) -> "LoaderInfo":
        if len(data) != INFO_FORMAT.size:
            raise LoaderError("Loader returned an incomplete INFO response.")
        magic, version, flags, base, capacity = INFO_FORMAT.unpack(data)
        if magic != b"I2CL" or version != PROTOCOL_VERSION:
            raise LoaderError("USB device does not speak the supported i2c-tools protocol.")
        if (base, capacity) != (APP_BASE, APP_CAPACITY):
            raise LoaderError("Loader application layout differs from this tool's layout.")
        return cls(version, bool(flags & 1), base, capacity)


class DeviceDescriptor(ct.Structure):
    # libusb_device_descriptor has native-endian multibyte fields.
    _fields_ = [
        ("bLength", ct.c_uint8),
        ("bDescriptorType", ct.c_uint8),
        ("bcdUSB", ct.c_uint16),
        ("bDeviceClass", ct.c_uint8),
        ("bDeviceSubClass", ct.c_uint8),
        ("bDeviceProtocol", ct.c_uint8),
        ("bMaxPacketSize0", ct.c_uint8),
        ("idVendor", ct.c_uint16),
        ("idProduct", ct.c_uint16),
        ("bcdDevice", ct.c_uint16),
        ("iManufacturer", ct.c_uint8),
        ("iProduct", ct.c_uint8),
        ("iSerialNumber", ct.c_uint8),
        ("bNumConfigurations", ct.c_uint8),
    ]


def load_libusb() -> ct.CDLL:
    name = ctypes.util.find_library("usb-1.0")
    if name is None:
        raise LoaderError("libusb-1.0 was not found. Install the libusb-1.0 runtime library.")
    try:
        lib = ct.CDLL(name)
    except OSError as exc:
        raise LoaderError(f"Could not load libusb-1.0 ({exc}).") from exc

    pointer = ct.c_void_p
    pointer_ref = ct.POINTER(pointer)
    signatures = {
        "init": (ct.c_int, pointer_ref),
        "exit": (None, pointer),
        "get_device_list": (ct.c_ssize_t, pointer, ct.POINTER(pointer_ref)),
        "free_device_list": (None, pointer_ref, ct.c_int),
        "get_device_descriptor": (ct.c_int, pointer, ct.POINTER(DeviceDescriptor)),
        "get_bus_number": (ct.c_uint8, pointer),
        "get_device_address": (ct.c_uint8, pointer),
        "open": (ct.c_int, pointer, pointer_ref),
        "close": (None, pointer),
        "get_string_descriptor_ascii": (ct.c_int, pointer, ct.c_uint8, pointer, ct.c_int),
        "control_transfer": (
            ct.c_int, pointer, ct.c_uint8, ct.c_uint8, ct.c_uint16, ct.c_uint16,
            pointer, ct.c_uint16, ct.c_uint,
        ),
        "error_name": (ct.c_char_p, ct.c_int),
    }
    for name, (result, *args) in signatures.items():
        function = getattr(lib, "libusb_" + name)
        function.restype = result
        function.argtypes = args
    return lib


def usb_error(lib: ct.CDLL, operation: str, code: int) -> LoaderError:
    name = lib.libusb_error_name(code).decode("ascii")
    return LoaderError(f"{operation} failed ({name}).")


def location_text(location: tuple[int, int]) -> str:
    bus, address = location
    return f"{bus:03d}:{address:03d}"


class UsbDevice:
    def __init__(self, lib: ct.CDLL, handle: ct.c_void_p, location: tuple[int, int]) -> None:
        self.lib = lib
        self.handle = handle
        self.location = location

    def __enter__(self) -> "UsbDevice":
        return self

    def __exit__(self, *exc: object) -> None:
        self.lib.libusb_close(self.handle)

    def _transfer(
        self, direction: int, request: int, value: int, buffer: ct.Array | None, length: int,
    ) -> None:
        count = self.lib.libusb_control_transfer(
            self.handle, direction, request, value, 0, buffer, length, CONTROL_TIMEOUT_MS,
        )
        if count < 0:
            raise usb_error(self.lib, f"USB request {request} at offset {value}", count)
        if count != length:
            raise LoaderError(f"USB request {request} transferred {count} of {length} bytes.")

    def info(self) -> LoaderInfo:
        buffer = (ct.c_ubyte * INFO_FORMAT.size)()
        self._transfer(USB_VENDOR_IN, INFO, 0, buffer, len(buffer))
        return LoaderInfo.parse(bytes(buffer))

    def write(self, request: int, data: bytes = b"", *, offset: int = 0) -> None:
        buffer = (ct.c_ubyte * len(data)).from_buffer_copy(data) if data else None
        self._transfer(USB_VENDOR_OUT, request, offset, buffer, len(data))


class Libusb:
    def __init__(self) -> None:
        self.lib = load_libusb()
        self.context = ct.c_void_p()

    def __enter__(self) -> "Libusb":
        result = self.lib.libusb_init(ct.byref(self.context))
        if result < 0:
            raise usb_error(self.lib, "libusb initialization", result)
        return self

    def __exit__(self, *exc: object) -> None:
        self.lib.libusb_exit(self.context)

    def _open_candidate(self, raw_device: int, location: tuple[int, int]) -> UsbDevice | None:
        descriptor = DeviceDescriptor()
        result = self.lib.libusb_get_device_descriptor(raw_device, ct.byref(descriptor))
        if result == USB_NO_DEVICE:
            return None
        if result < 0:
            operation = f"Reading the descriptor of {location_text(location)}"
            raise usb_error(self.lib, operation, result)
        if (descriptor.idVendor, descriptor.idProduct) != USB_ID or not descriptor.iProduct:
            return None

        handle = ct.c_void_p()
        result = self.lib.libusb_open(raw_device, ct.byref(handle))
        if result == USB_NO_DEVICE:
            return None
        if result < 0:
            error = usb_error(self.lib, f"Opening USB device {location_text(location)}", result)
            if result == USB_ACCESS_DENIED:
                raise LoaderError(f"{error} Check USB permissions for the loader.") from error
            raise error

        matched = False
        try:
            buffer = (ct.c_ubyte * 256)()
            result = self.lib.libusb_get_string_descriptor_ascii(
                handle, descriptor.iProduct, buffer, len(buffer),
            )
            if result == USB_NO_DEVICE:
                return None
            if result < 0:
                operation = f"Reading the USB product at {location_text(location)}"
                raise usb_error(self.lib, operation, result)
            matched = bytes(buffer[:result]) == PRODUCT
            if matched:
                return UsbDevice(self.lib, handle, location)
            return None
        finally:
            if not matched:
                self.lib.libusb_close(handle)

    def find(self, wanted: tuple[int, int] | None) -> UsbDevice | None:
        devices = ct.POINTER(ct.c_void_p)()
        count = self.lib.libusb_get_device_list(self.context, ct.byref(devices))
        if count < 0:
            raise usb_error(self.lib, "Listing USB devices", count)

        matches = []
        try:
            for index in range(count):
                raw_device = devices[index]
                location = (
                    self.lib.libusb_get_bus_number(raw_device),
                    self.lib.libusb_get_device_address(raw_device),
                )
                if wanted is not None and wanted != location:
                    continue
                match = self._open_candidate(raw_device, location)
                if match is not None:
                    matches.append(match)
            if len(matches) > 1:
                locations = ", ".join(location_text(device.location) for device in matches)
                raise LoaderError(
                    f"Found multiple loaders ({locations}). Select one with --device BUS:ADDRESS."
                )
            if matches:
                return matches.pop()
            return None
        finally:
            self.lib.libusb_free_device_list(devices, 1)
            for match in matches:
                self.lib.libusb_close(match.handle)


def wait_for_device(usb: Libusb, wanted: tuple[int, int] | None, wait_seconds: float) -> UsbDevice:
    end = time.monotonic() + wait_seconds
    announced = False
    while True:
        device = usb.find(wanted)
        if device is not None:
            return device
        left = end - time.monotonic()
        if left <= 0:
            location = f" at {location_text(wanted)}" if wanted else ""
            raise LoaderError(
                f"No i2c-tools USB loader found{location}. "
                "Check the Type-C data cable and press Reset."
            )
        if not announced:
            print("Waiting for the loader. Connect Type-C and press Reset.",
                  file=sys.stderr, flush=True)
            announced = True
        time.sleep(min(0.15, left))


def write_firmware(device: UsbDevice, package: Package) -> None:
    size = len(package.payload)
    # Check the device before the first command that can modify flash.
    device.info()
    location = location_text(device.location)
    print(f"Writing {size} bytes to {location}.", file=sys.stderr, flush=True)
    try:
        device.write(BEGIN, struct.pack("<II", size, package.crc))
        for offset in range(0, size, WRITE_SIZE):
            chunk = package.payload[offset : offset + WRITE_SIZE]
            device.write(WRITE, chunk, offset=offset)
            sent = offset + len(chunk)
            if sent == size or sent % 4096 == 0:
                print(f"Sent {sent}/{size} bytes.", file=sys.stderr, flush=True)
        device.write(FINISH)
        if not device.info().app_valid:
            raise LoaderError("Loader did not report a valid application after FINISH.")
    except LoaderError as exc:
        raise LoaderError(
            f"{exc} Update not confirmed. Reconnect or reset the board and rerun flash."
        ) from exc

    print("Loader verified the application.")
    try:
        device.write(REBOOT)
    except LoaderError as exc:
        raise LoaderError(f"{exc} The application is verified. Press Reset to start it.") from exc
    print("Reboot requested.")


def parse_location(value: str) -> tuple[int, int]:
    try:
        bus, address = (int(part, 10) for part in value.split(":"))
    except ValueError as exc:
        raise argparse.ArgumentTypeError("use BUS:ADDRESS as shown by lsusb") from exc
    if not (1 <= bus <= 255 and 1 <= address <= 127):
        raise argparse.ArgumentTypeError("USB bus must be 1–255 and address must be 1–127")
    return bus, address


def parse_wait(value: str) -> float:
    try:
        seconds = float(value)
    except ValueError as exc:
        raise argparse.ArgumentTypeError("use a finite number of seconds") from exc
    if not 0 <= seconds < float("inf"):
        raise argparse.ArgumentTypeError("use a finite, nonnegative number of seconds")
    return seconds


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    info = commands.add_parser("info", help="show loader status")
    flash = commands.add_parser("flash", help="install and start an application")
    flash.add_argument("package", type=Path, help=".i2capp package built for the USB loader")
    for command in (info, flash):
        command.add_argument(
            "--wait", type=parse_wait, default=DEFAULT_WAIT_SECONDS, metavar="SECONDS",
            help=f"wait for USB connection (default {DEFAULT_WAIT_SECONDS}, 0 checks once)",
        )
        command.add_argument(
            "--device", type=parse_location, metavar="BUS:ADDRESS",
            help="select an already enumerated loader by its current lsusb address",
        )
    args = parser.parse_args(argv)

    try:
        package = read_package(args.package) if args.command == "flash" else None
        with Libusb() as usb, wait_for_device(usb, args.device, args.wait) as device:
            if package is not None:
                write_firmware(device, package)
            else:
                status = device.info()
                app = "valid" if status.app_valid else "empty or invalid"
                location = location_text(device.location)
                print(f"i2c-tools USB Loader at {location} (protocol {status.version})")
                print(f"Application at {status.app_base:#010x}, {status.capacity} bytes, {app}.")
    except (LoaderError, OSError) as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        print("Interrupted. Reset the board and rerun flash if the upload did not finish.",
              file=sys.stderr)
        return 130
    return 0


if __name__ == "__main__":
    sys.exit(main())
