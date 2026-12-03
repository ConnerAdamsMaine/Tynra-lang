//! VM_INVOKE stdout envelope (schema minor 2) across the v2 binary C ABI.
//!
//! A successful VM_INVOKE response payload is exactly one Sequence record
//! (tag 17) whose auxiliary field is the record count: the invocation result
//! record if the function returned one, followed by one UTF-8 record of the
//! function's stdout. Nothing printed is the canonical zero-length UTF-8
//! payload form. The encoded envelope is the response payload measured
//! against `max_result_bytes`, so stdout shares the existing result budget
//! and overflow reports the bounded `VM_TRAP` response. Stdout printed
//! before a trap is not returned: error responses keep the 16-byte status
//! detail only.

use tynra::v2::*;

const MAX_VM_HEAP_BYTES: u64 = 4 * 1024 * 1024;
const MAX_VM_HEAP_OBJECTS: u32 = 1_000_000;
const MAX_VM_CALL_DEPTH: u32 = 16;

#[test]
fn no_output_with_a_scalar_result_is_a_two_record_envelope() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn seven() { return 7 }");
    let vm = create_vm(runtime, program);

    let (status, written, response) = call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 56, 0, &[]), 88);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 88);
    // Golden bytes: Sequence record (count 2) wrapping the I64 result and the
    // canonical zero-length stdout record.
    let mut expected = frame_header(56);
    expected.extend_from_slice(&record(
        17,
        2,
        &concat_records(&[record(9, 0, &7i64.to_le_bytes()), record(13, 0, &[])]),
    ));
    assert_eq!(&response[..written as usize], &expected[..]);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn output_with_an_implicit_default_result_is_a_two_record_envelope() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn shout() { print(\"hey\") }");
    let vm = create_vm(runtime, program);

    let (status, written, response) = call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 64, 0, &[]), 96);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 96);
    // A missing return materializes the compiler's scalar default (I64 0),
    // so every successful invocation today encodes exactly one result record
    // and the envelope count is 2. Decoders stay keyed on the count field: a
    // zero-result envelope would be count 1 with the stdout record alone.
    // Envelope: Sequence (16) + I64 (24) + UTF-8 "hey\n" (24) = 64 payload
    // bytes.
    let mut expected = frame_header(64);
    expected.extend_from_slice(&record(
        17,
        2,
        &concat_records(&[record(9, 0, &0i64.to_le_bytes()), record(13, 0, b"hey\n")]),
    ));
    assert_eq!(&response[..written as usize], &expected[..]);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn output_with_a_scalar_result_is_a_two_record_envelope() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn twice() { print(\"half\") return 2 * 21 }");
    let vm = create_vm(runtime, program);

    let (status, written, response) = call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 64, 0, &[]), 96);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 96);
    let mut expected = frame_header(64);
    expected.extend_from_slice(&record(
        17,
        2,
        &concat_records(&[record(9, 0, &42i64.to_le_bytes()), record(13, 0, b"half\n")]),
    ));
    assert_eq!(&response[..written as usize], &expected[..]);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn empty_stdout_record_is_the_canonical_zero_length_form() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn silent() { return 0 }");
    let vm = create_vm(runtime, program);

    let (status, written, response) = call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 56, 0, &[]), 88);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 88);
    // No output is the zero-length UTF-8 payload form, so identical silent
    // results are identical bytes.
    let mut expected = frame_header(56);
    expected.extend_from_slice(&record(
        17,
        2,
        &concat_records(&[record(9, 0, &0i64.to_le_bytes()), record(13, 0, &[])]),
    ));
    assert_eq!(&response[..written as usize], &expected[..]);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn stdout_counts_against_the_declared_result_bound() {
    let runtime = create_runtime();
    let program = load_program(runtime, "fn speak() { print(\"ab\") return 3 }");
    let vm = create_vm(runtime, program);

    // Envelope: Sequence (16) + I64 (24) + UTF-8 "ab\n" (24) = 64 payload
    // bytes. Exactly at the bound succeeds.
    let (status, written, response) = call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 64, 0, &[]), 96);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_OK);
    assert_eq!(written, 96);

    // One byte under the bound is the bounded VM_TRAP response, not
    // BUFFER_TOO_SMALL and not a partially encoded value.
    let (status, written, response) = call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000, 63, 0, &[]), 96);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_VM_TRAP);
    assert_eq!(written, 48);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn printing_past_the_declared_bound_traps_during_execution() {
    let runtime = create_runtime();
    let program = load_program(
        runtime,
        "fn spam() { let i = 0
 while i < 100000 { print \"0123456789\"
 i = i + 1 }
 return 0 }",
    );
    let vm = create_vm(runtime, program);

    // Without a bounded capture this invoke would allocate roughly one print
    // per fuel unit before the post-dispatch bound check rejected it. The
    // capture errors once the second print exceeds the 16-byte bound, so the
    // invoke takes the bounded VM_TRAP arm with the 16-byte status detail and
    // no stdout payload.
    let (status, written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 1000000, 16, 0, &[]), 64);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_VM_TRAP);
    assert_eq!(written, 48);

    release(runtime, vm);
    release(runtime, program);
    assert_eq!(tynra_v2_runtime_destroy(runtime), TYNRA_STATUS_OK);
}

#[test]
fn stdout_printed_before_a_trap_is_not_returned() {
    let runtime = create_runtime();
    // The print completes, then the return is cut off by fuel exhaustion.
    let program = load_program(runtime, "fn noisy() { print(\"lost\") return 1 }");
    let vm = create_vm(runtime, program);

    // Enough fuel to reach the print, not enough to return.
    let (status, written, response) =
        call(runtime, OPCODE_VM_INVOKE, &vm_invoke_payload(vm, 0, 3, 256, 0, &[]), 32 + 256);
    assert_eq!(status, TYNRA_STATUS_OK);
    assert_eq!(read_u32(&response, 16), TYNRA_STATUS_VM_TRAP);
    // Error responses keep the 16-byte status detail only: no envelope and
    // no pre-trap stdout.
    assert_eq!(written, 48);
    assert_eq!(&response[32..36], &[2, 0, 0, 0]);
    assert_eq!(read_u32(&response, 36), TYNRA_STATUS_VM_TRAP);
    assert_eq!(&response[40..48], &u64::MAX.to_le_bytes());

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

fn frame_header(payload_length: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; HEADER_BYTES];
    bytes[0..4].copy_from_slice(&MAGIC);
    bytes[4..6].copy_from_slice(&SCHEMA_MAJOR.to_le_bytes());
    bytes[6..8].copy_from_slice(&SCHEMA_MINOR.to_le_bytes());
    bytes[8..10].copy_from_slice(&(HEADER_BYTES as u16).to_le_bytes());
    bytes[10..12].copy_from_slice(&OPCODE_VM_INVOKE.to_le_bytes());
    bytes[12..16].copy_from_slice(&FLAG_RESPONSE.to_le_bytes());
    bytes[20..24].copy_from_slice(&(payload_length as u32).to_le_bytes());
    bytes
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
