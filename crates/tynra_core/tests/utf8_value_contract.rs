//! Heap string (UTF-8, tag 13) marshalling across the v2 binary C ABI.
//!
//! VM heap `String` values are immutable owned UTF-8 values, so they marshal
//! as the spec's existing UTF-8 record in both directions; string arguments
//! import as VM-local heap strings through the session heap. Mutable,
//! pointer-addressed heap buffers stay unmarshalled: they report
//! `INVALID_ARGUMENT` rather than a `Bytes` snapshot. Successful results
//! travel inside the minor-2 Sequence stdout envelope.

use tynra::v2::*;

const MAX_VM_HEAP_BYTES: u64 = 4 * 1024 * 1024;
const MAX_VM_HEAP_OBJECTS: u32 = 1_000_000;
const MAX_VM_CALL_DEPTH: u32 = 16;
/// Tags not re-exported by `tynra::v2`; Slice (16) and UTF-8 (13) are.
const VALUE_BYTES_TAG: u16 = 12;
const VALUE_I64_TAG: u16 = 9;

#[test]
fn string_results_round_trip_through_the_c_abi() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn greet() { return \"héllo\" } fn nothing() { return \"\" }");
    let vm = create_vm(runtime, program);

    // The result travels inside the envelope: Sequence record (16-byte
    // header, inner payload 24 + 16 = 40) + empty stdout record (16)
    // = 56 response payload bytes; 32-byte frame header makes 88 written.
    let (status, written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 256, 0, &[]), 32 + 256);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 88);
    let record = HEADER_BYTES;
    assert_eq!(read_u16(&response, record), 17);
    assert_eq!(read_u32(&response, record + 4), 40);
    assert_eq!(read_u64(&response, record + 8), 2);
    let text = record + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, text), VALUE_UTF8);
    assert_eq!(read_u16(&response, text + 2), 0);
    assert_eq!(read_u32(&response, text + 4), 6);
    assert_eq!(read_u64(&response, text + 8), 0);
    assert_eq!(&response[text + VALUE_HEADER_BYTES..text + VALUE_HEADER_BYTES + 6], "héllo".as_bytes());
    // Padding after the six payload bytes is zero.
    assert_eq!(&response[text + VALUE_HEADER_BYTES + 6..text + VALUE_HEADER_BYTES + 8], &[0u8; 2]);

    // The empty string is the canonical zero-length payload form: the inner
    // UTF-8 record is 16 bare bytes, Sequence inner payload 32, response
    // payload 48, 80 written.
    let (status, written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 1, 1000, 256, 0, &[]), 32 + 256);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 80);
    assert_eq!(read_u16(&response, record), 17);
    assert_eq!(read_u32(&response, record + 4), 32);
    assert_eq!(read_u64(&response, record + 8), 2);
    assert_eq!(read_u16(&response, text), VALUE_UTF8);
    assert_eq!(read_u32(&response, text + 4), 0);
    assert_eq!(read_u64(&response, text + 8), 0);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn string_arguments_round_trip_through_the_c_abi() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn count(text) { return len(text) } fn first(text) { return text[0] }");
    let vm = create_vm(runtime, program);

    // The argument is used by the function: len() counts characters, not
    // bytes, so "héllo" reports 5. The I64 result sits inside the envelope:
    // Sequence header (16) + I64 record (24) + empty stdout (16); 88 total.
    let (status, written, response) = call(
        runtime,
        OPCODE_VM_INVOKE,
        &vm_invoke_payload(vm, 0, 1000, 256, 1, &[utf8_record("héllo")]),
        32 + 256,
    );
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 88);
    assert_eq!(read_u16(&response, HEADER_BYTES + VALUE_HEADER_BYTES), VALUE_I64_TAG);
    assert_eq!(read_u64(&response, HEADER_BYTES + VALUE_HEADER_BYTES + 16), 5);

    // String argument in, string result out: s[0] of "abc" is the one-byte
    // "a" string record inside the envelope.
    let (status, _written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 1, 1000, 256, 1, &[utf8_record("abc")]), 32 + 256);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    // Sequence header (16) + UTF-8 record (1 payload byte padded to 24) +
    // empty stdout (16); 88 written bytes total.
    assert_eq!(written, 88);
    assert_eq!(read_u16(&response, HEADER_BYTES + VALUE_HEADER_BYTES), VALUE_UTF8);
    assert_eq!(read_u32(&response, HEADER_BYTES + VALUE_HEADER_BYTES + 4), 1);
    assert_eq!(response[HEADER_BYTES + 2 * VALUE_HEADER_BYTES], b'a');

    // An empty string argument marshals into an empty VM heap string.
    let (status, _written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 256, 1, &[utf8_record("")]), 32 + 256);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(read_u16(&response, HEADER_BYTES + VALUE_HEADER_BYTES), VALUE_I64_TAG);
    assert_eq!(read_u64(&response, HEADER_BYTES + VALUE_HEADER_BYTES + 16), 0);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn echo_preserves_utf8_records_byte_for_byte() {
    let runtime = create_runtime();

    for payload in [
        utf8_record("héllo"),
        utf8_record(""),
        concat_records(&[utf8_record("abc"), u32_record(42)]),
    ] {
        let (status, written, response) = call(runtime, OPCODE_ECHO, &payload, 512);
        assert_eq!(status, TYNRA_STATUS_OK);
        assert_eq!(written as usize, HEADER_BYTES + payload.len());
        assert_eq!(&response[HEADER_BYTES..written as usize], payload.as_slice());
    }

    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn invalid_utf8_arguments_are_rejected_with_written_zero() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn count(text) { return len(text) }");
    let vm = create_vm(runtime, program);

    // Invalid UTF-8 in a UTF-8 record is wire-malformed: rejected by the
    // request decoder before dispatch, so no response is produced and 0
    // bytes are written.
    let (status, written, _) = call(
        runtime,
        OPCODE_VM_INVOKE,
        &vm_invoke_payload(vm, 0, 1000, 256, 1, &[record(13, 0, &[0xff, 0xfe])]),
        32 + 256,
    );
    assert_eq!(status, TYNRA_STATUS_INVALID_FRAME);
    assert_eq!(written, 0);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn byte_records_stay_unmarshalled_without_tag_coercion() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn count(text) { return len(text) }");
    let vm = create_vm(runtime, program);

    // Byte-buffer payloads of valid UTF-8 text are not silently retagged to
    // strings: the wire tag is part of the schema and there is no coercion,
    // so the boundary reports INVALID_ARGUMENT after producing a response.
    let (status, written, response) = call(
        runtime,
        OPCODE_VM_INVOKE,
        &vm_invoke_payload(vm, 0, 1000, 256, 1, &[record(VALUE_BYTES_TAG, 0, b"abc")]),
        32 + 256,
    );
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_INVALID_ARGUMENT);
    assert_eq!(written, 48);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn oversized_string_payloads_are_rejected() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn count(text) { return len(text) } fn greet() { return \"héllo\" }");
    let vm = create_vm(runtime, program);

    // An argument record whose declared payload length overruns the frame
    // is wire-malformed: rejected before dispatch with 0 bytes written.
    let mut oversized = record(13, 0, b"x");
    oversized[4..8].copy_from_slice(&0x00ff_ffffu32.to_le_bytes());
    let (status, written, _) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 256, 1, &[oversized]), 32 + 256);
    assert_eq!(status, TYNRA_STATUS_INVALID_FRAME);
    assert_eq!(written, 0);

    // The 56-byte envelope cannot fit the 16-byte declared bound: bounded
    // VM_TRAP response, not BUFFER_TOO_SMALL and not a partially encoded
    // value.
    let (status, written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 1, 1000, 16, 0, &[]), 32 + 16);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_VM_TRAP);
    assert_eq!(written, 48);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

fn load_program(runtime: TynraRuntimeHandle, source: &str) -> TynraHandle {
    let compiled = tynra::compile_source(source).unwrap();
    let artifact = compiled.to_binary_artifact().unwrap();
    let payload = concat_records(&[u32_record(2), bytes_record(&artifact)]);
    let (status, written, response) = call(runtime, OPCODE_PROGRAM_LOAD, &payload, 48);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(written, 48);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    read_u64(&response, HEADER_BYTES + 8)
}

fn create_vm(runtime: TynraRuntimeHandle, program: TynraHandle) -> TynraHandle {
    let payload = concat_records(&[
        handle_record(program),
        u64_record(MAX_VM_HEAP_BYTES),
        u32_record(MAX_VM_HEAP_OBJECTS),
        u32_record(MAX_VM_CALL_DEPTH),
        u32_record(0),
    ]);
    let (status, written, response) = call(runtime, OPCODE_VM_CREATE, &payload, 48);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(written, 48);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    let vm = read_u64(&response, HEADER_BYTES + 8);
    assert_ne!(vm, 0);
    vm
}

fn vm_invoke_payload(
    vm: TynraHandle,
    export_id: u32,
    fuel: u64,
    max_result_bytes: u32,
    argument_count: u64,
    arguments: &[Vec<u8>],
) -> Vec<u8> {
    concat_records(&[
        handle_record(vm),
        u32_record(export_id),
        u64_record(fuel),
        u32_record(max_result_bytes),
        sequence_record(argument_count, arguments),
    ])
}

fn call(runtime: TynraRuntimeHandle, opcode: u16, payload: &[u8], capacity: usize) -> (TynraStatus, u64, Vec<u8>) {
    let mut bytes = vec![0u8; HEADER_BYTES + payload.len()];
    bytes[0..4].copy_from_slice(&MAGIC);
    bytes[4..6].copy_from_slice(&SCHEMA_MAJOR.to_le_bytes());
    bytes[6..8].copy_from_slice(&SCHEMA_MINOR.to_le_bytes());
    bytes[8..10].copy_from_slice(&(HEADER_BYTES as u16).to_le_bytes());
    bytes[10..12].copy_from_slice(&opcode.to_le_bytes());
    bytes[20..24].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    bytes[HEADER_BYTES..].copy_from_slice(payload);

    let mut response = vec![0xa5; capacity];
    let mut written = 0;
    // SAFETY: request, response, and output length use live disjoint storage.
    let status = unsafe {
        tynra_v2_call(
            runtime,
            TynraBuffer {
                data:   bytes.as_ptr(),
                length: bytes.len() as u64,
            },
            TynraMutableBuffer {
                data:     response.as_mut_ptr(),
                capacity: response.len() as u64,
            },
            &mut written,
        )
    };
    (status, written, response)
}

fn release(runtime: TynraRuntimeHandle, handle: TynraHandle) {
    let (status, written, response) = call(runtime, OPCODE_HANDLE_RELEASE, &handle_record(handle), 48);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(written, 32);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
}

fn record(tag: u16, auxiliary: u64, payload: &[u8]) -> Vec<u8> {
    let unpadded = VALUE_HEADER_BYTES + payload.len();
    let padded = (unpadded + 7) & !7;
    let mut bytes = vec![0u8; padded];
    bytes[0..2].copy_from_slice(&tag.to_le_bytes());
    bytes[4..8].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    bytes[8..16].copy_from_slice(&auxiliary.to_le_bytes());
    bytes[VALUE_HEADER_BYTES..unpadded].copy_from_slice(payload);
    bytes
}

fn utf8_record(value: &str) -> Vec<u8> {
    record(13, 0, value.as_bytes())
}

fn u32_record(value: u32) -> Vec<u8> {
    record(4, 0, &value.to_le_bytes())
}

fn u64_record(value: u64) -> Vec<u8> {
    record(5, 0, &value.to_le_bytes())
}

fn bytes_record(value: &[u8]) -> Vec<u8> {
    record(12, 0, value)
}

fn handle_record(value: u64) -> Vec<u8> {
    record(14, value, &[])
}

fn sequence_record(count: u64, records: &[Vec<u8>]) -> Vec<u8> {
    record(17, count, &concat_records(records))
}

fn concat_records(records: &[Vec<u8>]) -> Vec<u8> {
    records.concat()
}

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes[offset..offset + 8]);
    u64::from_le_bytes(raw)
}

fn create_runtime() -> TynraRuntimeHandle {
    let mut runtime = 0;
    // SAFETY: `runtime` is valid output storage.
    assert_eq!(unsafe { tynra_v2_runtime_create(&mut runtime) }, TYNRA_STATUS_OK);
    runtime
}
