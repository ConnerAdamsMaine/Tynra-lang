//! Fixed-scalar array (Slice, tag 16) marshalling across the v2 binary C ABI.
//!
//! A VM heap `Array` whose elements are all one scalar wire type marshals as
//! the spec's existing Slice record in both directions; strings, buffers,
//! mixed-scalar arrays and aggregates containing references stay unmarshalled.

use tynra::v2::*;

const MAX_VM_HEAP_BYTES: u64 = 4 * 1024 * 1024;
const MAX_VM_HEAP_OBJECTS: u32 = 1_000_000;
const MAX_VM_CALL_DEPTH: u32 = 16;
/// Scalar tags not re-exported by `tynra::v2`; Slice (tag 16) is.
const VALUE_BOOL_TAG: u16 = 1;
const VALUE_F64_TAG: u16 = 11;
const VALUE_U8_TAG: u16 = 2;
const VALUE_HANDLE_TAG: u16 = 14;
const VALUE_F32_TAG: u16 = 10;
const VALUE_I64_TAG: u16 = 9;

#[test]
fn scalar_array_result_round_trips_through_the_c_abi() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn make() { return [1, 2, 3] }");
    let vm = create_vm(runtime, program);

    let (status, written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 256, 0, &[]), 32 + 256);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    // The minor-2 envelope wraps the slice record: Sequence record (16-byte
    // header, inner payload 48 + 16 = 64) + empty stdout record (16)
    // = 80 response payload bytes; 32-byte frame header makes 112 written.
    assert_eq!(written, 112);
    let record = HEADER_BYTES;
    assert_eq!(read_u16(&response, record), 17);
    assert_eq!(read_u32(&response, record + 4), 64);
    assert_eq!(read_u64(&response, record + 8), 2);
    let slice = record + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, slice), VALUE_SLICE);
    assert_eq!(read_u16(&response, slice + 2), 0);
    assert_eq!(read_u32(&response, slice + 4), 32);
    assert_eq!(read_u64(&response, slice + 8), u64::from(VALUE_I64_TAG));
    assert_eq!(read_u64(&response, slice + 16), 3);
    for (index, expected) in [1i64, 2, 3].iter().enumerate() {
        let offset = slice + VALUE_HEADER_BYTES + 8 + index * 8;
        assert_eq!(read_u64(&response, offset), *expected as u64);
    }
    // The 48-byte slice record is already 8-aligned: no padding bytes follow.
    assert_eq!(written as usize, record + VALUE_HEADER_BYTES + 48 + VALUE_HEADER_BYTES);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn scalar_array_argument_round_trips_through_the_c_abi() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn second(items) { return items[1] } fn counted(items) { return len(items) }");
    let vm = create_vm(runtime, program);

    let elements = [10i64, 20];
    let (status, written, response) = call(
        runtime,
        OPCODE_VM_INVOKE,
        &vm_invoke_payload(vm, 0, 1000, 256, 1, &[slice_record(VALUE_I64_TAG, &i64_elements(&elements))]),
        32 + 256,
    );
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    // An I64 result sits inside the envelope: Sequence header (16) + I64
    // record (24) + empty stdout (16); 32-byte frame header makes 88.
    assert_eq!(written, 88);
    assert_eq!(read_u16(&response, HEADER_BYTES), 17);
    assert_eq!(read_u16(&response, HEADER_BYTES + VALUE_HEADER_BYTES), VALUE_I64_TAG);
    assert_eq!(read_u64(&response, HEADER_BYTES + VALUE_HEADER_BYTES + 16), 20);

    // An empty slice argument marshals into an empty VM heap array.
    let (status, written, response) = call(
        runtime,
        OPCODE_VM_INVOKE,
        &vm_invoke_payload(vm, 1, 1000, 256, 1, &[slice_record(VALUE_I64_TAG, &[])]),
        32 + 256,
    );
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 88);
    assert_eq!(read_u16(&response, HEADER_BYTES + VALUE_HEADER_BYTES), VALUE_I64_TAG);
    assert_eq!(read_u64(&response, HEADER_BYTES + VALUE_HEADER_BYTES + 16), 0);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn empty_array_result_uses_the_canonical_element_tag() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn empty() { return [] }");
    let vm = create_vm(runtime, program);

    let (status, written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 256, 0, &[]), 32 + 256);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    // Envelope: Sequence header (16) + 24-byte empty-slice record + empty
    // stdout (16) = 56 payload bytes; 88 written.
    assert_eq!(written, 88);
    let slice = HEADER_BYTES + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, slice), VALUE_SLICE);
    assert_eq!(read_u64(&response, slice + 8), u64::from(VALUE_U8_TAG));
    assert_eq!(read_u32(&response, slice + 4), 8);
    assert_eq!(read_u64(&response, slice + 16), 0);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn slice_results_obey_the_declared_result_bound() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn make() { return [1, 2, 3] }");
    let vm = create_vm(runtime, program);

    // The 64-byte slice record cannot fit the 16-byte bound: bounded VM_TRAP
    // response, not BUFFER_TOO_SMALL and not a partially encoded value.
    let (status, written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 16, 0, &[]), 32 + 16);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_VM_TRAP);
    assert_eq!(written, 48);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn echo_preserves_slice_records_byte_for_byte() {
    let runtime = create_runtime();

    let slice = slice_record(VALUE_I64_TAG, &i64_elements(&[7i64, -1, 0]));
    for payload in [
        slice.clone(),
        concat_records(&[slice, u32_record(42)]),
        slice_record(VALUE_F64_TAG, &f64_elements(&[1.5f64])),
    ] {
        let (status, written, response) = call(runtime, OPCODE_ECHO, &payload, 512);
        assert_eq!(status, TYNRA_STATUS_OK);
        assert_eq!(written as usize, HEADER_BYTES + payload.len());
        assert_eq!(&response[HEADER_BYTES..written as usize], payload.as_slice());
    }

    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn malformed_slice_arguments_are_rejected_with_written_zero() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn second(items) { return items[1] }");
    let vm = create_vm(runtime, program);

    // All of these are wire-malformed slice records: rejected by the request
    // decoder before dispatch, so no response is produced and 0 bytes are
    // written.
    let malformed = [
        // Unknown element tag in the auxiliary field.
        slice_record(0x00ff, &i64_elements(&[1i64])),
        // Count of two with only one element present.
        slice_record_with_count(VALUE_I64_TAG, 2, &i64_elements(&[1i64])),
        // Count of one with two elements present.
        slice_record_with_count(VALUE_I64_TAG, 1, &i64_elements(&[1i64, 2])),
        // Bool element out of range.
        slice_record(VALUE_BOOL_TAG, &[2]),
        // Nonzero padding after the slice value bytes: three U8 elements end
        // at value offset 11, so the record carries five padding bytes.
        {
            let mut padded = slice_record(VALUE_U8_TAG, &[1, 2, 3]);
            let last = padded.len() - 1;
            padded[last] = 1;
            padded
        },
    ];

    for payload in malformed {
        let (status, written, _) =
            call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 256, 1, &[payload]), 32 + 256);
        assert_eq!(status, TYNRA_STATUS_INVALID_FRAME);
        assert_eq!(written, 0);
    }

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn handle_elements_and_non_scalar_arrays_report_invalid_argument() {
    let runtime = create_runtime();
    let program = load_program(
        runtime,
        "fn second(items) { return items[1] } fn mixed() { return [1, 2.5] } fn texts() { return [\"a\", \"b\"] } fn nested() { return [[1], [2]] }",
    );
    let vm = create_vm(runtime, program);

    // Handle slice elements are wire-valid but are VM-local references, not
    // marshalled values: the response reports INVALID_ARGUMENT after the
    // boundary produced a response frame.
    let (status, written, response) = call(
        runtime,
        OPCODE_VM_INVOKE,
        &vm_invoke_payload(
            vm,
            0,
            1000,
            256,
            1,
            &[slice_record(
                VALUE_HANDLE_TAG,
                &handle_elements(&[0x1234_5678_9abc_def0u64]),
            )],
        ),
        32 + 256,
    );
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_INVALID_ARGUMENT);
    assert_eq!(written, 48);

    // Results: mixed scalar tags, strings, and nested arrays all stay
    // unmarshalled and report INVALID_ARGUMENT after execution.
    for (export_id, label) in [(1u32, "mixed"), (2, "texts"), (3, "nested")] {
        let (status, written, response) =
            call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, export_id, 1000, 256, 0, &[]), 32 + 256);
        assert_eq!(status, TYNRA_STATUS_OK, "{label}");
        assert_eq!(read_u32(&response, 16), TYNRA_STATUS_INVALID_ARGUMENT, "{label}");
        assert_eq!(written, 48, "{label}");
    }

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn fp32_arrays_round_trip_with_exact_element_bits() {
    let runtime = create_runtime();
    let program =
        load_program(runtime, "fn make() { return [fp32(1.5), fp32(2.5)] } fn widen(items) { return items[0] }");
    let vm = create_vm(runtime, program);

    // Result direction: one F32-tagged slice record inside the envelope. The
    // emitted bits are the exact f32 encodings, so the encode side's f64 ->
    // f32 narrowing loses no precision for f32-representable values, and the
    // record is byte-deterministic.
    let (status, written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 256, 0, &[]), 32 + 256);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    let record = HEADER_BYTES + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, record), VALUE_SLICE);
    assert_eq!(read_u64(&response, record + 8), u64::from(VALUE_F32_TAG));
    assert_eq!(read_u64(&response, record + 16), 2);
    let first = f32::from_bits(read_u32(&response, record + VALUE_HEADER_BYTES + 8));
    let second = f32::from_bits(read_u32(&response, record + VALUE_HEADER_BYTES + 12));
    assert_eq!(first, 1.5f32);
    assert_eq!(second, 2.5f32);
    // Envelope: Sequence header (16) + slice record (16 + 8 + 2 * 4 = 32)
    // + empty stdout (16) = 64 payload bytes; 96 written.
    assert_eq!(written as usize, record + VALUE_HEADER_BYTES + 8 + 8 + VALUE_HEADER_BYTES);

    // Argument direction: an F32 slice decodes into a VM-local heap array and
    // the selected element returns as one F32 scalar record with its exact
    // bits inside the envelope, closing the decode roundtrip.
    let (status, written, response) = call(
        runtime,
        OPCODE_VM_INVOKE,
        &vm_invoke_payload(
            vm,
            1,
            1000,
            256,
            1,
            &[slice_record_with_count(VALUE_F32_TAG, 1, &f32_elements(&[3.25f32]))],
        ),
        32 + 256,
    );
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    let scalar = HEADER_BYTES + VALUE_HEADER_BYTES;
    assert_eq!(read_u16(&response, scalar), VALUE_F32_TAG);
    assert_eq!(read_u32(&response, scalar + 4), 4);
    assert_eq!(f32::from_bits(read_u32(&response, scalar + VALUE_HEADER_BYTES)), 3.25f32);
    // Envelope: Sequence header (16) + 24-byte scalar record + empty stdout
    // (16); 88 written bytes total.
    assert_eq!(written as usize, scalar + 24 + VALUE_HEADER_BYTES);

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

fn slice_record(element_tag: u16, elements: &[u8]) -> Vec<u8> {
    slice_record_with_count(element_tag, (elements.len() / 8) as u64, elements)
}

fn slice_record_with_count(element_tag: u16, count: u64, elements: &[u8]) -> Vec<u8> {
    let mut payload = count.to_le_bytes().to_vec();
    payload.extend_from_slice(elements);
    record(VALUE_SLICE, u64::from(element_tag), &payload)
}

fn i64_elements(values: &[i64]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn f64_elements(values: &[f64]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_bits().to_le_bytes()).collect()
}

fn f32_elements(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_bits().to_le_bytes()).collect()
}

fn handle_elements(values: &[u64]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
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
