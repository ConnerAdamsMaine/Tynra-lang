"""VM_INVOKE wire request and success-envelope tests."""

from __future__ import annotations

import struct
import unittest

import tynra_v2 as sdk


def successful_invoke_response(records: list[bytes]) -> bytearray:
    """Build one successful minor-2 VM_INVOKE response around the records."""
    frame = bytearray(sdk.make_request(sdk.OPCODE_VM_INVOKE, sdk.sequence_value(records), 9))
    frame[12:16] = struct.pack("<I", sdk.FLAG_RESPONSE)
    return frame


class VmInvokeRequestTests(unittest.TestCase):
    def test_request_uses_the_specified_sequence_schema(self) -> None:
        argument = sdk.value_record(9, struct.pack("<q", 42))
        request = sdk.make_vm_invoke_request(
            0x0000_0001_0000_0001, 3, 500, 128, [argument], 77
        )
        self.assertEqual(struct.unpack_from("<H", request, 10)[0], sdk.OPCODE_VM_INVOKE)
        self.assertEqual(struct.unpack_from("<Q", request, 24)[0], 77)
        self.assertEqual(struct.unpack_from("<I", request, 64)[0], 3)
        self.assertEqual(struct.unpack_from("<Q", request, 88)[0], 500)
        self.assertEqual(struct.unpack_from("<I", request, 112)[0], 128)
        self.assertEqual(struct.unpack_from("<H", request, 120)[0], sdk.VALUE_SEQUENCE)
        self.assertEqual(struct.unpack_from("<Q", request, 128)[0], 1)
        self.assertEqual(request[136:], argument)

    def test_request_rejects_invalid_limits_and_arguments(self) -> None:
        for vm, export_id, fuel, max_result_bytes, arguments in (
            (0, 0, 1, 24, []),
            (1, -1, 1, 24, []),
            (1, 0, 0, 24, []),
            (1, 0, 1, 16 * 1024 * 1024 + 1, []),
            (1, 0, 1, 24, None),
        ):
            with self.subTest(vm=vm, export_id=export_id, fuel=fuel):
                with self.assertRaises((TypeError, ValueError)):
                    sdk.make_vm_invoke_request(
                        vm, export_id, fuel, max_result_bytes, arguments
                    )


class VmInvokeSuccessEnvelopeTests(unittest.TestCase):
    def test_success_reader_decodes_the_sequence_stdout_envelope(self) -> None:
        result = sdk.value_record(9, struct.pack("<q", 7))
        frame = successful_invoke_response([result, sdk.utf8_value("hello\\n")])
        header, decoded, stdout = sdk.parse_vm_invoke_response(frame)
        self.assertEqual(header.status, sdk.STATUS_OK)
        self.assertEqual(decoded, result)
        self.assertEqual(stdout, "hello\\n")

        # No output is the canonical zero-length stdout record; a count-1
        # envelope carries no result record.
        silent = successful_invoke_response([sdk.value_record(9, struct.pack("<q", 0)), sdk.utf8_value("")])
        _, decoded, stdout = sdk.parse_vm_invoke_response(silent)
        self.assertEqual(decoded, sdk.value_record(9, struct.pack("<q", 0)))
        self.assertEqual(stdout, "")
        stdout_only = successful_invoke_response([sdk.utf8_value("only\\n")])
        _, result_record, stdout = sdk.parse_vm_invoke_response(stdout_only)
        self.assertIsNone(result_record)
        self.assertEqual(stdout, "only\\n")

    def test_success_reader_rejects_mistagged_and_malformed_envelopes(self) -> None:
        result = sdk.value_record(9, struct.pack("<q", 7))
        frame = successful_invoke_response([result, sdk.utf8_value("hi")])

        # Outer record is not a Sequence.
        mistagged = bytearray(frame)
        mistagged[sdk.HEADER_BYTES:sdk.HEADER_BYTES + 2] = struct.pack("<H", sdk.VALUE_UTF8)
        with self.assertRaisesRegex(ValueError, "Sequence"):
            sdk.parse_vm_invoke_response(bytes(mistagged))

        # Data trails the envelope: the sequence payload no longer ends the
        # frame.
        trailing = bytearray(frame)
        trailing.extend(b"\\x00" * 8)
        trailing[20:24] = struct.pack("<I", len(trailing) - sdk.HEADER_BYTES)
        with self.assertRaisesRegex(ValueError, "trailing"):
            sdk.parse_vm_invoke_response(bytes(trailing))

        # Declared count disagrees with the records present.
        wrong_count = bytearray(frame)
        struct.pack_into("<Q", wrong_count, sdk.HEADER_BYTES + 8, 3)
        with self.assertRaisesRegex(ValueError, "count"):
            sdk.parse_vm_invoke_response(bytes(wrong_count))

        # The stdout record carries invalid UTF-8.
        invalid_text = bytearray(sdk.utf8_value("hi"))
        invalid_text[16] = 0xFF
        invalid = successful_invoke_response([result, bytes(invalid_text)])
        with self.assertRaisesRegex(ValueError, "invalid start byte"):
            sdk.parse_vm_invoke_response(bytes(invalid))

        # Nonzero padding inside the stdout record.
        bad_padding = bytearray(successful_invoke_response([result, sdk.utf8_value("hi")]))
        bad_padding[-1] = 1
        with self.assertRaisesRegex(ValueError, "padding"):
            sdk.parse_vm_invoke_response(bytes(bad_padding))

        # Error responses are not successful envelopes.
        failed = bytearray(frame)
        failed[16:20] = struct.pack("<I", 9)
        with self.assertRaisesRegex(ValueError, "successful"):
            sdk.parse_vm_invoke_response(bytes(failed))


if __name__ == "__main__":
    unittest.main()
