use super::status::{
    TYNRA_STATUS_INTERNAL,
    TYNRA_STATUS_INVALID_ARGUMENT,
    TYNRA_STATUS_INVALID_FRAME,
    TYNRA_STATUS_OUT_OF_MEMORY,
    TynraStatus,
};
use super::wire::{
    VALUE_BOOL,
    VALUE_F32,
    VALUE_F64,
    VALUE_HANDLE,
    VALUE_HEADER_BYTES,
    VALUE_I8,
    VALUE_I16,
    VALUE_I32,
    VALUE_I64,
    VALUE_NULL,
    VALUE_SEQUENCE,
    VALUE_SLICE,
    VALUE_U8,
    VALUE_U16,
    VALUE_U32,
    VALUE_U64,
    VALUE_UNIT,
    VALUE_UTF8,
    ValueCursor,
    ValueRef,
};
use crate::{RuntimeValue, TypeKind, VmHeapValue};

/// Element tag recorded for empty marshalled arrays. The runtime carries no
/// element type for an empty array, but the wire slice format requires a
/// fixed-width element tag; U8 is the canonical choice so equivalent VM
/// results produce identical bytes.
pub(super) const EMPTY_SLICE_ELEMENT_TAG: u16 = VALUE_U8;

/// `import_heap_value` materializes a decoded slice or string as a VM-local
/// heap array or heap string. It must be called with the owning VM because
/// heap references never cross the boundary as values (see
/// docs/abi/v2-binary-spec.md section 6).
pub(super) fn decode_arguments(
    bytes: &[u8],
    argument_count: u64,
    mut import_heap_value: impl FnMut(VmHeapValue) -> Result<RuntimeValue, TynraStatus>,
) -> Result<Vec<RuntimeValue>, TynraStatus> {
    let expected_count = usize::try_from(argument_count).map_err(|_| TYNRA_STATUS_INVALID_FRAME)?;
    let mut values = Vec::new();
    values
        .try_reserve_exact(expected_count)
        .map_err(|_| TYNRA_STATUS_OUT_OF_MEMORY)?;
    let mut cursor = ValueCursor::new(bytes);
    while let Some(value) = cursor.next_value()? {
        values.push(decode_value(value, &mut import_heap_value)?);
    }
    if values.len() != expected_count {
        return Err(TYNRA_STATUS_INVALID_FRAME);
    }
    Ok(values)
}

pub(super) fn encode_result(value: &RuntimeValue) -> Result<Vec<u8>, TynraStatus> {
    let (tag, payload, payload_length) = scalar_record(value).ok_or(TYNRA_STATUS_INVALID_ARGUMENT)?;
    encode_record(tag, 0, &payload[..payload_length])
}

/// Encodes a uniform scalar array as one canonical Slice record (tag 16).
/// The spec's slice carries a single fixed-width element tag, so arrays with
/// mixed scalar types or any non-scalar element are rejected explicitly.
pub(super) fn encode_slice_result(elements: &[RuntimeValue]) -> Result<Vec<u8>, TynraStatus> {
    let first_tag = match elements.first() {
        Some(element) => scalar_record(element).ok_or(TYNRA_STATUS_INVALID_ARGUMENT)?.0,
        None => EMPTY_SLICE_ELEMENT_TAG,
    };
    let element_width = slice_element_width(first_tag).ok_or(TYNRA_STATUS_INVALID_ARGUMENT)?;
    let element_count = elements.len();
    let data_length = element_count
        .checked_mul(element_width)
        .ok_or(TYNRA_STATUS_INVALID_FRAME)?;
    let mut payload = Vec::new();
    payload
        .try_reserve_exact(8 + data_length)
        .map_err(|_| TYNRA_STATUS_OUT_OF_MEMORY)?;
    payload.extend_from_slice(&(element_count as u64).to_le_bytes());
    for element in elements {
        let (tag, bytes, width) = scalar_record(element).ok_or(TYNRA_STATUS_INVALID_ARGUMENT)?;
        if tag != first_tag || width != element_width {
            return Err(TYNRA_STATUS_INVALID_ARGUMENT);
        }
        payload.extend_from_slice(&bytes[..width]);
    }
    encode_record(VALUE_SLICE, u64::from(first_tag), &payload)
}

/// Encodes heap text as one canonical UTF-8 record (tag 13): shortest-form
/// valid UTF-8 with no terminator. The empty string is the zero-length
/// payload form, so identical VM results produce identical bytes.
pub(super) fn encode_utf8_result(text: &str) -> Result<Vec<u8>, TynraStatus> {
    encode_record(VALUE_UTF8, 0, text.as_bytes())
}

/// Encodes the minor-2 `VM_INVOKE` success payload: exactly one Sequence
/// record (tag 17) whose auxiliary field is the record count, containing the
/// invocation result record if the function returned one, followed by one
/// UTF-8 record of the function's stdout. Nothing printed is the canonical
/// zero-length UTF-8 payload form, so equivalent invocations produce
/// identical bytes. The encoded envelope is the response payload measured
/// against `max_result_bytes`; a captured-trap stdout is never encoded here
/// because trap responses carry only the status detail.
///
/// Stdout bytes come from the runtime's `String`-based printer, so non-UTF-8
/// captures would violate a runtime invariant and report `INTERNAL` rather
/// than emit a wire-invalid record.
pub(super) fn encode_invocation_envelope(result: Vec<u8>, stdout: &[u8]) -> Result<Vec<u8>, TynraStatus> {
    let stdout = core::str::from_utf8(stdout).map_err(|_| TYNRA_STATUS_INTERNAL)?;
    let stdout_record = encode_utf8_result(stdout)?;
    let count = u64::from(!result.is_empty()) + 1;
    let mut payload = result;
    payload
        .try_reserve_exact(stdout_record.len())
        .map_err(|_| TYNRA_STATUS_OUT_OF_MEMORY)?;
    payload.extend_from_slice(&stdout_record);
    encode_record(VALUE_SEQUENCE, count, &payload)
}

/// The wire tag, zero-padded LE payload, and payload width of one scalar
/// value, or `None` for values that do not marshal as scalars.
fn scalar_record(value: &RuntimeValue) -> Option<(u16, [u8; 8], usize)> {
    Some(match value {
        RuntimeValue::Null => (VALUE_NULL, [0; 8], 0),
        RuntimeValue::Unit => (VALUE_UNIT, [0; 8], 0),
        RuntimeValue::Bool(value) => (VALUE_BOOL, [u8::from(*value), 0, 0, 0, 0, 0, 0, 0], 1),
        RuntimeValue::I8(value) => (VALUE_I8, widen(value.to_le_bytes()), 1),
        RuntimeValue::I16(value) => (VALUE_I16, widen(value.to_le_bytes()), 2),
        RuntimeValue::I32(value) => (VALUE_I32, widen(value.to_le_bytes()), 4),
        RuntimeValue::I64(value) => (VALUE_I64, value.to_le_bytes(), 8),
        RuntimeValue::U8(value) => (VALUE_U8, widen(value.to_le_bytes()), 1),
        RuntimeValue::U16(value) => (VALUE_U16, widen(value.to_le_bytes()), 2),
        RuntimeValue::U32(value) => (VALUE_U32, widen(value.to_le_bytes()), 4),
        RuntimeValue::U64(value) => (VALUE_U64, value.to_le_bytes(), 8),
        RuntimeValue::Float {
            kind: TypeKind::Fp32,
            bits,
        } => (VALUE_F32, widen((*bits as f32).to_bits().to_le_bytes()), 4),
        RuntimeValue::Float {
            kind: TypeKind::Fp64,
            bits,
        } => (VALUE_F64, bits.to_bits().to_le_bytes(), 8),
        _ => return None,
    })
}

fn encode_record(tag: u16, auxiliary: u64, payload: &[u8]) -> Result<Vec<u8>, TynraStatus> {
    let payload_length = payload.len();
    let record_length = align_to_8(VALUE_HEADER_BYTES + payload_length).ok_or(TYNRA_STATUS_INVALID_FRAME)?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(record_length)
        .map_err(|_| TYNRA_STATUS_OUT_OF_MEMORY)?;
    output.resize(record_length, 0);
    output[0..2].copy_from_slice(&tag.to_le_bytes());
    output[4..8].copy_from_slice(&(payload_length as u32).to_le_bytes());
    output[8..16].copy_from_slice(&auxiliary.to_le_bytes());
    output[VALUE_HEADER_BYTES..VALUE_HEADER_BYTES + payload_length].copy_from_slice(payload);
    Ok(output)
}

fn decode_value(
    value: ValueRef<'_>,
    import_heap_value: &mut impl FnMut(VmHeapValue) -> Result<RuntimeValue, TynraStatus>,
) -> Result<RuntimeValue, TynraStatus> {
    match value.tag() {
        VALUE_SLICE => {
            let (element_tag, payload) = value.as_slice()?;
            let elements = decode_slice_elements(element_tag, payload)?;
            import_heap_value(VmHeapValue::Array(elements))
        }
        VALUE_UTF8 => {
            let text = owned_utf8(value.as_utf8()?)?;
            import_heap_value(VmHeapValue::String(text))
        }
        _ => decode_scalar(value),
    }
}

/// Copies boundary-validated text into an owned allocation, reporting
/// capacity exhaustion as a status instead of panicking.
fn owned_utf8(text: &str) -> Result<String, TynraStatus> {
    let mut owned = String::new();
    owned
        .try_reserve_exact(text.len())
        .map_err(|_| TYNRA_STATUS_OUT_OF_MEMORY)?;
    owned.push_str(text);
    Ok(owned)
}

/// Builds one host-side snapshot of a validated slice record. Handle elements
/// stay rejected here: they are VM-local references, not marshalled values.
fn decode_slice_elements(element_tag: u16, payload: &[u8]) -> Result<Vec<RuntimeValue>, TynraStatus> {
    let width = slice_element_width(element_tag).ok_or(TYNRA_STATUS_INVALID_ARGUMENT)?;
    if payload.len() < 8 {
        return Err(TYNRA_STATUS_INVALID_FRAME);
    }
    let count = usize::try_from(read_u64(payload, 0)).map_err(|_| TYNRA_STATUS_INVALID_FRAME)?;
    if count.checked_mul(width) != Some(payload.len() - 8) {
        return Err(TYNRA_STATUS_INVALID_FRAME);
    }
    let mut elements = Vec::new();
    elements
        .try_reserve_exact(count)
        .map_err(|_| TYNRA_STATUS_OUT_OF_MEMORY)?;
    for index in 0..count {
        let start = 8 + index * width;
        elements.push(slice_element(element_tag, &payload[start..start + width])?);
    }
    Ok(elements)
}

fn slice_element_width(tag: u16) -> Option<usize> {
    match tag {
        VALUE_BOOL | VALUE_U8 | VALUE_I8 => Some(1),
        VALUE_U16 | VALUE_I16 => Some(2),
        VALUE_U32 | VALUE_I32 | VALUE_F32 => Some(4),
        VALUE_U64 | VALUE_I64 | VALUE_F64 | VALUE_HANDLE => Some(8),
        _ => None,
    }
}

fn slice_element(tag: u16, bytes: &[u8]) -> Result<RuntimeValue, TynraStatus> {
    Ok(match tag {
        VALUE_BOOL => RuntimeValue::Bool(bytes[0] != 0),
        VALUE_I8 => RuntimeValue::I8(i8::from_le_bytes(read_array(bytes)?)),
        VALUE_I16 => RuntimeValue::I16(i16::from_le_bytes(read_array(bytes)?)),
        VALUE_I32 => RuntimeValue::I32(i32::from_le_bytes(read_array(bytes)?)),
        VALUE_I64 => RuntimeValue::I64(i64::from_le_bytes(read_array(bytes)?)),
        VALUE_U8 => RuntimeValue::U8(u8::from_le_bytes(read_array(bytes)?)),
        VALUE_U16 => RuntimeValue::U16(u16::from_le_bytes(read_array(bytes)?)),
        VALUE_U32 => RuntimeValue::U32(u32::from_le_bytes(read_array(bytes)?)),
        VALUE_U64 => RuntimeValue::U64(u64::from_le_bytes(read_array(bytes)?)),
        VALUE_F32 => {
            RuntimeValue::Float {
                kind: TypeKind::Fp32,
                bits: f64::from(f32::from_bits(u32::from_le_bytes(read_array(bytes)?))),
            }
        }
        VALUE_F64 => {
            RuntimeValue::Float {
                kind: TypeKind::Fp64,
                bits: f64::from_bits(u64::from_le_bytes(read_array(bytes)?)),
            }
        }
        VALUE_HANDLE => return Err(TYNRA_STATUS_INVALID_ARGUMENT),
        _ => return Err(TYNRA_STATUS_INVALID_FRAME),
    })
}

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
        bytes[offset + 4],
        bytes[offset + 5],
        bytes[offset + 6],
        bytes[offset + 7],
    ])
}

fn decode_scalar(value: ValueRef<'_>) -> Result<RuntimeValue, TynraStatus> {
    let payload = value.payload();
    Ok(match value.tag() {
        VALUE_NULL => RuntimeValue::Null,
        VALUE_UNIT => RuntimeValue::Unit,
        VALUE_BOOL => RuntimeValue::Bool(payload[0] != 0),
        VALUE_I8 => RuntimeValue::I8(i8::from_le_bytes(read_array(payload)?)),
        VALUE_I16 => RuntimeValue::I16(i16::from_le_bytes(read_array(payload)?)),
        VALUE_I32 => RuntimeValue::I32(i32::from_le_bytes(read_array(payload)?)),
        VALUE_I64 => RuntimeValue::I64(i64::from_le_bytes(read_array(payload)?)),
        VALUE_U8 => RuntimeValue::U8(u8::from_le_bytes(read_array(payload)?)),
        VALUE_U16 => RuntimeValue::U16(u16::from_le_bytes(read_array(payload)?)),
        VALUE_U32 => RuntimeValue::U32(u32::from_le_bytes(read_array(payload)?)),
        VALUE_U64 => RuntimeValue::U64(u64::from_le_bytes(read_array(payload)?)),
        VALUE_F32 => {
            RuntimeValue::Float {
                kind: TypeKind::Fp32,
                bits: f64::from(f32::from_bits(u32::from_le_bytes(read_array(payload)?))),
            }
        }
        VALUE_F64 => {
            RuntimeValue::Float {
                kind: TypeKind::Fp64,
                bits: f64::from_bits(u64::from_le_bytes(read_array(payload)?)),
            }
        }
        _ => return Err(TYNRA_STATUS_INVALID_ARGUMENT),
    })
}

fn read_array<const N: usize>(bytes: &[u8]) -> Result<[u8; N], TynraStatus> {
    bytes.try_into().map_err(|_| TYNRA_STATUS_INVALID_FRAME)
}

fn widen<const N: usize>(bytes: [u8; N]) -> [u8; 8] {
    let mut widened = [0; 8];
    widened[..N].copy_from_slice(&bytes);
    widened
}

fn align_to_8(value: usize) -> Option<usize> {
    value.checked_add(7).map(|value| value & !7)
}
