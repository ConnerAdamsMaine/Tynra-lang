//! Typed Struct (tag 20) and Map (tag 21) value marshalling across the v2 binary C ABI.

use tynra::v2::*;

const MAX_VM_HEAP_BYTES: u64 = 4 * 1024 * 1024;
const MAX_VM_HEAP_OBJECTS: u32 = 1_000_000;
const MAX_VM_CALL_DEPTH: u32 = 16;
const VALUE_I64_TAG: u16 = 9;
const VALUE_UTF8_TAG: u16 = 13;
const VALUE_BOOL_TAG: u16 = 1;
const VALUE_CHAR_TAG: u16 = 19;
const VALUE_SEQUENCE_TAG: u16 = 17;

#[test]
fn struct_and_map_arguments_round_trip_and_preserve_nested_values() {
    let runtime = create_runtime();
    let program = load_program(
        runtime,
        "fn fields(value) { return value.x } fn lookup(value) { return map_get(value, \"name\") } fn nested(value) { return value.info.label }",
    );
    let vm = create_vm(runtime, program);

    let structure = struct_record(&[("x", i64_record(42))]);
    let (status, written, response) = invoke(runtime, vm, 0, 256, &[structure]);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK, "{response:?}");
    assert_eq!(written, 88);
    let result = HEADER_BYTES + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, result), VALUE_I64_TAG);
    assert_eq!(read_u64(&response, result + VALUE_HEADER_BYTES), 42);

    let map = map_record(&[(utf8_record("name"), utf8_record("Tynra"))]);
    let (status, written, response) = invoke(runtime, vm, 1, 256, &[map]);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 88);
    assert_eq!(read_u16(&response, result), VALUE_UTF8_TAG);
    assert_eq!(read_u32(&response, result + 4), 5);
    assert_eq!(&response[result + VALUE_HEADER_BYTES..result + VALUE_HEADER_BYTES + 5], b"Tynra");

    let duplicate_keys = map_record(&[
        (utf8_record("name"), utf8_record("first")),
        (utf8_record("name"), utf8_record("last")),
    ]);
    let (status, written, response) = invoke(runtime, vm, 1, 256, &[duplicate_keys]);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 88);
    assert_eq!(read_u32(&response, result + 4), 4);
    assert_eq!(&response[result + VALUE_HEADER_BYTES..result + VALUE_HEADER_BYTES + 4], b"last");

    let inner = struct_record(&[("label", utf8_record("ok"))]);
    let outer = struct_record(&[("info", inner)]);
    let (status, written, response) = invoke(runtime, vm, 2, 512, &[outer]);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 88);
    assert_eq!(read_u16(&response, result), VALUE_UTF8_TAG);
    assert_eq!(read_u32(&response, result + 4), 2);
    assert_eq!(&response[result + VALUE_HEADER_BYTES..result + VALUE_HEADER_BYTES + 2], b"ok");

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn struct_and_map_results_emit_distinct_typed_records() {
    let runtime = create_runtime();
    let program = load_program(
        runtime,
        "struct Point { x, name } fn point() { return Point(7, \"p\") } fn mapping() { let result = map_new()\n map_set(result, \"ok\", true)\n return result }",
    );
    let vm = create_vm(runtime, program);

    let (status, written, response) = invoke(runtime, vm, 0, 512, &[]);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 160);
    let envelope = HEADER_BYTES;
    assert_eq!(read_u16(&response, envelope), VALUE_SEQUENCE);
    assert_eq!(read_u64(&response, envelope + 8), 2);
    let structure = envelope + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, structure), VALUE_STRUCT);
    assert_eq!(read_u64(&response, structure + 8), 2);
    let fields = structure + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, fields), 1);
    assert_eq!(&response[fields + 8..fields + 9], b"x");
    let number = fields + 8;
    let number_padded = align_to_8(number + 1);
    assert_eq!(read_u16(&response, number_padded), VALUE_I64_TAG);
    let name = number_padded + VALUE_HEADER_BYTES + 8;
    assert_eq!(read_u16(&response, name), 4);
    assert_eq!(&response[name + 8..name + 12], b"name");
    assert_eq!(read_u16(&response, name + 16), VALUE_UTF8_TAG);

    let (status, written, response) = invoke(runtime, vm, 1, 512, &[]);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 128);
    let map = HEADER_BYTES + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, map), VALUE_MAP);
    assert_eq!(read_u64(&response, map + 8), 1);
    let key = map + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, key), VALUE_UTF8_TAG);
    assert_eq!(read_u32(&response, key + 4), 2);
    assert_eq!(&response[key + VALUE_HEADER_BYTES..key + VALUE_HEADER_BYTES + 2], b"ok");
    let value = key + VALUE_HEADER_BYTES + 8;
    assert_eq!(read_u16(&response, value), VALUE_BOOL_TAG);
    assert_eq!(response[value + VALUE_HEADER_BYTES], 1);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn unicode_char_values_round_trip_through_vm_invoke() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn identity(value) { return value }");
    let vm = create_vm(runtime, program);
    let scalar = 0x1f980u32;
    let character = record(VALUE_CHAR_TAG, 0, &scalar.to_le_bytes());

    let (status, written, response) = invoke(runtime, vm, 0, 256, &[character]);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 88);
    let envelope = HEADER_BYTES;
    assert_eq!(read_u16(&response, envelope), VALUE_SEQUENCE_TAG);
    assert_eq!(read_u64(&response, envelope + 8), 2);
    let result = envelope + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, result), VALUE_CHAR_TAG);
    assert_eq!(read_u32(&response, result + 4), 4);
    assert_eq!(read_u32(&response, result + VALUE_HEADER_BYTES), scalar);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn malformed_aggregate_value_records_are_rejected_before_dispatch() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn identity(value) { return value }");
    let vm = create_vm(runtime, program);

    let mut invalid_padding = struct_record(&[("x", i64_record(1))]);
    // The byte after the one-byte field name is required zero padding.
    invalid_padding[VALUE_HEADER_BYTES + 8 + 1] = 0x80;
    let duplicate = struct_record(&[("x", i64_record(1)), ("x", i64_record(2))]);
    let invalid_surrogate = record(VALUE_CHAR_TAG, 0, &0xd800u32.to_le_bytes());
    let invalid_out_of_range = record(VALUE_CHAR_TAG, 0, &0x110000u32.to_le_bytes());
    let invalid_char_auxiliary = record(VALUE_CHAR_TAG, 1, &u32::from('x').to_le_bytes());
    for malformed in [
        duplicate,
        invalid_padding,
        record(VALUE_MAP, 1, &[]),
        invalid_surrogate,
        invalid_out_of_range,
        invalid_char_auxiliary,
    ] {
        let (status, written, _) = invoke(runtime, vm, 0, 256, &[malformed]);
        assert_eq!(status, TYNRA_STATUS_INVALID_FRAME);
        assert_eq!(written, 0);
    }

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

fn load_program(runtime: TynraRuntimeHandle, source: &str) -> TynraHandle {
    let artifact = tynra::compile_source(source).unwrap().to_binary_artifact().unwrap();
    let payload = concat_records(&[u32_record(2), record(12, 0, &artifact)]);
    let (status, written, response) = call(runtime, OPCODE_PROGRAM_LOAD, &payload, 48);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(written, 48);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    read_u64(&response, HEADER_BYTES + 8)
}

fn create_vm(runtime: TynraRuntimeHandle, program: TynraHandle) -> TynraHandle {
    let payload = concat_records(&[
        record(14, program, &[]),
        u64_record(MAX_VM_HEAP_BYTES),
        u32_record(MAX_VM_HEAP_OBJECTS),
        u32_record(MAX_VM_CALL_DEPTH),
        u32_record(0),
    ]);
    let (status, written, response) = call(runtime, OPCODE_VM_CREATE, &payload, 48);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(written, 48);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    read_u64(&response, HEADER_BYTES + 8)
}

fn invoke(
    runtime: TynraRuntimeHandle,
    vm: TynraHandle,
    export_id: u32,
    max_result_bytes: u32,
    arguments: &[Vec<u8>],
) -> (TynraStatus, u64, Vec<u8>) {
    let payload = concat_records(&[
        record(14, vm, &[]),
        u32_record(export_id),
        u64_record(10_000),
        u32_record(max_result_bytes),
        record(17, arguments.len() as u64, &arguments.concat()),
    ]);
    call(runtime, OPCODE_VM_INVOKE, &payload, 32 + 512)
}

fn struct_record(fields: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut payload = Vec::new();
    for (name, value) in fields {
        payload.extend_from_slice(&(name.len() as u16).to_le_bytes());
        payload.extend_from_slice(&[0; 6]);
        payload.extend_from_slice(name.as_bytes());
        payload.resize(align_to_8(payload.len()), 0);
        payload.extend_from_slice(value);
    }
    record(VALUE_STRUCT, fields.len() as u64, &payload)
}

fn map_record(entries: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let mut payload = Vec::new();
    for (key, value) in entries {
        payload.extend_from_slice(key);
        payload.extend_from_slice(value);
    }
    record(VALUE_MAP, entries.len() as u64, &payload)
}

fn i64_record(value: i64) -> Vec<u8> {
    record(VALUE_I64_TAG, 0, &value.to_le_bytes())
}

fn utf8_record(value: &str) -> Vec<u8> {
    record(VALUE_UTF8_TAG, 0, value.as_bytes())
}

fn u32_record(value: u32) -> Vec<u8> {
    record(4, 0, &value.to_le_bytes())
}

fn u64_record(value: u64) -> Vec<u8> {
    record(5, 0, &value.to_le_bytes())
}

fn record(tag: u16, auxiliary: u64, payload: &[u8]) -> Vec<u8> {
    let length = align_to_8(VALUE_HEADER_BYTES + payload.len());
    let mut result = vec![0; length];
    result[0..2].copy_from_slice(&tag.to_le_bytes());
    result[4..8].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    result[8..16].copy_from_slice(&auxiliary.to_le_bytes());
    result[VALUE_HEADER_BYTES..VALUE_HEADER_BYTES + payload.len()].copy_from_slice(payload);
    result
}

fn concat_records(records: &[Vec<u8>]) -> Vec<u8> {
    records.concat()
}

fn align_to_8(value: usize) -> usize {
    (value + 7) & !7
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

fn call(runtime: TynraRuntimeHandle, opcode: u16, payload: &[u8], capacity: usize) -> (TynraStatus, u64, Vec<u8>) {
    let mut request = vec![0; HEADER_BYTES + payload.len()];
    request[0..4].copy_from_slice(&MAGIC);
    request[4..6].copy_from_slice(&SCHEMA_MAJOR.to_le_bytes());
    request[6..8].copy_from_slice(&SCHEMA_MINOR.to_le_bytes());
    request[8..10].copy_from_slice(&(HEADER_BYTES as u16).to_le_bytes());
    request[10..12].copy_from_slice(&opcode.to_le_bytes());
    request[20..24].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    request[HEADER_BYTES..].copy_from_slice(payload);

    let mut response = vec![0xa5; capacity];
    let mut written = 0;
    // SAFETY: request, response, and the written count each use separate live storage.
    let status = unsafe {
        tynra_v2_call(
            runtime,
            TynraBuffer {
                data:   request.as_ptr(),
                length: request.len() as u64,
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
    let payload = record(14, handle, &[]);
    let (status, written, response) = call(runtime, OPCODE_HANDLE_RELEASE, &payload, 48);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(written, 32);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
}

fn create_runtime() -> TynraRuntimeHandle {
    let mut runtime = 0;
    // SAFETY: `runtime` is valid output storage.
    assert_eq!(unsafe { tynra_v2_runtime_create(&mut runtime) }, TYNRA_STATUS_OK);
    runtime
}
