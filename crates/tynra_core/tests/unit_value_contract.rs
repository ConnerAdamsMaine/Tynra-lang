//! Unit (tag 18) value marshalling across the v2 binary C ABI.
//!
//! Unit is distinct from Null on the wire: Null (tag 0) models explicit
//! absence, Unit (tag 18, schema minor 1) models the language's `unit` value.

use tynra::v2::*;

const MAX_VM_HEAP_BYTES: u64 = 4 * 1024 * 1024;
const MAX_VM_HEAP_OBJECTS: u32 = 1_000_000;
const MAX_VM_CALL_DEPTH: u32 = 16;
/// Null keeps wire tag 0; it is not re-exported by `tynra::v2`.
const VALUE_NULL_TAG: u16 = 0;

#[test]
fn unit_argument_and_result_round_trip_through_the_c_abi() {
    let runtime = create_runtime();
    let program = load_identity_program(runtime);
    let vm = create_vm(runtime, program);

    for (argument_tag, expected_result_tag) in [(VALUE_UNIT, VALUE_UNIT), (VALUE_NULL_TAG, VALUE_NULL_TAG)] {
        let (status, written, response) = call(
            runtime,
            OPCODE_VM_INVOKE,
            &vm_invoke_payload(vm, 0, 100, 256, 1, &[unit_like_record(argument_tag)]),
            32 + 256,
        );
        assert_eq!(status, TYNRA_STATUS_OK, "invoke with argument tag {argument_tag}");
        assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
        // The minor-2 envelope: Sequence record (count 2) + bare result
        // record + empty UTF-8 stdout record = 48 payload bytes; 80 written.
        assert_eq!(written, (HEADER_BYTES + 3 * VALUE_HEADER_BYTES) as u64);
        assert_eq!(read_u16(&response, HEADER_BYTES), VALUE_SEQUENCE);
        assert_eq!(read_u64(&response, HEADER_BYTES + 8), 2);
        let result_record = HEADER_BYTES + VALUE_HEADER_BYTES;
        assert_eq!(read_u16(&response, result_record), expected_result_tag);
        // A unit result is a bare 16-byte record: no payload, no auxiliary.
        // It is followed by the empty stdout record: tag 13, then nothing
        // but zero bytes to the end of the frame.
        assert_eq!(read_u32(&response, result_record + 4), 0);
        assert_eq!(read_u64(&response, result_record + 8), 0);
        assert_eq!(read_u16(&response, result_record + VALUE_HEADER_BYTES), VALUE_UTF8);
        assert!(
            response[result_record + VALUE_HEADER_BYTES + 2..written as usize]
                .iter()
                .all(|byte| *byte == 0)
        );
    }

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn echo_preserves_unit_records_byte_for_byte() {
    let runtime = create_runtime();

    // A lone unit record and a unit mixed with a scalar both survive the
    // VM/JIT-free echo path exactly as sent.
    for payload in [
        unit_like_record(VALUE_UNIT),
        concat_records(&[unit_like_record(VALUE_UNIT), u32_record(42)]),
    ] {
        let (status, written, response) = call(runtime, OPCODE_ECHO, &payload, 256);
        assert_eq!(status, TYNRA_STATUS_OK);
        assert_eq!(written as usize, HEADER_BYTES + payload.len());
        assert_eq!(&response[HEADER_BYTES..written as usize], payload.as_slice());
    }

    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn malformed_unit_records_are_rejected_with_explicit_statuses() {
    let runtime = create_runtime();

    let nonzero_auxiliary = record(VALUE_UNIT, 1, &[]);
    let nonzero_payload = record(VALUE_UNIT, 0, &[1]);
    // A unit record with trailing garbage inside a sequence: the nested
    // cursor must reject bytes it cannot parse as complete records.
    let mut trailing_junk = concat_records(&[unit_like_record(VALUE_UNIT), unit_like_record(VALUE_UNIT)]);
    trailing_junk.push(0);

    for malformed in [nonzero_auxiliary, nonzero_payload, trailing_junk] {
        let (status, written, _) = call(runtime, OPCODE_ECHO, &malformed, 256);
        assert_eq!(status, TYNRA_STATUS_INVALID_FRAME);
        assert_eq!(written, 0);
    }

    // A unit record is not a handle: the release opcode must reject it during
    // request decoding, before any registry lookup or response is written.
    let (status, written, _) = call(runtime, OPCODE_HANDLE_RELEASE, &unit_like_record(VALUE_UNIT), 48);
    assert_eq!(status, TYNRA_STATUS_INVALID_FRAME);
    assert_eq!(written, 0);

    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

fn load_identity_program(runtime: TynraRuntimeHandle) -> TynraHandle {
    let compiled = tynra::compile_source("fn identity(value) { return value }").unwrap();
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

fn unit_like_record(tag: u16) -> Vec<u8> {
    record(tag, 0, &[])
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
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

fn create_runtime() -> TynraRuntimeHandle {
    let mut runtime = 0;
    // SAFETY: `runtime` is valid output storage.
    assert_eq!(unsafe { tynra_v2_runtime_create(&mut runtime) }, TYNRA_STATUS_OK);
    runtime
}
