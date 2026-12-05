import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  FLAG_RESPONSE,
  HEADER_BYTES,
  OPCODE_NOP,
  OPCODE_PROGRAM_LOAD,
  OPCODE_VM_INVOKE,
  OPCODE_VM_CREATE,
  VALUE_CHAR,
  VALUE_MAP,
  VALUE_SEQUENCE,
  VALUE_STRUCT,
  VALUE_UTF8,
  handleValue,
  makeRequest,
  makeVmInvokeRequest,
  makeVmCreateRequest,
  parseCharValue,
  parseFrame,
  parseHandleResponse,
  parseUtf8Value,
  parseVmInvokeResponse,
  VALUE_HEADER_BYTES,
  sequenceValue,
  structValue,
  mapValue,
  u64Value,
  valueRecord,
  charValue,
  utf8Value,
} from "./tynra_v2_wire.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const vectors = join(here, "..", "..", "..", "crates", "tynra_core", "tests", "vectors");

test("NOP ArrayBuffer exactly matches the committed Rust vector", () => {
  const encoded = makeRequest(OPCODE_NOP, new Uint8Array(), 0x0102_0304_0506_0708n);
  assert.deepEqual(Buffer.from(encoded), readFileSync(join(vectors, "valid_nop.bin")));
  const frame = parseFrame(encoded);
  assert.equal(frame.opcode, OPCODE_NOP);
  assert.equal(frame.flags, 0);
  assert.equal(frame.status, 0);
  assert.equal(frame.payloadLength, 0);
  assert.equal(frame.correlationId, 0x0102_0304_0506_0708n);
  assert.equal(encoded.byteLength, HEADER_BYTES);
});

test("VM_CREATE uses five canonical little-endian value records", () => {
  const encoded = makeVmCreateRequest(
    0x0000_0001_0000_0001n,
    1024n,
    32,
    8,
    0,
    0x5152_5354_5556_5758n,
  );
  assert.deepEqual(
    Buffer.from(encoded),
    readFileSync(join(vectors, "valid_vm_create_unknown_program.bin")),
  );
  const frame = parseFrame(encoded);
  assert.equal(frame.opcode, OPCODE_VM_CREATE);
  assert.equal(frame.payloadLength, 112);
});

test("parser rejects a mismatched payload length", () => {
  const encoded = new Uint8Array(makeRequest(OPCODE_NOP));
  new DataView(encoded.buffer).setUint32(20, 1, true);
  assert.throws(() => parseFrame(encoded), /payload length/);
});

test("u64 fields reject lossy JavaScript Numbers", () => {
  assert.throws(
    () => makeVmCreateRequest(Number.MAX_SAFE_INTEGER + 1, 1024n, 32, 8),
    /safe integer or BigInt/,
  );
});

test("parser rejects reserved frame flags", () => {
  for (const flags of [2, 3, 0x8000_0000]) {
    const encoded = makeRequest(OPCODE_NOP);
    new DataView(encoded).setUint32(12, flags, true);
    assert.throws(() => parseFrame(encoded), /flags/);
  }
});

test("parser rejects a nonzero request status but permits error responses", () => {
  const encoded = makeRequest(OPCODE_NOP);
  const view = new DataView(encoded);
  view.setUint32(16, 4, true);
  assert.throws(() => parseFrame(encoded), /status/);
  view.setUint32(12, FLAG_RESPONSE, true);
  assert.equal(parseFrame(encoded).status, 4);
});

test("handle response parser rejects a request containing a Handle", () => {
  const encoded = makeRequest(OPCODE_PROGRAM_LOAD, handleValue(1n));
  assert.throws(() => parseHandleResponse(encoded), /response/);
});

test("handle response parser preserves full u64 values in offset views", () => {
  const encoded = makeRequest(
    OPCODE_PROGRAM_LOAD,
    handleValue(0xfedc_ba98_7654_3210n),
  );
  new DataView(encoded).setUint32(12, FLAG_RESPONSE, true);
  const storage = new Uint8Array(encoded.byteLength + 16);
  storage.set(new Uint8Array(encoded), 8);
  assert.equal(
    parseHandleResponse(storage.subarray(8, 8 + encoded.byteLength)),
    0xfedc_ba98_7654_3210n,
  );
});

test("Struct and Map values encode distinct typed aggregate records", () => {
  const structure = new Uint8Array(structValue([["x", u64Value(7n)]]));
  assert.equal(new DataView(structure.buffer).getUint16(0, true), VALUE_STRUCT);
  assert.equal(new DataView(structure.buffer).getBigUint64(8, true), 1n);
  assert.equal(new DataView(structure.buffer).getUint16(16, true), 1);
  assert.equal(new TextDecoder().decode(structure.subarray(24, 25)), "x");
  assert.equal(new DataView(structure.buffer).getUint16(32, true), 5);

  const mapping = new Uint8Array(mapValue([[utf8Value("k"), charValue("🦀")]]));
  assert.equal(new DataView(mapping.buffer).getUint16(0, true), VALUE_MAP);
  assert.equal(new DataView(mapping.buffer).getBigUint64(8, true), 1n);
  assert.equal(new DataView(mapping.buffer).getUint16(16, true), VALUE_UTF8);
  assert.equal(new DataView(mapping.buffer).getUint16(40, true), VALUE_CHAR);

  assert.throws(() => structValue([["x", u64Value(1n)], ["x", u64Value(2n)]]), /duplicate struct field/);
  assert.throws(() => structValue([["", u64Value(1n)]]), /nonempty strings/);
});

test("Char values encode Unicode scalars as fixed-width little-endian u32", () => {
  for (const scalar of ["A", "☃", "🦀", "\u{10ffff}"]) {
    const encoded = new Uint8Array(charValue(scalar));
    const view = new DataView(encoded.buffer);
    assert.equal(view.getUint16(0, true), VALUE_CHAR);
    assert.equal(view.getUint32(4, true), 4);
    assert.equal(view.getUint32(16, true), scalar.codePointAt(0));
    assert.equal(parseCharValue(encoded), scalar);
  }
  assert.throws(() => charValue(""), /one Unicode scalar/);
  assert.throws(() => charValue("ab"), /one Unicode scalar/);
  assert.throws(() => charValue("\ud800"), /surrogate/);
  for (const scalar of [0xd800, 0xdfff, 0x110000]) {
    const invalid = new Uint8Array(charValue("A"));
    new DataView(invalid.buffer).setUint32(16, scalar, true);
    assert.throws(() => parseCharValue(invalid), /Unicode scalar/);
  }
});

test("UTF-8 values encode canonical UTF-8 bytes and zero padding", () => {
  const encoded = new Uint8Array(utf8Value("Tynra λ 🦀"));
  const payload = new TextEncoder().encode("Tynra λ 🦀");
  assert.equal(new DataView(encoded.buffer).getUint16(0, true), VALUE_UTF8);
  assert.equal(new DataView(encoded.buffer).getUint32(4, true), payload.byteLength);
  assert.deepEqual(encoded.subarray(16, 16 + payload.byteLength), payload);
  assert.ok(encoded.subarray(16 + payload.byteLength).every((byte) => byte === 0));
});

test("UTF-8 values reject non-strings and unpaired surrogates", () => {
  assert.throws(() => utf8Value(42), /string/);
  assert.throws(() => utf8Value("\ud800"), /Unicode scalar/);
});

test("UTF-8 value parser returns text and rejects noncanonical records", () => {
  const encoded = utf8Value("Tynra λ 🦀");
  assert.equal(parseUtf8Value(encoded), "Tynra λ 🦀");

  const wrongTag = new Uint8Array(encoded);
  new DataView(wrongTag.buffer).setUint16(0, 12, true);
  assert.throws(() => parseUtf8Value(wrongTag), /UTF-8/);
  const wrongPadding = new Uint8Array(utf8Value("a"));
  wrongPadding[wrongPadding.length - 1] = 1;
  assert.throws(() => parseUtf8Value(wrongPadding), /padding/);
  const invalidText = new Uint8Array(utf8Value("a"));
  invalidText[16] = 0xff;
  assert.throws(() => parseUtf8Value(invalidText), /UTF-8/);
  assert.throws(() => parseUtf8Value(new Uint8Array(utf8Value("a")).subarray(0, 17)), /length/);
});

test("UTF-8 value parser rejects truncated records with near-u32-maximum lengths", () => {
  for (const payloadLength of [0xffff_fff9, 0xffff_fffe, 0xffff_ffff]) {
    const record = new Uint8Array(16);
    const header = new DataView(record.buffer);
    header.setUint16(0, VALUE_UTF8, true);
    header.setUint32(4, payloadLength, true);
    assert.throws(() => parseUtf8Value(record), RangeError);
  }
});

test("VM_INVOKE builder emits the specified sequence request", () => {
  const argument = valueRecord(9, Uint8Array.of(42, 0, 0, 0, 0, 0, 0, 0));
  const encoded = makeVmInvokeRequest(0x0000_0001_0000_0001n, 3, 500, 128, [argument], 77n);
  const frame = parseFrame(encoded);
  assert.equal(frame.opcode, OPCODE_VM_INVOKE);
  assert.equal(frame.correlationId, 77n);
  const payload = new Uint8Array(frame.payload);
  assert.equal(new DataView(payload.buffer).getUint16(0, true), 14);
  assert.equal(new DataView(payload.buffer).getBigUint64(8, true), 0x0000_0001_0000_0001n);
  assert.equal(new DataView(payload.buffer).getUint32(32, true), 3);
  assert.equal(new DataView(payload.buffer).getBigUint64(56, true), 500n);
  assert.equal(new DataView(payload.buffer).getUint32(80, true), 128);
  assert.equal(new DataView(payload.buffer).getUint16(88, true), VALUE_SEQUENCE);
  assert.equal(new DataView(payload.buffer).getBigUint64(96, true), 1n);
  assert.deepEqual(payload.subarray(104), new Uint8Array(argument));
});

test("VM_INVOKE builder rejects invalid limits and arguments", () => {
  const args = [];
  assert.throws(() => makeVmInvokeRequest(0n, 0, 1, 24, args), /vm/);
  assert.throws(() => makeVmInvokeRequest(1n, -1, 1, 24, args), /exportId/);
  assert.throws(() => makeVmInvokeRequest(1n, 0, 0, 24, args), /fuel/);
  assert.throws(
    () => makeVmInvokeRequest(1n, 0, 1, 16 * 1024 * 1024 + 1, args),
    /maxResultBytes/,
  );
  assert.throws(() => makeVmInvokeRequest(1n, 0, 1, 24, {}), /array/);
});

/** Builds one successful minor-2 VM_INVOKE response around the given records. */
function vmInvokeResponse(records) {
  const encoded = new Uint8Array(makeRequest(OPCODE_VM_INVOKE, sequenceValue(records)));
  new DataView(encoded.buffer).setUint32(12, FLAG_RESPONSE, true);
  return encoded;
}

test("VM_INVOKE success reader decodes the Sequence stdout envelope", () => {
  const result = valueRecord(9, Uint8Array.of(7, 0, 0, 0, 0, 0, 0, 0));
  const encoded = vmInvokeResponse([result, utf8Value("hello\n")]);
  const { result: decoded, stdout } = parseVmInvokeResponse(encoded);
  assert.deepEqual(Buffer.from(decoded), Buffer.from(result));
  assert.equal(stdout, "hello\n");

  // A silent invocation is the canonical zero-length stdout record with no
  // result record absent.
  const silent = vmInvokeResponse([valueRecord(9, new Uint8Array(8)), utf8Value("")]);
  assert.equal(parseVmInvokeResponse(silent).stdout, "");
  const stdoutOnly = vmInvokeResponse([utf8Value("only\n")]);
  const envelope = parseVmInvokeResponse(stdoutOnly);
  assert.equal(envelope.result, undefined);
  assert.equal(envelope.stdout, "only\n");
});

test("VM_INVOKE success reader rejects mistagged and malformed envelopes", () => {
  const result = valueRecord(9, Uint8Array.of(7, 0, 0, 0, 0, 0, 0, 0));
  const encoded = vmInvokeResponse([result, utf8Value("hi")]);

  // Outer record is not a Sequence.
  const mistagged = new Uint8Array(encoded);
  mistagged[HEADER_BYTES] = VALUE_UTF8;
  assert.throws(() => parseVmInvokeResponse(mistagged), /Sequence/);

  // Data trails the envelope: the sequence payload no longer ends the frame.
  const trailing = new Uint8Array(encoded.byteLength + 8);
  trailing.set(encoded);
  const trailingView = new DataView(trailing.buffer);
  trailingView.setUint32(20, encoded.byteLength - HEADER_BYTES + 8, true);
  assert.throws(() => parseVmInvokeResponse(trailing), /trailing/);

  // Declared count disagrees with the records present.
  const wrongCount = new Uint8Array(encoded);
  new DataView(wrongCount.buffer).setBigUint64(HEADER_BYTES + 8, 3n, true);
  assert.throws(() => parseVmInvokeResponse(wrongCount), /count/);

  // The stdout record carries invalid UTF-8.
  const invalidText = vmInvokeResponse([
    result,
    (() => {
      const record = new Uint8Array(utf8Value("hi"));
      record[VALUE_HEADER_BYTES] = 0xff;
      return record;
    })(),
  ]);
  assert.throws(() => parseVmInvokeResponse(invalidText), /UTF-8/);

  // Nonzero padding inside the stdout record.
  const badPadding = new Uint8Array(vmInvokeResponse([result, utf8Value("hi")]));
  badPadding[badPadding.length - 1] = 1;
  assert.throws(() => parseVmInvokeResponse(badPadding), /padding/);

  // Error responses are not successful envelopes.
  const failed = new Uint8Array(encoded);
  new DataView(failed.buffer).setUint32(16, 9, true);
  assert.throws(() => parseVmInvokeResponse(failed), /successful/);
});
