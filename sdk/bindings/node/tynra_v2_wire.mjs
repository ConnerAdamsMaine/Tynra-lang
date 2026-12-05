/** Dependency-free Tynra v2 wire codec for Node.js ArrayBuffer callers. */

export const SCHEMA_MAJOR = 2;
// Highest schema minor this codec decodes; the library rejects senders above
// its own minor, so responses carry minor <= this value. Minor 2 adds the
// VM_INVOKE stdout envelope; minor 3 adds fixed-width Unicode Char, and
// minor 4 adds typed Struct and Map aggregate records.
export const SCHEMA_MINOR_SUPPORTED = 4;
export const HEADER_BYTES = 32;
export const VALUE_HEADER_BYTES = 16;
export const MAX_FRAME_BYTES = 64 * 1024 * 1024;
export const FLAG_RESPONSE = 1;

export const OPCODE_NOP = 0x0000;
export const OPCODE_ABI_INFO = 0x0001;
export const OPCODE_ECHO = 0x0002;
export const OPCODE_PROGRAM_LOAD = 0x1000;
export const OPCODE_VM_CREATE = 0x1001;
export const OPCODE_VM_INVOKE = 0x1002;
export const OPCODE_HANDLE_RELEASE = 0x1003;
export const MAX_RESULT_BYTES = 16 * 1024 * 1024;

export const VALUE_U32 = 4;
export const VALUE_U64 = 5;
export const VALUE_CHAR = 19;
export const VALUE_BYTES = 12;
export const VALUE_UTF8 = 13;
export const VALUE_HANDLE = 14;
export const VALUE_SEQUENCE = 17;
export const VALUE_STRUCT = 20;
export const VALUE_MAP = 21;

export const ARTIFACT_FORMAT_TLBC = 1;
export const ARTIFACT_FORMAT_COMPILER_BINARY = 2;

const U16_MAX = 0xffff;
const U32_MAX = 0xffff_ffff;
const U64_MAX = 0xffff_ffff_ffff_ffffn;

function bytesOf(value) {
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  }
  throw new TypeError("expected an ArrayBuffer or typed-array view");
}

function checkedU64(value, name) {
  if (typeof value === "number" && !Number.isSafeInteger(value)) {
    throw new TypeError(`${name} must be a safe integer or BigInt`);
  }
  const integer = typeof value === "bigint" ? value : BigInt(value);
  if (integer < 0n || integer > U64_MAX) throw new RangeError(`${name} does not fit u64`);
  return integer;
}

function concatenate(parts) {
  const views = parts.map(bytesOf);
  const length = views.reduce((total, view) => total + view.byteLength, 0);
  const output = new Uint8Array(length);
  let offset = 0;
  for (const view of views) {
    output.set(view, offset);
    offset += view.byteLength;
  }
  return output;
}

export function valueRecord(tag, payload = new Uint8Array(), auxiliary = 0n) {
  if (!Number.isInteger(tag) || tag < 0 || tag > U16_MAX) {
    throw new RangeError("value tag does not fit u16");
  }
  const body = bytesOf(payload);
  if (body.byteLength > U32_MAX) throw new RangeError("value payload does not fit u32");
  const paddedLength = (VALUE_HEADER_BYTES + body.byteLength + 7) & ~7;
  const output = new Uint8Array(paddedLength);
  const view = new DataView(output.buffer);
  view.setUint16(0, tag, true);
  view.setUint32(4, body.byteLength, true);
  view.setBigUint64(8, checkedU64(auxiliary, "auxiliary"), true);
  output.set(body, VALUE_HEADER_BYTES);
  return output.buffer;
}

export function u32Value(value) {
  if (!Number.isInteger(value) || value < 0 || value > U32_MAX) {
    throw new RangeError("value does not fit u32");
  }
  const payload = new ArrayBuffer(4);
  new DataView(payload).setUint32(0, value, true);
  return valueRecord(VALUE_U32, payload);
}

export function charValue(value) {
  if (typeof value !== "string" || [...value].length !== 1) {
    throw new TypeError("char value must contain exactly one Unicode scalar");
  }
  const scalar = value.codePointAt(0);
  if (scalar >= 0xd800 && scalar <= 0xdfff) {
    throw new TypeError("char value must not be a surrogate");
  }
  const payload = new ArrayBuffer(4);
  new DataView(payload).setUint32(0, scalar, true);
  return valueRecord(VALUE_CHAR, payload);
}

export function parseCharValue(record) {
  const bytes = bytesOf(record);
  if (bytes.byteLength !== 24) {
    throw new RangeError("Char record must have a 24-byte canonical length");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const scalar = view.getUint32(16, true);
  if (
    view.getUint16(0, true) !== VALUE_CHAR ||
    view.getUint16(2, true) !== 0 ||
    view.getUint32(4, true) !== 4 ||
    view.getBigUint64(8, true) !== 0n ||
    bytes.subarray(20).some((byte) => byte !== 0)
  ) {
    throw new TypeError("value record is not a canonical Char value");
  }
  if (scalar > 0x10ffff || (scalar >= 0xd800 && scalar <= 0xdfff)) {
    throw new RangeError("Char value is not a Unicode scalar");
  }
  return String.fromCodePoint(scalar);
}

export function u64Value(value) {
  const payload = new ArrayBuffer(8);
  new DataView(payload).setBigUint64(0, checkedU64(value, "value"), true);
  return valueRecord(VALUE_U64, payload);
}

export function sequenceValue(values) {
  if (!Array.isArray(values)) {
    throw new TypeError("sequence values must be an array of encoded records");
  }
  return valueRecord(VALUE_SEQUENCE, concatenate(values), BigInt(values.length));
}

export function structValue(fields) {
  if (!Array.isArray(fields)) {
    throw new TypeError("struct fields must be an array of [name, encoded value] pairs");
  }
  const names = new Set();
  const parts = [];
  for (const field of fields) {
    if (!Array.isArray(field) || field.length !== 2) {
      throw new TypeError("each struct field must be a [name, encoded value] pair");
    }
    const [name, value] = field;
    if (typeof name !== "string" || name.length === 0) {
      throw new TypeError("struct field names must be nonempty strings");
    }
    for (const character of name) {
      const scalar = character.codePointAt(0);
      if (scalar >= 0xd800 && scalar <= 0xdfff) {
        throw new TypeError("struct field names must contain valid Unicode scalars");
      }
    }
    if (names.has(name)) throw new TypeError(`duplicate struct field ${JSON.stringify(name)}`);
    names.add(name);
    const encodedName = new TextEncoder().encode(name);
    if (encodedName.byteLength > U16_MAX) throw new RangeError("struct field name exceeds 65535 UTF-8 bytes");
    const header = new Uint8Array(8);
    new DataView(header.buffer).setUint16(0, encodedName.byteLength, true);
    const namePadding = (-(8 + encodedName.byteLength)) & 7;
    parts.push(header, encodedName, new Uint8Array(namePadding), bytesOf(value));
  }
  return valueRecord(VALUE_STRUCT, concatenate(parts), BigInt(fields.length));
}

export function mapValue(entries) {
  if (!Array.isArray(entries)) {
    throw new TypeError("map entries must be an array of [encoded key, encoded value] pairs");
  }
  const records = [];
  for (const entry of entries) {
    if (!Array.isArray(entry) || entry.length !== 2) {
      throw new TypeError("each map entry must be an [encoded key, encoded value] pair");
    }
    records.push(entry[0], entry[1]);
  }
  return valueRecord(VALUE_MAP, concatenate(records), BigInt(entries.length));
}

export function handleValue(handle) {
  return valueRecord(VALUE_HANDLE, new Uint8Array(), checkedU64(handle, "handle"));
}

export function bytesValue(value) {
  return valueRecord(VALUE_BYTES, value);
}

export function utf8Value(value) {
  if (typeof value !== "string") {
    throw new TypeError("expected a string");
  }
  for (const character of value) {
    const codePoint = character.codePointAt(0);
    if (codePoint >= 0xd800 && codePoint <= 0xdfff) {
      throw new TypeError("string contains a non-Unicode scalar value");
    }
  }
  return valueRecord(VALUE_UTF8, new TextEncoder().encode(value));
}

export function parseUtf8Value(record) {
  const bytes = bytesOf(record);
  if (bytes.byteLength < VALUE_HEADER_BYTES) {
    throw new RangeError("UTF-8 value record is shorter than its fixed header");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const length = view.getUint32(4, true);
  if (
    view.getUint16(0, true) !== VALUE_UTF8 ||
    view.getUint16(2, true) !== 0 ||
    view.getBigUint64(8, true) !== 0n
  ) {
    throw new TypeError("value record is not a canonical UTF-8 value");
  }
  const paddedLength = Math.ceil((VALUE_HEADER_BYTES + length) / 8) * 8;
  if (bytes.byteLength !== paddedLength) {
    throw new RangeError("UTF-8 value record length is not canonical");
  }
  const end = VALUE_HEADER_BYTES + length;
  for (let offset = end; offset < paddedLength; offset += 1) {
    if (bytes[offset] !== 0) {
      throw new TypeError("UTF-8 value record padding must be zero");
    }
  }
  try {
    return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(
      bytes.subarray(VALUE_HEADER_BYTES, end),
    );
  } catch (error) {
    throw new TypeError("UTF-8 payload is invalid", { cause: error });
  }
}

export function makeRequest(opcode, payload = new Uint8Array(), correlationId = 0n) {
  if (!Number.isInteger(opcode) || opcode < 0 || opcode > U16_MAX) {
    throw new RangeError("opcode does not fit u16");
  }
  const body = bytesOf(payload);
  if (body.byteLength > U32_MAX || HEADER_BYTES + body.byteLength > MAX_FRAME_BYTES) {
    throw new RangeError("payload exceeds the v2 frame limit");
  }
  const output = new Uint8Array(HEADER_BYTES + body.byteLength);
  output.set([0x54, 0x4c, 0x56, 0x32]); // TLV2
  const view = new DataView(output.buffer);
  view.setUint16(4, 2, true);
  view.setUint16(6, 0, true);
  view.setUint16(8, HEADER_BYTES, true);
  view.setUint16(10, opcode, true);
  view.setUint32(20, body.byteLength, true);
  view.setBigUint64(24, checkedU64(correlationId, "correlationId"), true);
  output.set(body, HEADER_BYTES);
  return output.buffer;
}

export function makeVmCreateRequest(
  program,
  maxHeapBytes,
  maxHeapObjects,
  maxCallDepth,
  flags = 0,
  correlationId = 0n,
) {
  const payload = concatenate([
    handleValue(program),
    u64Value(maxHeapBytes),
    u32Value(maxHeapObjects),
    u32Value(maxCallDepth),
    u32Value(flags),
  ]);
  return makeRequest(OPCODE_VM_CREATE, payload, correlationId);
}

export function makeVmInvokeRequest(
  vm,
  exportId,
  fuel,
  maxResultBytes,
  arguments_,
  correlationId = 0n,
) {
  const vmHandle = checkedU64(vm, "vm");
  if (vmHandle === 0n) throw new RangeError("vm must be a nonzero handle");
  if (!Number.isInteger(exportId) || exportId < 0 || exportId > U32_MAX) {
    throw new RangeError("exportId does not fit u32");
  }
  const instructionFuel = checkedU64(fuel, "fuel");
  if (instructionFuel === 0n) throw new RangeError("fuel must be nonzero");
  if (
    !Number.isInteger(maxResultBytes) ||
    maxResultBytes < 0 ||
    maxResultBytes > MAX_RESULT_BYTES
  ) {
    throw new RangeError(`maxResultBytes must be between 0 and ${MAX_RESULT_BYTES}`);
  }
  const payload = concatenate([
    handleValue(vmHandle),
    u32Value(exportId),
    u64Value(instructionFuel),
    u32Value(maxResultBytes),
    sequenceValue(arguments_),
  ]);
  return makeRequest(OPCODE_VM_INVOKE, payload, correlationId);
}

export function programLoadPayload(artifact, artifactFormat = ARTIFACT_FORMAT_TLBC) {
  if (
    artifactFormat !== ARTIFACT_FORMAT_TLBC &&
    artifactFormat !== ARTIFACT_FORMAT_COMPILER_BINARY
  ) {
    throw new RangeError("artifactFormat must be 1 (TLBC) or 2 (compiler binary)");
  }
  const body = bytesOf(artifact);
  const limit = artifactFormat === ARTIFACT_FORMAT_TLBC ? 16 * 1024 * 1024 : 8 * 1024 * 1024;
  if (body.byteLength === 0 || body.byteLength > limit) {
    throw new RangeError(`artifact length must be between 1 and ${limit} bytes`);
  }
  return concatenate([u32Value(artifactFormat), bytesValue(body)]).buffer;
}

export function makeProgramLoadRequest(
  artifact,
  correlationId = 0n,
  artifactFormat = ARTIFACT_FORMAT_TLBC,
) {
  const payload = programLoadPayload(artifact, artifactFormat);
  return makeRequest(OPCODE_PROGRAM_LOAD, payload, correlationId);
}

export function makeHandleReleaseRequest(handle, correlationId = 0n) {
  return makeRequest(OPCODE_HANDLE_RELEASE, handleValue(handle), correlationId);
}

export function parseFrame(frame) {
  const bytes = bytesOf(frame);
  if (bytes.byteLength < HEADER_BYTES || bytes.byteLength > MAX_FRAME_BYTES) {
    throw new RangeError("frame length is outside the v2 bounds");
  }
  if (bytes[0] !== 0x54 || bytes[1] !== 0x4c || bytes[2] !== 0x56 || bytes[3] !== 0x32) {
    throw new TypeError("frame magic is not TLV2");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (
    view.getUint16(4, true) !== SCHEMA_MAJOR ||
    view.getUint16(6, true) > SCHEMA_MINOR_SUPPORTED
  ) {
    throw new RangeError("unsupported Tynra wire version");
  }
  if (view.getUint16(8, true) !== HEADER_BYTES) {
    throw new TypeError("noncanonical header length");
  }
  const payloadLength = view.getUint32(20, true);
  if (HEADER_BYTES + payloadLength !== bytes.byteLength) {
    throw new TypeError("payload length does not match the frame length");
  }
  const flags = view.getUint32(12, true);
  const status = view.getUint32(16, true);
  if (flags !== 0 && flags !== FLAG_RESPONSE) {
    throw new TypeError("noncanonical frame flags");
  }
  if (flags === 0 && status !== 0) {
    throw new TypeError("request status must be zero");
  }
  return Object.freeze({
    opcode: view.getUint16(10, true),
    flags,
    status,
    payloadLength,
    correlationId: view.getBigUint64(24, true),
    payload: bytes.slice(HEADER_BYTES).buffer,
  });
}

export function parseHandleResponse(frame) {
  const bytes = bytesOf(frame);
  const parsed = parseFrame(bytes);
  if (
    parsed.flags !== FLAG_RESPONSE ||
    parsed.status !== 0 ||
    parsed.payloadLength !== VALUE_HEADER_BYTES
  ) {
    throw new TypeError("response is not a successful single-handle response");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const offset = HEADER_BYTES;
  const handle = view.getBigUint64(offset + 8, true);
  if (
    view.getUint16(offset, true) !== VALUE_HANDLE ||
    view.getUint16(offset + 2, true) !== 0 ||
    view.getUint32(offset + 4, true) !== 0 ||
    handle === 0n
  ) {
    throw new TypeError("response payload is not a canonical Handle value");
  }
  return handle;
}

/**
 * Decode a successful minor-2 VM_INVOKE Sequence stdout envelope.
 *
 * Returns a frozen `{ result, stdout }`: `result` is the canonical encoded
 * value record of the invocation result (undefined when the envelope carries
 * no result record), and `stdout` is the invoked function's captured stdout
 * as text. Error responses are rejected.
 */
export function parseVmInvokeResponse(frame) {
  const bytes = bytesOf(frame);
  const parsed = parseFrame(bytes);
  if (parsed.flags !== FLAG_RESPONSE || parsed.status !== 0) {
    throw new TypeError("response is not a successful VM_INVOKE response");
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const start = HEADER_BYTES;
  if (
    view.getUint16(start, true) !== VALUE_SEQUENCE ||
    view.getUint16(start + 2, true) !== 0
  ) {
    throw new TypeError("VM_INVOKE success payload is not a Sequence envelope");
  }
  const innerLength = view.getUint32(start + 4, true);
  const count = view.getBigUint64(start + 8, true);
  const innerStart = start + VALUE_HEADER_BYTES;
  const innerEnd = innerStart + innerLength;
  const paddedEnd = Math.ceil(innerEnd / 8) * 8;
  if (paddedEnd !== bytes.byteLength) {
    throw new TypeError("trailing data after the VM_INVOKE stdout envelope");
  }
  for (let offset = innerEnd; offset < paddedEnd; offset += 1) {
    if (bytes[offset] !== 0) {
      throw new TypeError("VM_INVOKE envelope padding must be zero");
    }
  }
  const records = [];
  let offset = innerStart;
  while (offset < innerEnd) {
    if (innerEnd - offset < VALUE_HEADER_BYTES) {
      throw new TypeError("sequence record is shorter than its fixed header");
    }
    const length = view.getUint32(offset + 4, true);
    const end = offset + VALUE_HEADER_BYTES + length;
    const padded = Math.ceil(end / 8) * 8;
    if (padded > innerEnd) {
      throw new TypeError("sequence record payload overruns the sequence");
    }
    for (let padding = end; padding < padded; padding += 1) {
      if (bytes[padding] !== 0) {
        throw new TypeError("sequence record padding must be zero");
      }
    }
    records.push(bytes.slice(offset, padded));
    offset = padded;
  }
  if ((count !== 1n && count !== 2n) || records.length !== Number(count)) {
    throw new TypeError("VM_INVOKE stdout envelope record count is not canonical");
  }
  const result = count === 2n ? records[0] : undefined;
  return Object.freeze({ result, stdout: parseUtf8Value(records[records.length - 1]) });
}
