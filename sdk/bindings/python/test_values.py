"""Canonical wire value encoding tests."""

from __future__ import annotations

import unittest

import tynra_v2 as sdk


class ValueEncodingTests(unittest.TestCase):
    def test_struct_and_map_values_encode_typed_ordered_records(self) -> None:
        field = sdk.struct_value([("x", sdk.u32_value(7))])
        self.assertEqual(int.from_bytes(field[0:2], "little"), sdk.VALUE_STRUCT)
        self.assertEqual(int.from_bytes(field[8:16], "little"), 1)
        self.assertEqual(int.from_bytes(field[16:18], "little"), 1)
        self.assertEqual(field[24:25], b"x")
        self.assertEqual(int.from_bytes(field[32:34], "little"), sdk.VALUE_U32)

        mapping = sdk.map_value([(sdk.utf8_value("k"), sdk.char_value("🦀"))])
        self.assertEqual(int.from_bytes(mapping[0:2], "little"), sdk.VALUE_MAP)
        self.assertEqual(int.from_bytes(mapping[8:16], "little"), 1)
        self.assertEqual(int.from_bytes(mapping[16:18], "little"), sdk.VALUE_UTF8)
        self.assertEqual(int.from_bytes(mapping[40:42], "little"), sdk.VALUE_CHAR)

    def test_struct_value_rejects_duplicate_and_invalid_names(self) -> None:
        with self.assertRaises(ValueError):
            sdk.struct_value([("x", sdk.u32_value(1)), ("x", sdk.u32_value(2))])
        with self.assertRaises(ValueError):
            sdk.struct_value([("", sdk.u32_value(1))])

    def test_char_value_encodes_and_decodes_unicode_scalars(self) -> None:
        for scalar in ("A", "☃", "🦀", "\U0010ffff"):
            with self.subTest(scalar=scalar):
                encoded = sdk.char_value(scalar)
                self.assertEqual(int.from_bytes(encoded[0:2], "little"), sdk.VALUE_CHAR)
                self.assertEqual(int.from_bytes(encoded[4:8], "little"), 4)
                self.assertEqual(int.from_bytes(encoded[16:20], "little"), ord(scalar))
                self.assertEqual(sdk.parse_char_value(encoded), scalar)

    def test_char_value_rejects_surrogates_and_out_of_range_scalars(self) -> None:
        for invalid in ("", "ab", "\ud800"):
            with self.subTest(invalid=invalid):
                with self.assertRaises(ValueError):
                    sdk.char_value(invalid)
        for scalar in (0xD800, 0xDFFF, 0x110000):
            record = bytearray(sdk.char_value("A"))
            record[16:20] = scalar.to_bytes(4, "little")
            with self.subTest(scalar=scalar), self.assertRaises(ValueError):
                sdk.parse_char_value(record)

    def test_utf8_value_encodes_canonical_utf8_and_zero_padding(self) -> None:
        text = "Tynra λ 🦀"
        encoded = sdk.utf8_value(text)
        payload = text.encode("utf-8")
        self.assertEqual(int.from_bytes(encoded[0:2], "little"), sdk.VALUE_UTF8)
        self.assertEqual(int.from_bytes(encoded[4:8], "little"), len(payload))
        self.assertEqual(encoded[16 : 16 + len(payload)], payload)
        self.assertEqual(encoded[16 + len(payload) :], bytes((-16 - len(payload)) % 8))

    def test_utf8_value_rejects_non_strings_and_unpaired_surrogates(self) -> None:
        with self.assertRaises(TypeError):
            sdk.utf8_value(42)
        with self.assertRaises(UnicodeEncodeError):
            sdk.utf8_value("\ud800")

    def test_utf8_value_parser_decodes_text_and_rejects_noncanonical_records(self) -> None:
        encoded = sdk.utf8_value("Tynra λ 🦀")
        self.assertEqual(sdk.parse_utf8_value(encoded), "Tynra λ 🦀")

        wrong_tag = bytearray(sdk.utf8_value("a"))
        wrong_tag[0:2] = sdk.VALUE_BYTES.to_bytes(2, "little")
        wrong_padding = bytearray(sdk.utf8_value("a"))
        wrong_padding[-1] = 1
        invalid_text = bytearray(sdk.utf8_value("a"))
        invalid_text[16] = 0xff
        for invalid in (
            bytes(wrong_tag),
            bytes(wrong_padding),
            bytes(invalid_text),
            sdk.utf8_value("a")[:17],
            sdk.utf8_value("a") + bytes(8),
        ):
            with self.subTest(invalid=invalid):
                with self.assertRaises((UnicodeDecodeError, ValueError)):
                    sdk.parse_utf8_value(invalid)


if __name__ == "__main__":
    unittest.main()
