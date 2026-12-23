"""Host-side loader protocol tests with simulated USB devices."""

from contextlib import ExitStack, redirect_stderr, redirect_stdout
import ctypes as ct
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
import struct
import unittest
from unittest.mock import patch
import zlib

from tools import usb_loader as loader


class PackageTests(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = Path(directory.name) / "app.i2capp"

    def package(self, payload, *, magic=b"I2CA", base=0x08003000, length=None, crc=None):
        size = len(payload) if length is None else length
        checksum = zlib.crc32(payload) if crc is None else crc
        self.path.write_bytes(struct.pack("<4sIII", magic, base, size, checksum) + payload)

    def test_package_preserves_odd_length_and_header_crc(self):
        self.package(b"123456789")
        self.assertEqual(loader.read_package(self.path), loader.Package(b"123456789", 0xCBF43926))

    def test_raw_image_is_rejected_before_libusb_load(self):
        with patch.object(loader, "Libusb") as usb, redirect_stderr(StringIO()) as stderr:
            result = loader.main(["flash", str(self.path.with_suffix(".bin"))])
        self.assertEqual(result, 1)
        usb.assert_not_called()
        self.assertIn("Expected a .i2capp package", stderr.getvalue())

    def test_invalid_header_and_payload_are_rejected(self):
        self.path.write_bytes(b"I2CA")
        with self.assertRaisesRegex(loader.LoaderError, "header is incomplete"):
            loader.read_package(self.path)

        for payload, fields, error in (
            (b"x", {"magic": b"U2CA"}, "linked at"),
            (b"x", {"base": 0x08000000}, "linked at"),
            (b"", {}, "size must be"),
            (b"a" * 0xC001, {}, "size must be"),
            (b"a" * 0xC001, {"length": 0xC000}, "length does not match"),
            (b"xxx", {}, "size must be"),
            (b"xxxx", {"length": 5}, "length does not match"),
            (b"xxxx", {"crc": 1}, "CRC does not match"),
        ):
            with self.subTest(error=error, fields=fields):
                self.package(payload, **fields)
                with self.assertRaisesRegex(loader.LoaderError, error):
                    loader.read_package(self.path)

    def test_package_can_fill_application_partition(self):
        payload = b"a" * 0xC000
        self.package(payload)
        self.assertEqual(loader.read_package(self.path).payload, payload)


class SimulatedDevice:
    def __init__(self, *, reject_at=None, finished_valid=True):
        self.calls = []
        self.location = (1, 2)
        self.reject_at = reject_at
        self.finished_valid = finished_valid
        self.finished = False

    def info(self):
        self.calls.append(("info",))
        return loader.LoaderInfo(1, self.finished and self.finished_valid, 0x08003000, 0xC000)

    def write(self, request, data=b"", *, offset=0):
        self.calls.append((request, offset, data))
        if (request, offset) == self.reject_at:
            raise loader.LoaderError("Simulated unplug")
        if request == 4:
            self.finished = True


class FlashTests(unittest.TestCase):
    def setUp(self):
        contexts = ExitStack()
        self.addCleanup(contexts.close)
        self.output = contexts.enter_context(redirect_stdout(StringIO()))
        self.messages = contexts.enter_context(redirect_stderr(StringIO()))
        self.payload = bytes(range(129))
        self.crc = zlib.crc32(self.payload)
        self.package = loader.Package(self.payload, self.crc)

    def test_upload_checks_status_and_sends_sequential_offsets(self):
        device = SimulatedDevice()
        loader.write_firmware(device, self.package)
        self.assertEqual(device.calls, [
            ("info",),
            (2, 0, struct.pack("<II", 129, self.crc)),
            (3, 0, self.payload[:64]),
            (3, 64, self.payload[64:128]),
            (3, 128, self.payload[128:]),
            (4, 0, b""),
            ("info",),
            (5, 0, b""),
        ])
        self.assertIn("Sent 129/129 bytes", self.messages.getvalue())
        self.assertIn("Loader verified the application", self.output.getvalue())

    def test_incompatible_info_prevents_begin(self):
        device = SimulatedDevice()
        with patch.object(device, "info", side_effect=loader.LoaderError("Unsupported protocol")):
            with self.assertRaisesRegex(loader.LoaderError, "Unsupported protocol"):
                loader.write_firmware(device, self.package)
        self.assertEqual(device.calls, [])

    def test_unplug_stops_writes_without_retries(self):
        device = SimulatedDevice(reject_at=(3, 64))
        with self.assertRaisesRegex(loader.LoaderError, "reset the board and rerun flash"):
            loader.write_firmware(device, self.package)
        self.assertEqual(device.calls[-1], (3, 64, self.payload[64:128]))
        self.assertEqual(len(device.calls), 4)
        self.assertNotIn("verified", self.output.getvalue())

    def test_invalid_finish_leaves_loader_running(self):
        device = SimulatedDevice(finished_valid=False)
        with self.assertRaisesRegex(loader.LoaderError, "did not report a valid application"):
            loader.write_firmware(device, self.package)
        self.assertEqual(device.calls[-2:], [(4, 0, b""), ("info",)])
        self.assertNotIn("Reboot requested", self.output.getvalue())

    def test_reboot_failure_preserves_verified_status(self):
        device = SimulatedDevice(reject_at=(5, 0))
        with self.assertRaisesRegex(loader.LoaderError, "application is verified. Press Reset"):
            loader.write_firmware(device, self.package)
        self.assertIn("verified", self.output.getvalue())
        self.assertNotIn("Reboot requested", self.output.getvalue())


class SimulatedLibusb:
    def __init__(self, products):
        self.products = products
        self.closed = []
        self.devices = (ct.c_void_p * len(products))(*range(1, len(products) + 1))
        self.transfers = []
        self.free_calls = 0
        self.opened = []
        self.vendor_id = 0x1209
        self.product_id = 0x0001
        self.deny_at = None
        self.info_reply = struct.pack("<4sHHII", b"I2CL", 1, 1, 0x08003000, 0xC000)
        self.control_result = None

    def libusb_get_device_list(self, context, devices):
        pointer = ct.POINTER(ct.c_void_p)
        ct.cast(devices, ct.POINTER(pointer))[0] = self.devices
        return len(self.products)

    def libusb_free_device_list(self, devices, unref_devices):
        self.free_calls += 1

    def libusb_get_device_descriptor(self, raw_device, descriptor):
        fields = ct.cast(descriptor, ct.POINTER(loader.DeviceDescriptor)).contents
        fields.idVendor = self.vendor_id
        fields.idProduct = self.product_id
        fields.iProduct = 2
        return 0

    def libusb_get_bus_number(self, raw_device):
        return 1

    def libusb_get_device_address(self, raw_device):
        return raw_device + 10

    def libusb_open(self, raw_device, handle):
        if raw_device == self.deny_at:
            return -3
        ct.cast(handle, ct.POINTER(ct.c_void_p))[0] = raw_device
        self.opened.append(raw_device)
        return 0

    def libusb_close(self, handle):
        self.closed.append(handle.value)

    def libusb_get_string_descriptor_ascii(self, handle, index, buffer, length):
        product = self.products[handle.value - 1]
        ct.memmove(buffer, product, len(product))
        return len(product)

    def libusb_control_transfer(
        self, handle, bm_request, request, value, index, buffer, length, timeout,
    ):
        if bm_request == 0xC0:
            ct.memmove(buffer, self.info_reply, min(length, len(self.info_reply)))
            data = None
        else:
            data = bytes(buffer) if length else b""
        self.transfers.append((bm_request, request, value, index, length, data))
        return length if self.control_result is None else self.control_result

    def libusb_error_name(self, code):
        return {-3: b"LIBUSB_ERROR_ACCESS", -9: b"LIBUSB_ERROR_PIPE"}[code]


class UsbTests(unittest.TestCase):
    def simulated_usb(self, *products):
        lib = SimulatedLibusb(products)
        with patch.object(loader, "load_libusb", return_value=lib):
            return loader.Libusb(), lib

    def test_filters_exact_product_name_and_closes_handles(self):
        usb, lib = self.simulated_usb(b"i2c-tools USB Loader old", b"i2c-tools USB Loader")
        with usb.find(None) as device:
            self.assertEqual(device.location, (1, 12))
            self.assertEqual(lib.closed, [1])
            self.assertEqual(lib.free_calls, 1)
        self.assertEqual(lib.closed, [1, 2])

    def test_filters_vendor_product_id_before_opening(self):
        usb, lib = self.simulated_usb(b"i2c-tools USB Loader")
        lib.vendor_id = 0x1A86
        self.assertIsNone(usb.find(None))
        self.assertEqual(lib.opened, [])
        self.assertEqual(lib.free_calls, 1)

    def test_multiple_loaders_require_explicit_address(self):
        usb, lib = self.simulated_usb(*([b"i2c-tools USB Loader"] * 2))
        with self.assertRaisesRegex(loader.LoaderError, "001:011, 001:012"):
            usb.find(None)
        self.assertEqual(lib.closed, [1, 2])
        self.assertEqual(lib.free_calls, 1)
        with usb.find((1, 12)) as device:
            self.assertEqual(device.location, (1, 12))
            self.assertEqual(lib.opened, [1, 2, 2])

    def test_inaccessible_candidate_blocks_ambiguous_selection(self):
        usb, lib = self.simulated_usb(*([b"i2c-tools USB Loader"] * 2))
        lib.deny_at = 2
        with self.assertRaisesRegex(loader.LoaderError, "Check USB permissions"):
            usb.find(None)
        self.assertEqual(lib.closed, [1])
        self.assertEqual(lib.free_calls, 1)

    def test_usb_control_request_fields_for_reads_data_and_empty_status(self):
        usb, lib = self.simulated_usb(b"i2c-tools USB Loader")
        with usb.find(None) as device:
            self.assertTrue(device.info().app_valid)
            device.write(3, b"ABC", offset=0xBF00)
            device.write(4)
        self.assertEqual(lib.transfers, [
            (0xC0, 1, 0, 0, 16, None),
            (0x40, 3, 0xBF00, 0, 3, b"ABC"),
            (0x40, 4, 0, 0, 0, b""),
        ])

    def test_transfer_rejects_short_reply_and_usb_stall(self):
        usb, lib = self.simulated_usb(b"i2c-tools USB Loader")
        with usb.find(None) as device:
            lib.control_result = 15
            with self.assertRaisesRegex(loader.LoaderError, "transferred 15 of 16 bytes"):
                device.info()
            lib.control_result = -9
            with self.assertRaisesRegex(loader.LoaderError, "LIBUSB_ERROR_PIPE"):
                device.write(3, b"x")

    def test_bad_info_layout_and_protocol_are_rejected(self):
        for fields in (
            (b"WRNG", 1, 1, 0x08003000, 0xC000),
            (b"I2CL", 2, 1, 0x08003000, 0xC000),
            (b"I2CL", 1, 1, 0x08000000, 0xC000),
            (b"I2CL", 1, 1, 0x08003000, 0xD000),
        ):
            with self.subTest(fields=fields), self.assertRaises(loader.LoaderError):
                loader.LoaderInfo.parse(struct.pack("<4sHHII", *fields))

    def test_zero_wait_checks_once(self):
        usb, lib = self.simulated_usb()
        with patch.object(loader.time, "sleep") as sleep:
            with self.assertRaisesRegex(loader.LoaderError, "Check the Type-C data cable"):
                loader.wait_for_device(usb, None, 0)
        sleep.assert_not_called()
        self.assertEqual(lib.free_calls, 1)

    def test_wait_polls_and_prompts_on_first_miss(self):
        usb, _ = self.simulated_usb()
        device = SimulatedDevice()
        with (
            patch.object(usb, "find", side_effect=[None, None, device]) as find,
            patch.object(loader.time, "monotonic", side_effect=[0, 0.001, 0.15]),
            patch.object(loader.time, "sleep") as sleep,
            redirect_stderr(StringIO()) as stderr,
        ):
            self.assertIs(loader.wait_for_device(usb, (1, 2), 1), device)
        self.assertEqual(find.call_count, 3)
        self.assertEqual(sleep.call_count, 2)
        self.assertEqual(stderr.getvalue().count("press Reset"), 1)


if __name__ == "__main__":
    unittest.main()
