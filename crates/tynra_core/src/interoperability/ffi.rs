use std::ffi::CString;
use std::os::raw::c_char;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

pub mod v2;

use serde_json::{Value as JsonValue, json};

use crate::language::bytecode::artifact::MAX_ARTIFACT_BYTES;
use crate::{
    JitProgram,
    Result,
    RuntimeValue,
    TynraError,
    TynraHeapStats,
    TynraMemory,
    VerifiedProgram,
    compile_file_verified,
    compile_source_verified,
    lex_source,
    run_verified_program_report,
};

/// The C ABI version for the Tynra-prefixed JSON entry points.
pub const TYNRA_ABI_VERSION: u32 = 2;

/// Maximum UTF-8 source text accepted by the C ABI, excluding the trailing NUL.
pub(crate) const MAX_FFI_SOURCE_BYTES: usize = 1024 * 1024;
/// Maximum path text accepted by the C ABI, excluding the trailing NUL.
pub(crate) const MAX_FFI_PATH_BYTES: usize = 32 * 1024;
/// Maximum execution-mode text accepted by the C ABI, excluding the trailing NUL.
const MAX_FFI_MODE_BYTES: usize = 16;
/// Maximum JSON input-queue text accepted by the C ABI, excluding the trailing NUL.
const MAX_FFI_INPUTS_BYTES: usize = 8 * 1024 * 1024;

#[unsafe(no_mangle)]
/// Return the declared stable `Tynra` C ABI version.
pub extern "C" fn tynra_abi_version() -> u32 {
    TYNRA_ABI_VERSION
}

/// # Safety
///
/// `value` must be null or a pointer returned by a `Tynra` C-ABI function
/// that has not already been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tynra_free_string(value: *mut c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if value.is_null() {
            return;
        }
        unsafe {
            drop(CString::from_raw(value));
        }
    }));
}

/// # Safety
///
/// `source` must be non-null and point to a valid NUL-terminated UTF-8 C
/// string for the duration of the call and must be no larger than 1 MiB.
/// A null pointer or oversized string returns a compile error response.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tynra_lex_source_json(source: *const c_char) -> *mut c_char {
    respond(|| {
        let source = read_string_limited(source, "source", MAX_FFI_SOURCE_BYTES)?;
        Ok(json!({"tokens": lex_source(&source)?}))
    })
}

/// # Safety
///
/// `source` must be non-null and point to a valid NUL-terminated UTF-8 C
/// string for the duration of the call and must be no larger than 1 MiB.
/// A null pointer or oversized string returns a compile error response.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tynra_compile_source_json(source: *const c_char) -> *mut c_char {
    respond(|| {
        let source = read_string_limited(source, "source", MAX_FFI_SOURCE_BYTES)?;
        program_payload(compile_source_verified(&source)?)
    })
}

/// # Safety
///
/// `path` must be non-null and point to a valid NUL-terminated UTF-8 C string
/// for the duration of the call and must be no larger than 32 KiB. A null
/// pointer or oversized string returns a compile error response.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tynra_compile_file_json(path: *const c_char) -> *mut c_char {
    respond(|| {
        let path = read_string_limited(path, "path", MAX_FFI_PATH_BYTES)?;
        program_payload(compile_file_verified(Path::new(&path))?)
    })
}

/// # Safety
///
/// `source` and `mode` must be non-null and point to valid NUL-terminated
/// UTF-8 C strings for the duration of the call. `source` is limited to 1 MiB
/// and `mode` to 16 bytes. `inputs_json` is nullable; null means an empty input
/// queue. A non-null `inputs_json` is limited to 8 MiB.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tynra_run_source_json(
    source: *const c_char,
    mode: *const c_char,
    inputs_json: *const c_char,
) -> *mut c_char {
    respond(|| {
        let source = read_string_limited(source, "source", MAX_FFI_SOURCE_BYTES)?;
        let mode = read_string_limited(mode, "mode", MAX_FFI_MODE_BYTES)?;
        let inputs = read_inputs(inputs_json)?;
        let program = compile_source_verified(&source)?;
        run_compiled_program(program, &mode, inputs)
    })
}

/// # Safety
///
/// `path` and `mode` must be non-null and point to valid NUL-terminated UTF-8
/// C strings for the duration of the call. `path` is limited to 32 KiB and
/// `mode` to 16 bytes. `inputs_json` is nullable; null means an empty input
/// queue. A non-null `inputs_json` is limited to 8 MiB.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tynra_run_file_json(
    path: *const c_char,
    mode: *const c_char,
    inputs_json: *const c_char,
) -> *mut c_char {
    respond(|| {
        let path = read_string_limited(path, "path", MAX_FFI_PATH_BYTES)?;
        let mode = read_string_limited(mode, "mode", MAX_FFI_MODE_BYTES)?;
        let inputs = read_inputs(inputs_json)?;
        let program = compile_file_verified(Path::new(&path))?;
        run_compiled_program(program, &mode, inputs)
    })
}

/// # Safety
///
/// `artifact_json` and `mode` must be non-null and point to valid NUL-terminated
/// UTF-8 C strings for the duration of the call. `mode` is limited to 16 bytes.
/// `inputs_json` is nullable; null means an empty input queue. A non-null
/// `inputs_json` is limited to 8 MiB.
/// `artifact_json` must not exceed the documented artifact byte limit.
/// `mode` is limited to 16 bytes and `inputs_json` to 8 MiB.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tynra_run_artifact_json(
    artifact_json: *const c_char,
    mode: *const c_char,
    inputs_json: *const c_char,
) -> *mut c_char {
    respond(|| {
        let artifact_json = read_string_limited(artifact_json, "artifact", MAX_ARTIFACT_BYTES)?;
        let mode = read_string_limited(mode, "mode", MAX_FFI_MODE_BYTES)?;
        let inputs = read_inputs(inputs_json)?;
        let artifact = serde_json::from_str(&artifact_json)
            .map_err(|error| TynraError::compile(format!("artifact must be valid JSON: {error}")))?;
        let program = VerifiedProgram::from_artifact(artifact)?;
        run_compiled_program(program, &mode, inputs)
    })
}

/// # Safety
///
/// `artifact_json` must be non-null and point to a valid NUL-terminated UTF-8
/// C string for the duration of the call. A null pointer returns a compile
/// error response. It must not exceed the documented artifact byte limit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tynra_jit_listing_json(artifact_json: *const c_char) -> *mut c_char {
    respond(|| {
        let artifact_json = read_string_limited(artifact_json, "artifact", MAX_ARTIFACT_BYTES)?;
        let artifact = serde_json::from_str(&artifact_json)
            .map_err(|error| TynraError::compile(format!("artifact must be valid JSON: {error}")))?;
        let program = VerifiedProgram::from_artifact(artifact)?;
        Ok(json!({"listing": JitProgram::compile_verified(&program)?.listing()}))
    })
}

fn respond(callback: impl FnOnce() -> Result<JsonValue>) -> *mut c_char {
    match catch_unwind(AssertUnwindSafe(|| response_cstring(callback))) {
        Ok(response) => response.into_raw(),
        Err(_) => fallback_response().into_raw(),
    }
}

fn response_cstring(callback: impl FnOnce() -> Result<JsonValue>) -> CString {
    let payload = match catch_unwind(AssertUnwindSafe(callback)) {
        Ok(Ok(value)) => json!({"ok": true, "value": value}),
        Ok(Err(error)) => error_payload(&error),
        Err(_) => {
            json!({
                "ok": false,
                "kind": "panic",
                "error": "Tynra panicked across the FFI boundary"
            })
        }
    };
    match serde_json::to_string(&payload) {
        Ok(text) => cstring_or_fallback(text),
        Err(_) => fallback_response(),
    }
}

fn error_payload(error: &TynraError) -> JsonValue {
    let kind = match error {
        TynraError::Compile(_) => "compile",
        TynraError::Runtime(_) => "runtime",
    };
    json!({"ok": false, "kind": kind, "error": error.to_string()})
}

fn cstring_or_fallback(text: String) -> CString {
    CString::new(text).unwrap_or_else(|_| fallback_response())
}

fn fallback_response() -> CString {
    const FALLBACK: &[u8] = b"{\"ok\":false,\"kind\":\"panic\",\"error\":\"response serialization failed\"}\0";
    // The byte string above is static valid JSON followed by exactly one NUL.
    unsafe { CString::from_vec_with_nul_unchecked(FALLBACK.to_vec()) }
}

fn read_json(value: *const c_char, name: &str) -> Result<JsonValue> {
    let text = read_string_limited(value, name, MAX_FFI_INPUTS_BYTES)?;
    serde_json::from_str(&text).map_err(|error| TynraError::compile(format!("{name} must be valid JSON: {error}")))
}

fn read_string_limited(value: *const c_char, name: &str, max_bytes: usize) -> Result<String> {
    if value.is_null() {
        return Err(TynraError::compile(format!("{name} pointer was null")));
    }
    for len in 0..=max_bytes {
        let byte = unsafe { *value.add(len) };
        if byte == 0 {
            let bytes = unsafe { std::slice::from_raw_parts(value.cast::<u8>(), len) };
            return std::str::from_utf8(bytes)
                .map(ToOwned::to_owned)
                .map_err(|error| TynraError::compile(format!("{name} must be UTF-8: {error}")));
        }
    }
    Err(TynraError::compile(format!("{name} exceeds byte limit {max_bytes}")))
}

fn read_inputs(value: *const c_char) -> Result<Vec<String>> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let data = read_json(value, "inputs")?;
    serde_json::from_value(data)
        .map_err(|error| TynraError::runtime(format!("inputs must be a JSON string list: {error}")))
}

fn program_payload(program: VerifiedProgram) -> Result<JsonValue> {
    // The frozen v1 response cannot represent declaration decorators. Refuse
    // lossy export; the Rust artifact APIs preserve the complete metadata.
    if program
        .program()
        .functions()
        .iter()
        .any(|function| !function.decorators().is_empty())
    {
        return Err(TynraError::compile(
            "Decorator metadata requires the Rust artifact API; the JSON C compile response cannot represent it",
        ));
    }
    let mut artifact = program.program().to_artifact();
    if let Some(functions) = artifact.get_mut("functions").and_then(JsonValue::as_array_mut) {
        for function in functions {
            if let Some(function) = function.as_object_mut() {
                function.remove("decorators");
            }
        }
    }
    Ok(json!({
        "artifact": artifact,
        "fingerprint": program.fingerprint(),
    }))
}

fn run_compiled_program(program: VerifiedProgram, mode: &str, inputs: Vec<String>) -> Result<JsonValue> {
    let mut stdout = Vec::new();
    let report = run_verified_program_report(&program, mode, &mut stdout, inputs)?;
    run_payload(stdout, report.memory, report.heap_before_shutdown, report.heap_after_shutdown)
}

fn run_payload(
    stdout: Vec<u8>,
    memory: TynraMemory,
    heap_before_shutdown: TynraHeapStats,
    heap_after_shutdown: TynraHeapStats,
) -> Result<JsonValue> {
    let stdout =
        String::from_utf8(stdout).map_err(|error| TynraError::runtime(format!("stdout was not UTF-8: {error}")))?;
    Ok(json!({
        "stdout": stdout,
        "memory": memory_to_json(&memory),
        "heap_before_shutdown": heap_stats_to_json(heap_before_shutdown),
        "heap_after_shutdown": heap_stats_to_json(heap_after_shutdown),
    }))
}

fn memory_to_json(memory: &TynraMemory) -> Vec<JsonValue> {
    memory.snapshot().iter().map(value_to_json).collect()
}

fn value_to_json(value: &RuntimeValue) -> JsonValue {
    match value {
        RuntimeValue::I8(v) => json!({"type": "i8",  "value": v}),
        RuntimeValue::I16(v) => json!({"type": "i16", "value": v}),
        RuntimeValue::I32(v) => json!({"type": "i32", "value": v}),
        RuntimeValue::I64(v) => json!({"type": "i64", "value": v}),
        RuntimeValue::U8(v) => json!({"type": "u8",  "value": v}),
        RuntimeValue::U16(v) => json!({"type": "u16", "value": v}),
        RuntimeValue::U32(v) => json!({"type": "u32", "value": v}),
        RuntimeValue::U64(v) => json!({"type": "u64", "value": v}),
        RuntimeValue::Float { kind, bits } => json!({"type": kind.name(), "value": bits}),
        RuntimeValue::Bool(b) => json!({"type": "bool", "value": b}),
        RuntimeValue::Unit => json!({"type": "unit"}),
        RuntimeValue::Null => json!({"type": "null"}),
        RuntimeValue::Function(id) => json!({"type": "function", "id": id}),
        RuntimeValue::Reference(p) => json!({"type": "reference", "address": p.address}),
        RuntimeValue::Phantom => json!({"type": "phantom"}),
        RuntimeValue::Zst(k) => json!({"type": "zst", "marker": k.name()}),
        RuntimeValue::Unsafe => json!({"type": "unsafe"}),
        RuntimeValue::Heap(r) => {
            json!({
                "type": "heap",
                "address": r.address,
                "generation": r.generation,
            })
        }
        RuntimeValue::Pointer(p) => {
            json!({
                "type": "pointer",
                "address": p.address,
                "kind": p.kind.as_str(),
                "index": p.index,
                "field": p.field,
                "generation": p.generation,
                "cast": p.cast.as_str(),
            })
        }
    }
}

fn heap_stats_to_json(stats: TynraHeapStats) -> JsonValue {
    json!({
        "live_objects": stats.live_objects,
        "live_bytes": stats.live_bytes,
        "peak_objects": stats.peak_objects,
        "peak_bytes": stats.peak_bytes,
        "total_allocations": stats.total_allocations,
        "total_frees": stats.total_frees,
        "shutdown_frees": stats.shutdown_frees,
    })
}
