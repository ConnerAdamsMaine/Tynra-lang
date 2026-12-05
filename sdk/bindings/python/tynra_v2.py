"""Minimal dependency-free ctypes binding for the Tynra v2 raw ABI."""

from __future__ import annotations

import ctypes
import struct
from collections.abc import Iterable
from enum import IntEnum
from pathlib import Path
from typing import NamedTuple

ABI_VERSION = 0x0002_0004
# Highest schema minor this binding decodes; the library rejects senders
# above its own minor, so responses carry minor <= this value. Minor 2 adds
# the VM_INVOKE stdout envelope; minor 3 adds fixed-width Unicode Char, and
# minor 4 adds typed Struct and Map aggregate records.
SCHEMA_MINOR_SUPPORTED = 4
HEADER_BYTES = 32
MAX_FRAME_BYTES = 64 * 1024 * 1024
FLAG_RESPONSE = 1

STATUS_OK = 0
STATUS_INVALID_ARGUMENT = 1
STATUS_BUFFER_TOO_SMALL = 5
STATUS_VM_TRAP = 9
STATUS_INVALID_HANDLE = 6

OPCODE_NOP = 0x0000
OPCODE_ABI_INFO = 0x0001
OPCODE_ECHO = 0x0002
OPCODE_PROGRAM_LOAD = 0x1000
OPCODE_VM_CREATE = 0x1001
OPCODE_VM_INVOKE = 0x1002
OPCODE_HANDLE_RELEASE = 0x1003
MAX_RESULT_BYTES = 16 * 1024 * 1024

VALUE_U32 = 4
VALUE_CHAR = 19
VALUE_U64 = 5
VALUE_BYTES = 12
VALUE_UTF8 = 13
VALUE_HANDLE = 14
VALUE_SEQUENCE = 17
VALUE_STRUCT = 20
VALUE_MAP = 21

_U8_POINTER = ctypes.POINTER(ctypes.c_uint8)


class ArtifactFormat(IntEnum):
    """Explicit PROGRAM_LOAD decoder; compiler versions remain experimental."""

    TLBC = 1
    COMPILER_BINARY = 2


class TynraBuffer(ctypes.Structure):
    _fields_ = [("data", _U8_POINTER), ("length", ctypes.c_uint64)]


class TynraMutableBuffer(ctypes.Structure):
    _fields_ = [("data", _U8_POINTER), ("capacity", ctypes.c_uint64)]


class ResponseHeader(NamedTuple):
    opcode: int
    flags: int
    status: int
    payload_length: int
    correlation_id: int


def make_request(opcode: int, payload: bytes = b"", correlation_id: int = 0) -> bytes:
    """Encode one canonical v2 request envelope around pre-encoded values."""
    if not 0 <= opcode <= 0xFFFF:
        raise ValueError("opcode does not fit u16")
    if not 0 <= correlation_id <= 0xFFFF_FFFF_FFFF_FFFF:
        raise ValueError("correlation_id does not fit u64")
    payload = bytes(payload)
    if len(payload) > 0xFFFF_FFFF or HEADER_BYTES + len(payload) > MAX_FRAME_BYTES:
        raise ValueError("payload exceeds the v2 frame limit")
    return struct.pack(
        "<4sHHHHIIIQ",
        b"TLV2",
        2,
        0,
        HEADER_BYTES,
        opcode,
        0,
        0,
        len(payload),
        correlation_id,
    ) + payload


def value_record(tag: int, payload: bytes = b"", auxiliary: int = 0) -> bytes:
    """Encode one canonical, zero-padded value record."""
    if not 0 <= tag <= 0xFFFF:
        raise ValueError("value tag does not fit u16")
    if not 0 <= auxiliary <= 0xFFFF_FFFF_FFFF_FFFF:
        raise ValueError("value auxiliary does not fit u64")
    payload = bytes(payload)
    if len(payload) > 0xFFFF_FFFF:
        raise ValueError("value payload does not fit u32")
    unpadded = 16 + len(payload)
    padding = (-unpadded) & 7
    return struct.pack("<HHIQ", tag, 0, len(payload), auxiliary) + payload + bytes(padding)


def u32_value(value: int) -> bytes:
    if not 0 <= value <= 0xFFFF_FFFF:
        raise ValueError("value does not fit u32")
    return value_record(VALUE_U32, struct.pack("<I", value))


def char_value(value: str) -> bytes:
    """Encode one Unicode scalar as its canonical fixed-width u32 record."""
    if not isinstance(value, str) or len(value) != 1:
        raise ValueError("char value must contain exactly one Unicode scalar")
    scalar = ord(value)
    if 0xD800 <= scalar <= 0xDFFF:
        raise ValueError("char value must not be a surrogate")
    return value_record(VALUE_CHAR, struct.pack("<I", scalar))


def parse_char_value(record: bytes | bytearray | memoryview) -> str:
    """Decode one canonical Unicode-scalar record."""
    record = bytes(record)
    if len(record) != 24:
        raise ValueError("Char record must have a 24-byte canonical length")
    tag, flags, length, auxiliary = struct.unpack_from("<HHIQ", record)
    scalar = struct.unpack_from("<I", record, 16)[0]
    if (tag, flags, length, auxiliary) != (VALUE_CHAR, 0, 4, 0) or any(record[20:]):
        raise ValueError("value record is not a canonical Char value")
    if scalar > 0x10FFFF or 0xD800 <= scalar <= 0xDFFF:
        raise ValueError("Char value is not a Unicode scalar")
    return chr(scalar)


def u64_value(value: int) -> bytes:
    if not 0 <= value <= 0xFFFF_FFFF_FFFF_FFFF:
        raise ValueError("value does not fit u64")
    return value_record(VALUE_U64, struct.pack("<Q", value))


def handle_value(handle: int) -> bytes:
    return value_record(VALUE_HANDLE, auxiliary=handle)


def bytes_value(value: bytes) -> bytes:
    return value_record(VALUE_BYTES, value)


def utf8_value(value: str) -> bytes:
    if not isinstance(value, str):
        raise TypeError("expected a string")
    return value_record(VALUE_UTF8, value.encode("utf-8"))


def parse_utf8_value(record: bytes | bytearray | memoryview) -> str:
    """Decode one canonical UTF-8 value record."""
    record = bytes(record)
    if len(record) < 16:
        raise ValueError("UTF-8 value record is shorter than its fixed header")
    tag, flags, length, auxiliary = struct.unpack_from("<HHIQ", record)
    if (tag, flags, auxiliary) != (VALUE_UTF8, 0, 0):
        raise ValueError("value record is not a canonical UTF-8 value")
    padded_length = 16 + length + (-(16 + length) & 7)
    if len(record) != padded_length:
        raise ValueError("UTF-8 value record length is not canonical")
    end = 16 + length
    if any(record[end:]):
        raise ValueError("UTF-8 value record padding must be zero")
    return record[16:end].decode("utf-8")


def _split_sequence_records(payload: bytes) -> list[bytes]:
    """Split one Sequence payload into its canonical padded records."""
    records = []
    offset = 0
    while offset < len(payload):
        if len(payload) - offset < 16:
            raise ValueError("sequence record is shorter than its fixed header")
        length = struct.unpack_from("<I", payload, offset + 4)[0]
        end = offset + 16 + length
        padded = end + (-end & 7)
        if padded > len(payload):
            raise ValueError("sequence record payload overruns the sequence")
        if any(payload[end:padded]):
            raise ValueError("sequence record padding must be zero")
        records.append(payload[offset:padded])
        offset = padded
    return records


def parse_vm_invoke_response(frame: bytes) -> tuple[ResponseHeader, bytes | None, str]:
    """Decode a successful minor-2 VM_INVOKE Sequence stdout envelope.

    Returns ``(header, result, stdout)``: ``result`` is the canonical encoded
    value record of the invocation result (``None`` when the envelope carries
    no result record), and ``stdout`` is the invoked function's captured
    stdout as text. Error responses are rejected: raise ``ValueError``.
    """
    header = parse_response(frame)
    if header.status != STATUS_OK:
        raise ValueError("response is not a successful VM_INVOKE response")
    payload = frame[HEADER_BYTES:]
    if len(payload) < 16:
        raise ValueError("VM_INVOKE success payload is shorter than one record")
    tag, flags, length, count = struct.unpack_from("<HHIQ", payload)
    if (tag, flags) != (VALUE_SEQUENCE, 0):
        raise ValueError("VM_INVOKE success payload is not a Sequence envelope")
    end = 16 + length
    padded = end + (-end & 7)
    if padded != len(payload):
        raise ValueError("trailing data after the VM_INVOKE stdout envelope")
    if any(payload[end:padded]):
        raise ValueError("VM_INVOKE envelope padding must be zero")
    records = _split_sequence_records(payload[16:end])
    if count not in (1, 2) or len(records) != count:
        raise ValueError("VM_INVOKE stdout envelope record count is not canonical")
    if count == 2:
        result = records[0]
    else:
        result = None
    return header, result, parse_utf8_value(records[-1])


def sequence_value(values: Iterable[bytes]) -> bytes:
    records = []
    for value in values:
        if not isinstance(value, (bytes, bytearray, memoryview)):
            raise TypeError("sequence values must be encoded value records")
        records.append(bytes(value))
    return value_record(VALUE_SEQUENCE, b"".join(records), len(records))


def struct_value(fields: Iterable[tuple[str, bytes]]) -> bytes:
    """Encode an ordered Struct from unique names and typed value records."""
    payload = bytearray()
    names: set[str] = set()
    count = 0
    for name, value in fields:
        if not isinstance(name, str) or not name:
            raise ValueError("struct field names must be nonempty strings")
        name_bytes = name.encode("utf-8")
        if len(name_bytes) > 0xFFFF:
            raise ValueError("struct field name exceeds 65535 UTF-8 bytes")
        if name in names:
            raise ValueError(f"duplicate struct field {name!r}")
        names.add(name)
        if not isinstance(value, (bytes, bytearray, memoryview)):
            raise TypeError("struct field values must be encoded value records")
        payload.extend(struct.pack("<H6x", len(name_bytes)))
        payload.extend(name_bytes)
        payload.extend(bytes((-(8 + len(name_bytes))) & 7))
        payload.extend(value)
        count += 1
    return value_record(VALUE_STRUCT, payload, count)


def map_value(entries: Iterable[tuple[bytes, bytes]]) -> bytes:
    """Encode ordered Map key/value pairs without JSON conversion."""
    payload = bytearray()
    count = 0
    for key, value in entries:
        if not isinstance(key, (bytes, bytearray, memoryview)) or not isinstance(
            value, (bytes, bytearray, memoryview)
        ):
            raise TypeError("map keys and values must be encoded value records")
        payload.extend(key)
        payload.extend(value)
        count += 1
    return value_record(VALUE_MAP, payload, count)


def program_load_payload(
    artifact: bytes | bytearray | memoryview,
    *,
    artifact_format: ArtifactFormat | int = ArtifactFormat.TLBC,
) -> bytes:
    """Encode TLBC by default, or explicitly select compiler binary format2."""
    if (
        isinstance(artifact_format, bool)
        or not isinstance(artifact_format, int)
        or artifact_format not in (1, 2)
    ):
        raise ValueError("artifact_format must be 1 (TLBC) or 2 (compiler binary)")
    selected = ArtifactFormat(artifact_format)
    artifact = bytes(artifact)
    limit = 16 * 1024 * 1024 if selected is ArtifactFormat.TLBC else 8 * 1024 * 1024
    if not 1 <= len(artifact) <= limit:
        raise ValueError(f"artifact length must be between 1 and {limit} bytes")
    return u32_value(selected) + bytes_value(artifact)


def make_program_load_request(
    artifact: bytes | bytearray | memoryview,
    correlation_id: int = 0,
    *,
    artifact_format: ArtifactFormat | int = ArtifactFormat.TLBC,
) -> bytes:
    payload = program_load_payload(artifact, artifact_format=artifact_format)
    return make_request(OPCODE_PROGRAM_LOAD, payload, correlation_id)


def make_handle_release_request(handle: int, correlation_id: int = 0) -> bytes:
    return make_request(OPCODE_HANDLE_RELEASE, handle_value(handle), correlation_id)


def make_vm_create_request(
    program: int,
    max_heap_bytes: int,
    max_heap_objects: int,
    max_call_depth: int,
    flags: int = 0,
    correlation_id: int = 0,
) -> bytes:
    payload = b"".join(
        (
            handle_value(program),
            u64_value(max_heap_bytes),
            u32_value(max_heap_objects),
            u32_value(max_call_depth),
            u32_value(flags),
        )
    )
    return make_request(OPCODE_VM_CREATE, payload, correlation_id)


def make_vm_invoke_request(
    vm: int,
    export_id: int,
    fuel: int,
    max_result_bytes: int,
    arguments: Iterable[bytes],
    correlation_id: int = 0,
) -> bytes:
    if not 0 < vm <= 0xFFFF_FFFF_FFFF_FFFF:
        raise ValueError("vm must be a nonzero u64 handle")
    if not 0 <= export_id <= 0xFFFF_FFFF:
        raise ValueError("export_id does not fit u32")
    if not 0 < fuel <= 0xFFFF_FFFF_FFFF_FFFF:
        raise ValueError("fuel must be a nonzero u64")
    if not 0 <= max_result_bytes <= MAX_RESULT_BYTES:
        raise ValueError(f"max_result_bytes must be between 0 and {MAX_RESULT_BYTES}")
    payload = b"".join(
        (
            handle_value(vm),
            u32_value(export_id),
            u64_value(fuel),
            u32_value(max_result_bytes),
            sequence_value(arguments),
        )
    )
    return make_request(OPCODE_VM_INVOKE, payload, correlation_id)


def parse_response(frame: bytes) -> ResponseHeader:
    """Validate a complete response envelope and return its scalar fields."""
    frame = bytes(frame)
    if len(frame) < HEADER_BYTES:
        raise ValueError("response is shorter than its fixed header")
    magic, major, minor, header_bytes, opcode, flags, status, length, correlation = (
        struct.unpack_from("<4sHHHHIIIQ", frame)
    )
    if magic != b"TLV2" or major != 2 or minor > SCHEMA_MINOR_SUPPORTED or header_bytes != HEADER_BYTES:
        raise ValueError("response has an incompatible v2 header")
    if flags != FLAG_RESPONSE or HEADER_BYTES + length != len(frame):
        raise ValueError("response flags or payload length are not canonical")
    return ResponseHeader(opcode, flags, status, length, correlation)


def parse_handle_response(frame: bytes) -> int:
    """Return the sole Handle value from a successful response."""
    header = parse_response(frame)
    if header.status != STATUS_OK or header.payload_length != 16:
        raise ValueError("response is not a successful single-handle response")
    tag, flags, length, handle = struct.unpack_from("<HHIQ", frame, HEADER_BYTES)
    if (tag, flags, length) != (VALUE_HANDLE, 0, 0) or handle == 0:
        raise ValueError("response payload is not a canonical Handle value")
    return handle


class Runtime:
    """One process-local Tynra runtime; use as a context manager."""

    def __init__(self, library_path: str | Path):
        self._library = ctypes.CDLL(str(Path(library_path).resolve()))
        self._configure_signatures()
        if self._library.tynra_v2_abi_version() != ABI_VERSION:
            raise RuntimeError("Tynra shared library has an incompatible ABI version")
        handle = ctypes.c_uint64()
        status = self._library.tynra_v2_runtime_create(ctypes.byref(handle))
        if status != STATUS_OK or handle.value == 0:
            raise RuntimeError(f"runtime creation failed with status {status}")
        self._handle = handle.value

    def _configure_signatures(self) -> None:
        library = self._library
        library.tynra_v2_abi_version.argtypes = []
        library.tynra_v2_abi_version.restype = ctypes.c_uint32
        library.tynra_v2_runtime_create.argtypes = [ctypes.POINTER(ctypes.c_uint64)]
        library.tynra_v2_runtime_create.restype = ctypes.c_uint32
        library.tynra_v2_runtime_destroy.argtypes = [ctypes.c_uint64]
        library.tynra_v2_runtime_destroy.restype = ctypes.c_uint32
        library.tynra_v2_call.argtypes = [
            ctypes.c_uint64,
            TynraBuffer,
            TynraMutableBuffer,
            ctypes.POINTER(ctypes.c_uint64),
        ]
        library.tynra_v2_call.restype = ctypes.c_uint32

    def call(self, request: bytes, response_capacity: int) -> tuple[int, int, bytes]:
        """Return ``(call_status, required_or_written, response_bytes)``."""
        if self._handle == 0:
            raise RuntimeError("runtime is closed")
        if not 0 <= response_capacity <= MAX_FRAME_BYTES:
            raise ValueError("response capacity is outside the v2 frame limit")
        request = bytes(request)
        request_storage = (
            (ctypes.c_uint8 * len(request)).from_buffer_copy(request) if request else None
        )
        response_storage = (
            (ctypes.c_uint8 * response_capacity)() if response_capacity else None
        )
        request_pointer = (
            ctypes.cast(request_storage, _U8_POINTER) if request_storage is not None else None
        )
        response_pointer = (
            ctypes.cast(response_storage, _U8_POINTER)
            if response_storage is not None
            else None
        )
        written = ctypes.c_uint64()
        status = self._library.tynra_v2_call(
            self._handle,
            TynraBuffer(request_pointer, len(request)),
            TynraMutableBuffer(response_pointer, response_capacity),
            ctypes.byref(written),
        )
        if written.value > response_capacity:
            response = b""
        else:
            response = (
                bytes(response_storage[: written.value])
                if response_storage is not None
                else b""
            )
        return status, written.value, response

    def close(self) -> None:
        if self._handle == 0:
            return
        status = self._library.tynra_v2_runtime_destroy(self._handle)
        if status != STATUS_OK:
            raise RuntimeError(f"runtime destruction failed with status {status}")
        self._handle = 0

    def __enter__(self) -> Runtime:
        return self

    def __exit__(self, exc_type: object, exc_value: object, traceback: object) -> None:
        self.close()
