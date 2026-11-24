use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::fs::{self, File};
use std::os::raw::c_char;
use std::panic;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use serde_json::{Value as JsonValue, json};
use tynra::{
    BytecodeVerifier,
    Instr,
    JitCache,
    JitProgram,
    Op,
    Program,
    TynraMemory,
    VM,
    VerifiedProgram,
    compile_source,
    load_artifact,
    run_program,
    run_program_report,
    run_program_with_env,
    run_source,
    write_jit_listing,
};
use tynra_test_support::expect_error_contains;

const MAX_ARTIFACT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_ARTIFACT_FUNCTIONS: usize = 4_096;
const MAX_ARTIFACT_CODE_OPS: usize = 65_536;
const MAX_ARTIFACT_STRINGS: usize = 65_536;
const MAX_ARTIFACT_SLOT_COUNT: usize = 65_536;
const MAX_VERIFIER_TOTAL_OPS: usize = 262_144;
const MAX_BUFFER_BYTES: u64 = 1024 * 1024;

unsafe extern "C" {
    fn tynra_abi_version() -> u32;
    fn tynra_free_string(value: *mut c_char);
    fn tynra_lex_source_json(source: *const c_char) -> *mut c_char;
    fn tynra_compile_source_json(source: *const c_char) -> *mut c_char;
    fn tynra_compile_file_json(path: *const c_char) -> *mut c_char;
    fn tynra_run_source_json(source: *const c_char, mode: *const c_char, inputs_json: *const c_char) -> *mut c_char;
    fn tynra_run_file_json(path: *const c_char, mode: *const c_char, inputs_json: *const c_char) -> *mut c_char;
    fn tynra_run_artifact_json(
        artifact_json: *const c_char,
        mode: *const c_char,
        inputs_json: *const c_char,
    ) -> *mut c_char;
    fn tynra_jit_listing_json(artifact_json: *const c_char) -> *mut c_char;
}

#[test]
fn ffi_abi_version_matches_declared_header_contract() {
    assert_eq!(unsafe { tynra_abi_version() }, 2);
}

#[test]
fn frozen_c_compile_responses_preserve_function_shape_and_refuse_lossy_decorator_export() {
    let source = cstring("fn identity(x) { return x }");
    // SAFETY: CString owns the NUL-terminated input until the FFI call returns.
    let response = take_ffi_json(unsafe { tynra_compile_source_json(source.as_ptr()) });
    let value = assert_ffi_ok(&response);
    assert_exact_object_keys(
        &value["artifact"]["functions"][0],
        &[
            "name",
            "generic_params",
            "generic_constraints",
            "param_count",
            "code",
            "slot_count",
            "names",
        ],
    );
    let source = cstring("import \"stdx\" as stdx\n@stdx.coprocessor(Arduino)\nfn work() { return 1 }");
    // SAFETY: CString owns the NUL-terminated input until the FFI call returns.
    let response = take_ffi_json(unsafe { tynra_compile_source_json(source.as_ptr()) });
    assert_ffi_error(response, "compile", "JSON C compile response");
}

#[test]
fn ffi_compile_returns_error_json_for_pathologically_nested_expressions() {
    // B-01 regression guard: hostile expression nesting must come back as an
    // error response instead of exhausting the host worker's stack.
    let mut source = String::from("print ");
    for _ in 0..1000 {
        source.push('(');
    }
    source.push('1');
    for _ in 0..1000 {
        source.push(')');
    }
    let source = cstring(source);
    // SAFETY: CString owns the NUL-terminated input until the FFI call returns.
    let response = take_ffi_json(unsafe { tynra_compile_source_json(source.as_ptr()) });
    assert_ffi_error(response, "compile", "Nesting depth exceeds the parser limit");
}

#[test]
fn ffi_compile_returns_error_json_for_pathologically_nested_index_expressions() {
    // B-01 round-2 regression guard: nested index expressions recurse from
    // `factor`'s postfix loop after `primary` has returned, so they must hit
    // the postfix recursion guard and come back as an error response instead
    // of exhausting the host worker's stack.
    let mut source = String::from("let a = 1\nprint ");
    for _ in 0..10000 {
        source.push_str("a[");
    }
    source.push('0');
    for _ in 0..10000 {
        source.push(']');
    }
    let source = cstring(source);
    // SAFETY: CString owns the NUL-terminated input until the FFI call returns.
    let response = take_ffi_json(unsafe { tynra_compile_source_json(source.as_ptr()) });
    assert_ffi_error(response, "compile", "Nesting depth exceeds the parser limit");
}

struct TestDir {
    _temp: tempfile::TempDir,
    path:  PathBuf,
}

impl TestDir {
    fn new(label: &str) -> Self {
        let temp = tempfile::Builder::new()
            .prefix(&format!("tynra-abi-api-{label}-"))
            .tempdir()
            .expect("create temp test dir");
        let path = temp.path().to_path_buf();
        Self { _temp: temp, path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

fn cstring(value: impl AsRef<str>) -> CString {
    CString::new(value.as_ref()).expect("test strings must not contain NUL")
}

fn take_ffi_json(ptr: *mut c_char) -> JsonValue {
    assert!(!ptr.is_null(), "FFI returned a null response pointer");
    let text = unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .expect("FFI response must be UTF-8")
        .to_owned();
    unsafe { tynra_free_string(ptr) };
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("FFI response must be valid JSON, got {text:?}: {error}"))
}

fn assert_ffi_ok(response: &JsonValue) -> JsonValue {
    assert_eq!(response.get("ok").and_then(JsonValue::as_bool), Some(true));
    response
        .get("value")
        .cloned()
        .expect("successful FFI response must include value")
}

fn assert_exact_object_keys(value: &JsonValue, expected: &[&str]) {
    let object = value.as_object().expect("ABI value must be an object");
    let mut actual: Vec<_> = object.keys().map(String::as_str).collect();
    actual.sort_unstable();
    let mut expected = expected.to_vec();
    expected.sort_unstable();
    assert_eq!(actual, expected);
}

fn assert_runtime_value_schema(value: &JsonValue) {
    let kind = value
        .get("type")
        .and_then(JsonValue::as_str)
        .expect("runtime value must have a type");
    match kind {
        "heap" => assert_exact_object_keys(value, &["type", "address", "generation"]),
        "pointer" => {
            assert_exact_object_keys(value, &["type", "address", "kind", "index", "field", "generation", "cast"])
        }
        "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64" | "fp8" | "fp16" | "fp32" | "fp64" | "bool" => {
            assert_exact_object_keys(value, &["type", "value"])
        }
        "unit" | "null" | "phantom" | "unsafe" => assert_exact_object_keys(value, &["type"]),
        "function" => assert_exact_object_keys(value, &["type", "id"]),
        "reference" => assert_exact_object_keys(value, &["type", "address"]),
        "zst" => assert_exact_object_keys(value, &["type", "marker"]),
        other => panic!("unknown frozen runtime value type: {other}"),
    }
}

fn assert_run_value_schema(value: &JsonValue) {
    assert_exact_object_keys(value, &["stdout", "memory", "heap_before_shutdown", "heap_after_shutdown"]);
    for runtime_value in value["memory"].as_array().expect("memory array") {
        assert_runtime_value_schema(runtime_value);
    }
    for field in ["heap_before_shutdown", "heap_after_shutdown"] {
        assert_exact_object_keys(
            &value[field],
            &[
                "live_objects",
                "live_bytes",
                "peak_objects",
                "peak_bytes",
                "total_allocations",
                "total_frees",
                "shutdown_frees",
            ],
        );
    }
}

#[test]
fn ffi_success_response_schemas_are_frozen() {
    let dir = TestDir::new("ffi-schema");
    let file = dir.path().join("main.to");
    fs::write(&file, "print 11").expect("write Tynra source");
    let source = cstring("let x = 7\nprint x");
    let mode = cstring("vm");
    let file_path = cstring(file.to_string_lossy());

    let lex = take_ffi_json(unsafe { tynra_lex_source_json(source.as_ptr()) });
    assert_exact_object_keys(&lex, &["ok", "value"]);
    assert_exact_object_keys(&lex["value"], &["tokens"]);

    let compiled = take_ffi_json(unsafe { tynra_compile_source_json(source.as_ptr()) });
    assert_exact_object_keys(&compiled, &["ok", "value"]);
    assert_exact_object_keys(&compiled["value"], &["artifact", "fingerprint"]);
    assert_exact_object_keys(
        &compiled["value"]["artifact"],
        &[
            "format",
            "version",
            "root_capabilities",
            "root_permissions",
            "vm",
            "code",
            "slot_count",
            "names",
            "functions",
            "strings",
            "structs",
            "fields",
            "modules",
        ],
    );

    let compiled_file = take_ffi_json(unsafe { tynra_compile_file_json(file_path.as_ptr()) });
    assert_exact_object_keys(&compiled_file, &["ok", "value"]);
    assert_exact_object_keys(&compiled_file["value"], &["artifact", "fingerprint"]);

    let run = take_ffi_json(unsafe { tynra_run_source_json(source.as_ptr(), mode.as_ptr(), std::ptr::null()) });
    assert_exact_object_keys(&run, &["ok", "value"]);
    assert_run_value_schema(&run["value"]);

    let run_file = take_ffi_json(unsafe { tynra_run_file_json(file_path.as_ptr(), mode.as_ptr(), std::ptr::null()) });
    assert_exact_object_keys(&run_file, &["ok", "value"]);
    assert_run_value_schema(&run_file["value"]);

    let artifact = cstring(compiled["value"]["artifact"].to_string());
    let run_artifact =
        take_ffi_json(unsafe { tynra_run_artifact_json(artifact.as_ptr(), mode.as_ptr(), std::ptr::null()) });
    assert_exact_object_keys(&run_artifact, &["ok", "value"]);
    assert_run_value_schema(&run_artifact["value"]);

    let listing = take_ffi_json(unsafe { tynra_jit_listing_json(artifact.as_ptr()) });
    assert_exact_object_keys(&listing, &["ok", "value"]);
    assert_exact_object_keys(&listing["value"], &["listing"]);
}

#[test]
fn committed_ffi_response_schema_is_valid_json() {
    let schema = include_str!("../tynra-response-schema.json");
    let value: JsonValue = serde_json::from_str(schema).expect("response schema must be valid JSON");
    assert_eq!(value["$schema"], "https://json-schema.org/draft/2020-12/schema");
    assert!(value["$defs"].get("success").is_some());
    assert!(value["$defs"].get("error").is_some());
}

fn assert_ffi_error(response: JsonValue, kind: &str, needle: &str) {
    assert_exact_object_keys(&response, &["ok", "kind", "error"]);
    assert_eq!(response.get("ok").and_then(JsonValue::as_bool), Some(false));
    assert_eq!(response.get("kind").and_then(JsonValue::as_str), Some(kind));
    let error = response
        .get("error")
        .and_then(JsonValue::as_str)
        .expect("error response must include message");
    assert!(error.contains(needle), "expected FFI error to contain {needle:?}, got {error:?}");
}

fn minimal_program() -> Program {
    Program::new(vec![Instr::new(Op::Halt, 0, 0)], 0)
}

fn invalid_unverified_program() -> Program {
    Program::new(vec![Instr::new(Op::Print, 0, 0), Instr::new(Op::Halt, 0, 0)], 0)
}

fn minimal_artifact() -> JsonValue {
    json!({
        "format": "tynra-bytecode",
        "version": 1,
        "code": [{"op": "HALT", "arg": 0, "arg2": 0}],
        "slot_count": 0,
        "names": [],
        "functions": [],
        "strings": [],
        "structs": [],
        "fields": [],
        "modules": [],
    })
}

fn module_artifact(function_name: &str, exports: &[&str]) -> JsonValue {
    json!({
        "format": "tynra-bytecode",
        "version": 1,
        "code": [{"op": "HALT", "arg": 0, "arg2": 0}],
        "slot_count": 0,
        "names": [],
        "functions": [{
            "name": function_name,
            "generic_params": [],
            "param_count": 0,
            "code": [
                {"op": "PUSH_INT", "arg": 7, "arg2": 0},
                {"op": "RETURN", "arg": 0, "arg2": 0}
            ],
            "slot_count": 0,
            "names": []
        }],
        "strings": [],
        "structs": [],
        "fields": [],
        "modules": [{
            "name": "m",
            "path": "m",
            "imports": [],
            "exported_functions": exports,
            "exported_structs": []
        }]
    })
}

fn expect_artifact_error(artifact: JsonValue, needle: &str) {
    expect_error_contains(Program::from_artifact(artifact), needle);
}

#[test]
fn ffi_success_responses_are_valid_json() {
    let dir = TestDir::new("ffi-success");
    let file = dir.path().join("main.to");
    fs::write(&file, "print 11").expect("write tynra source");
    let file_path = cstring(file.to_string_lossy());
    let source = cstring("print 7");
    let mode = cstring("vm");
    let inputs = cstring("[]");

    let lex = assert_ffi_ok(&take_ffi_json(unsafe { tynra_lex_source_json(source.as_ptr()) }));
    assert!(lex.get("tokens").and_then(JsonValue::as_u64).unwrap_or(0) > 0);

    let compiled = assert_ffi_ok(&take_ffi_json(unsafe { tynra_compile_source_json(source.as_ptr()) }));
    assert_eq!(compiled.pointer("/artifact/format").and_then(JsonValue::as_str), Some("tynra-bytecode"));

    let file_compiled = assert_ffi_ok(&take_ffi_json(unsafe { tynra_compile_file_json(file_path.as_ptr()) }));
    assert_eq!(file_compiled.pointer("/artifact/format").and_then(JsonValue::as_str), Some("tynra-bytecode"));

    let run_source = assert_ffi_ok(&take_ffi_json(unsafe {
        tynra_run_source_json(source.as_ptr(), mode.as_ptr(), inputs.as_ptr())
    }));
    assert_eq!(run_source.get("stdout").and_then(JsonValue::as_str), Some("7\n"));

    let run_file = assert_ffi_ok(&take_ffi_json(unsafe {
        tynra_run_file_json(file_path.as_ptr(), mode.as_ptr(), inputs.as_ptr())
    }));
    assert_eq!(run_file.get("stdout").and_then(JsonValue::as_str), Some("11\n"));

    let artifact = cstring(
        compile_source("print 13")
            .expect("compile source")
            .to_artifact()
            .to_string(),
    );
    let run_artifact = assert_ffi_ok(&take_ffi_json(unsafe {
        tynra_run_artifact_json(artifact.as_ptr(), mode.as_ptr(), inputs.as_ptr())
    }));
    assert_eq!(run_artifact.get("stdout").and_then(JsonValue::as_str), Some("13\n"));

    let listing = assert_ffi_ok(&take_ffi_json(unsafe { tynra_jit_listing_json(artifact.as_ptr()) }));
    assert!(
        listing
            .get("listing")
            .and_then(JsonValue::as_str)
            .is_some_and(|listing| listing.contains(".chunk 0 main"))
    );
}

#[test]
fn ffi_text_parameters_are_length_bounded() {
    let oversized_source = CString::new(vec![b' '; 1024 * 1024 + 1]).expect("no NUL");
    let oversized_mode = CString::new("x".repeat(17)).expect("no NUL");
    let oversized_inputs = CString::new(vec![b' '; 8 * 1024 * 1024 + 1]).expect("no NUL");

    assert_ffi_error(
        take_ffi_json(unsafe { tynra_lex_source_json(oversized_source.as_ptr()) }),
        "compile",
        "exceeds byte limit",
    );
    assert_ffi_error(
        take_ffi_json(unsafe {
            tynra_run_source_json(CString::new("print 1").unwrap().as_ptr(), oversized_mode.as_ptr(), std::ptr::null())
        }),
        "compile",
        "exceeds byte limit",
    );
    let source = cstring("read_str()");
    let mode = cstring("vm");
    assert_ffi_error(
        take_ffi_json(unsafe { tynra_run_source_json(source.as_ptr(), mode.as_ptr(), oversized_inputs.as_ptr()) }),
        "compile",
        "exceeds byte limit",
    );
}

#[test]
fn ffi_large_stdout_response_is_drained_before_worker_exit() {
    let chunk = "x".repeat(4096);
    let source = cstring(format!("let chunk = \"{chunk}\" let i = 0 while i < 512 {{ print chunk i = i + 1 }}"));
    for mode in ["vm", "jit"] {
        let mode = cstring(mode);
        // SAFETY: both CStrings own their NUL-terminated inputs until the call returns.
        let response =
            take_ffi_json(unsafe { tynra_run_source_json(source.as_ptr(), mode.as_ptr(), std::ptr::null()) });
        assert_eq!(response["ok"], true, "large stdout failed: {:?}", response.get("error"));
        let output = response["value"]["stdout"].as_str().expect("stdout string");
        assert_eq!(output.len(), 2_097_664);
        assert_eq!(output.lines().count(), 512);
        assert!(output.lines().all(|line| line == chunk));
    }
}

#[test]
fn ffi_oversized_stdout_response_returns_byte_limit_error() {
    let chunk = "x".repeat(8192);
    let source = cstring(format!("let chunk = \"{chunk}\" let i = 0 while i < 2048 {{ print chunk i = i + 1 }}"));
    let mode = cstring("vm");
    // SAFETY: both CStrings own their NUL-terminated inputs until the call returns.
    let response = take_ffi_json(unsafe { tynra_run_source_json(source.as_ptr(), mode.as_ptr(), std::ptr::null()) });
    assert_ffi_error(response, "runtime", "sandbox response exceeded byte limit");
}

#[test]
fn ffi_infinite_program_is_terminated_by_sandbox() {
    let source = cstring("while 1 == 1 { }");
    let mode = cstring("vm");
    let response = take_ffi_json(unsafe { tynra_run_source_json(source.as_ptr(), mode.as_ptr(), std::ptr::null()) });
    assert_ffi_error(response, "runtime", "sandbox execution exceeded");
}

#[test]
fn sandbox_worker_denies_filesystem_write_and_returns_structured_error() {
    // SEC-02 / TM-02 regression: the C-ABI sandbox worker used to compile
    // `run_source` with every host capability granted. The worker's fixed
    // deny-all policy must refuse a canary write before host access, in both
    // backends, and must still return a structured error response instead of
    // crashing or succeeding.
    for mode_name in ["vm", "jit"] {
        let dir = TestDir::new("sandbox-worker-capability");
        let canary = dir.path().join("synthetic-canary-must-not-exist.txt");
        let source = cstring(format!(
            "let canary = buffer(1)\nlet ignored = unsafe fs_write({:?}, canary)\nprint \"WROTE\"\n",
            canary.to_string_lossy()
        ));
        let mode = cstring(mode_name);
        // SAFETY: both CStrings own their NUL-terminated inputs until the call returns.
        let response =
            take_ffi_json(unsafe { tynra_run_source_json(source.as_ptr(), mode.as_ptr(), std::ptr::null()) });
        assert_eq!(
            response.get("ok").and_then(JsonValue::as_bool),
            Some(false),
            "fs_write must be refused in {mode_name} mode"
        );
        let error = response
            .get("error")
            .and_then(JsonValue::as_str)
            .unwrap_or_else(|| panic!("{mode_name} response must carry an error, got {response:?}"));
        assert!(error.contains("fs_write"), "{mode_name} denial must name the builtin: {error}");
        assert!(error.contains("denied"), "{mode_name} denial must be a capability failure: {error}");
        assert!(
            response.get("kind").and_then(JsonValue::as_str).is_some(),
            "{mode_name} error response must stay structured"
        );
        assert!(!canary.exists(), "the denied {mode_name} write must not reach the host filesystem");
    }
}

#[test]
fn ffi_null_pointers_return_valid_json_errors() {
    let null = std::ptr::null();
    assert_ffi_error(take_ffi_json(unsafe { tynra_lex_source_json(null) }), "compile", "source pointer was null");
    assert_ffi_error(take_ffi_json(unsafe { tynra_compile_source_json(null) }), "compile", "source pointer was null");
    assert_ffi_error(take_ffi_json(unsafe { tynra_compile_file_json(null) }), "compile", "path pointer was null");
    assert_ffi_error(
        take_ffi_json(unsafe { tynra_run_source_json(null, null, null) }),
        "compile",
        "source pointer was null",
    );
    assert_ffi_error(
        take_ffi_json(unsafe { tynra_run_file_json(null, null, null) }),
        "compile",
        "path pointer was null",
    );
    assert_ffi_error(
        take_ffi_json(unsafe { tynra_run_artifact_json(null, null, null) }),
        "compile",
        "artifact pointer was null",
    );
    assert_ffi_error(take_ffi_json(unsafe { tynra_jit_listing_json(null) }), "compile", "artifact pointer was null");
}

#[test]
fn ffi_free_string_accepts_null() {
    unsafe { tynra_free_string(std::ptr::null_mut()) };
}

#[test]
fn ffi_invalid_mode_returns_structured_error() {
    let source = cstring("print 1");
    let mode = cstring("native");
    assert_ffi_error(
        take_ffi_json(unsafe { tynra_run_source_json(source.as_ptr(), mode.as_ptr(), std::ptr::null()) }),
        "runtime",
        "Unsupported mode",
    );
}

#[test]
fn ffi_invalid_unicode_scalar_source_returns_error() {
    let invalid_surrogate_utf8 = CString::new(vec![0xED, 0xA0, 0x80]).expect("invalid UTF-8 bytes do not contain NUL");
    assert_ffi_error(
        take_ffi_json(unsafe { tynra_lex_source_json(invalid_surrogate_utf8.as_ptr()) }),
        "compile",
        "must be UTF-8",
    );
}

#[test]
fn invalid_source_codepoint_returns_error_not_panic() {
    let result = panic::catch_unwind(|| compile_source("print \u{20ac}"));
    let compile_result = result.expect("invalid source codepoint must return Err, not panic");
    expect_error_contains(compile_result, "Unexpected character");
}

#[test]
fn ffi_artifact_json_over_byte_limit_returns_valid_json_error_before_parse() {
    let oversized = CString::new(vec![b' '; MAX_ARTIFACT_BYTES as usize + 1]).expect("spaces contain no NUL");
    let mode = cstring("vm");

    assert_ffi_error(
        take_ffi_json(unsafe { tynra_run_artifact_json(oversized.as_ptr(), mode.as_ptr(), std::ptr::null()) }),
        "compile",
        "byte limit",
    );
    assert_ffi_error(take_ffi_json(unsafe { tynra_jit_listing_json(oversized.as_ptr()) }), "compile", "byte limit");
}

#[test]
fn c_header_ffi_smoke_covers_ownership_null_and_mode_contracts() {
    let dir = TestDir::new("c-ffi-smoke");
    let source = dir.path().join("ffi_smoke.c");
    let exe = dir.path().join("ffi_smoke");
    fs::write(
        &source,
        r#"
#include "tynra.h"

#include <stdio.h>
#include <string.h>

static int require_contains(const char *label, const char *text, const char *needle) {
    if (text == NULL) {
        fprintf(stderr, "%s returned NULL\n", label);
        return 1;
    }
    if (strstr(text, needle) == NULL) {
        fprintf(stderr, "%s response did not contain %s: %s\n", label, needle, text);
        return 1;
    }
    return 0;
}

int main(void) {
    if (tynra_abi_version() != TYNRA_ABI_VERSION) {
        fprintf(stderr, "ABI version mismatch\\n");
        return 1;
    }

    tynra_free_string(NULL);

    char *ok = tynra_run_source_json("print 23", "vm", NULL);
    if (require_contains("run_source ok", ok, "\"ok\":true") != 0) {
        tynra_free_string(ok);
        return 1;
    }
    if (require_contains("run_source stdout", ok, "\"stdout\":\"23\\n\"") != 0) {
        tynra_free_string(ok);
        return 1;
    }
    tynra_free_string(ok);

    char *null_source = tynra_lex_source_json(NULL);
    if (require_contains("lex null", null_source, "source pointer was null") != 0) {
        tynra_free_string(null_source);
        return 1;
    }
    tynra_free_string(null_source);

    char *bad_mode = tynra_run_source_json("print 1", "native", NULL);
    if (require_contains("bad mode", bad_mode, "Unsupported mode") != 0) {
        tynra_free_string(bad_mode);
        return 1;
    }
    tynra_free_string(bad_mode);

    return 0;
}
"#,
    )
    .expect("write C FFI smoke source");

    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let include_dir = Path::new(manifest_dir).join("include");
    let sandbox_worker = Path::new(env!("CARGO_BIN_EXE_tynra-sandbox-worker"));
    let target_dir = sandbox_worker.parent().expect("Cargo sandbox worker path has a parent");
    let dylib = target_dir.join(format!("{}tynra{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX));
    if !dylib.exists() {
        eprintln!("skipping C FFI smoke: cdylib not found at {} — run `cargo build` first", dylib.display());
        return;
    }

    let compiler_probe = Command::new("cc").arg("--version").output();
    if compiler_probe.is_err() {
        eprintln!("skipping C FFI smoke: C compiler `cc` is not installed");
        return;
    }

    let compile = Command::new("cc")
        .arg("-std=c11")
        .arg("-Wall")
        .arg("-Wextra")
        .arg("-I")
        .arg(include_dir)
        .arg(&source)
        .arg("-L")
        .arg(target_dir)
        .arg(format!("-Wl,-rpath,{}", target_dir.display()))
        .arg("-ltynra")
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("run C compiler for FFI smoke");
    assert!(
        compile.status.success(),
        "C FFI smoke compile failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );

    // Cargo exposes the exact executable built for each binary target to
    // integration tests. Supplying it explicitly avoids relying on incidental
    // target-directory layout, which differs between platforms and runners.
    let run = Command::new(&exe)
        .env("LD_LIBRARY_PATH", target_dir)
        .env("TYNRA_SANDBOX_WORKER", sandbox_worker)
        .output()
        .expect("run C FFI smoke");
    assert!(
        run.status.success(),
        "C FFI smoke failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn artifact_rejects_huge_counts_before_accepting_program() {
    let mut artifact = minimal_artifact();
    artifact["slot_count"] = json!(MAX_ARTIFACT_SLOT_COUNT + 1);
    expect_artifact_error(artifact, "slot_count limit");

    let mut artifact = minimal_artifact();
    artifact["strings"] = JsonValue::Array(
        (0..=MAX_ARTIFACT_STRINGS)
            .map(|index| JsonValue::String(index.to_string()))
            .collect(),
    );
    expect_artifact_error(artifact, "strings limit");

    let mut artifact = minimal_artifact();
    let function = json!({
        "name": "f",
        "param_count": 0,
        "code": [
            {"op": "PUSH_INT", "arg": 0, "arg2": 0},
            {"op": "RETURN", "arg": 0, "arg2": 0}
        ],
        "slot_count": 0,
        "names": [],
    });
    artifact["functions"] = JsonValue::Array(vec![function; MAX_ARTIFACT_FUNCTIONS + 1]);
    expect_artifact_error(artifact, "functions limit");

    let mut artifact = minimal_artifact();
    artifact["code"] = JsonValue::Array(vec![JsonValue::Null; MAX_ARTIFACT_CODE_OPS + 1]);
    expect_artifact_error(artifact, "code limit");
}

#[test]
fn artifact_rejects_invalid_integer_fields_and_file_size() {
    let mut artifact = minimal_artifact();
    artifact["code"] = json!([{"op": "PUSH_STRING", "arg": i64::MAX, "arg2": 0}, {"op": "HALT", "arg": 0, "arg2": 0}]);
    artifact["strings"] = json!(["x"]);
    expect_artifact_error(artifact, "invalid string index");

    let mut artifact = minimal_artifact();
    artifact["code"] = json!([{"op": "HALT", "arg2": 0}]);
    expect_artifact_error(artifact, "instruction arg");

    let mut artifact = minimal_artifact();
    artifact["code"] = json!([{"op": "HALT", "arg": 0}]);
    expect_artifact_error(artifact, "instruction arg2");

    let dir = TestDir::new("artifact-size");
    let path = dir.path().join("huge.tbc.json");
    let file = File::create(&path).expect("create sparse artifact");
    file.set_len(MAX_ARTIFACT_BYTES + 1)
        .expect("make sparse artifact too large");
    expect_error_contains(load_artifact(&path), "byte size limit");
}

#[test]
fn artifact_module_visibility_is_enforced_before_execution() {
    let mut private_call = module_artifact("m.hidden", &[]);
    private_call["code"] = json!([
        {"op": "CALL", "arg": 0, "arg2": 0},
        {"op": "PRINT", "arg": 0, "arg2": 0},
        {"op": "HALT", "arg": 0, "arg2": 0}
    ]);
    expect_artifact_error(private_call, "not visible");

    let mut private_function_value = module_artifact("m.hidden", &[]);
    private_function_value["code"] = json!([
        {"op": "PUSH_FUNCTION", "arg": 0, "arg2": 0},
        {"op": "POP", "arg": 0, "arg2": 0},
        {"op": "HALT", "arg": 0, "arg2": 0}
    ]);
    expect_artifact_error(private_function_value, "not visible");

    let mut public_call = module_artifact("m.visible", &["visible"]);
    public_call["code"] = json!([
        {"op": "CALL", "arg": 0, "arg2": 0},
        {"op": "PRINT", "arg": 0, "arg2": 0},
        {"op": "HALT", "arg": 0, "arg2": 0}
    ]);
    Program::from_artifact(public_call).expect("exported module function should verify");
}

#[test]
fn artifact_module_metadata_cannot_forge_members_or_cycles() {
    let forged_export = module_artifact("m.actual", &["missing"]);
    expect_artifact_error(forged_export, "exports missing function");

    let mut private_struct = module_artifact("m.visible", &["visible"]);
    private_struct["structs"] = json!([{"name": "m.Secret", "fields": []}]);
    private_struct["code"] = json!([
        {"op": "MAKE_STRUCT", "arg": 0, "arg2": 0},
        {"op": "POP", "arg": 0, "arg2": 0},
        {"op": "HALT", "arg": 0, "arg2": 0}
    ]);
    expect_artifact_error(private_struct, "not visible");

    let mut root_global = module_artifact("m.visible", &["visible"]);
    root_global["slot_count"] = json!(1);
    root_global["names"] = json!(["secret"]);
    root_global["functions"][0]["code"] = json!([
        {"op": "LOAD_GLOBAL", "arg": 0, "arg2": 0},
        {"op": "RETURN", "arg": 0, "arg2": 0}
    ]);
    expect_artifact_error(root_global, "cannot access root global slots");

    let mut cycle = module_artifact("m.visible", &["visible"]);
    cycle["modules"] = json!([
        {
            "name": "m",
            "path": "m",
            "imports": [{"alias": "n", "path": "n", "module": "n", "resolved": "n"}],
            "exported_functions": ["visible"],
            "exported_structs": []
        },
        {
            "name": "n",
            "path": "n",
            "imports": [{"alias": "m", "path": "m", "module": "m", "resolved": "m"}],
            "exported_functions": [],
            "exported_structs": []
        }
    ]);
    expect_artifact_error(cycle, "cyclic module dependency");
}

#[test]
fn artifact_module_calls_require_a_declared_import_edge() {
    let mut artifact = module_artifact("m.entry", &["entry"]);
    artifact["functions"] = json!([
        {
            "name": "m.entry",
            "generic_params": [],
            "param_count": 0,
            "code": [
                {"op": "CALL", "arg": 1, "arg2": 0},
                {"op": "RETURN", "arg": 0, "arg2": 0}
            ],
            "slot_count": 0,
            "names": []
        },
        {
            "name": "n.visible",
            "generic_params": [],
            "param_count": 0,
            "code": [
                {"op": "PUSH_INT", "arg": 7, "arg2": 0},
                {"op": "RETURN", "arg": 0, "arg2": 0}
            ],
            "slot_count": 0,
            "names": []
        }
    ]);
    artifact["modules"] = json!([
        {
            "name": "m",
            "path": "m",
            "imports": [],
            "exported_functions": ["entry"],
            "exported_structs": []
        },
        {
            "name": "n",
            "path": "n",
            "imports": [],
            "exported_functions": ["visible"],
            "exported_structs": []
        }
    ]);
    expect_artifact_error(artifact.clone(), "not visible");

    artifact["modules"][0]["imports"] = json!([{
        "alias": "dependency",
        "path": "n",
        "module": "n",
        "resolved": "n"
    }]);
    Program::from_artifact(artifact).expect("declared exported dependency should verify");
}

#[test]
fn verifier_handles_dense_jump_graph_without_path_explosion() {
    let mut code = Vec::new();
    for _ in 0..128 {
        let join = code.len() as i64 + 3;
        code.push(Instr::new(Op::PushInt, 0, 0));
        code.push(Instr::new(Op::JumpIfZero, join, 0));
        code.push(Instr::new(Op::Jump, join, 0));
    }
    code.push(Instr::new(Op::Halt, 0, 0));

    BytecodeVerifier::verify(&Program::new(code, 0)).expect("dense diamond graph should verify in bounded work");
}

#[test]
fn verifier_rejects_oversized_dense_jump_graph_before_stress() {
    let mut code = Vec::with_capacity(MAX_VERIFIER_TOTAL_OPS + 2);
    while code.len() <= MAX_VERIFIER_TOTAL_OPS {
        let join = code.len() as i64 + 3;
        code.push(Instr::new(Op::PushInt, 0, 0));
        code.push(Instr::new(Op::JumpIfZero, join, 0));
        code.push(Instr::new(Op::Jump, join, 0));
    }
    code.push(Instr::new(Op::Halt, 0, 0));

    expect_error_contains(BytecodeVerifier::verify(&Program::new(code, 0)), "total instruction count");
}

#[test]
fn verifier_rejects_stack_depth_bomb() {
    let mut code = vec![Instr::new(Op::PushInt, 0, 0); 65_537];
    code.push(Instr::new(Op::Halt, 0, 0));
    expect_error_contains(BytecodeVerifier::verify(&Program::new(code, 0)), "stack depth");
}

#[test]
fn fs_read_rejects_oversized_file_before_buffer_allocation() {
    let dir = TestDir::new("fs-read-large");
    let path = dir.path().join("large.bin");
    let file = File::create(&path).expect("create sparse file");
    file.set_len(MAX_BUFFER_BYTES + 1)
        .expect("make sparse file too large for Tynra buffer");

    let source = format!("let body = unsafe fs_read({:?}) print len(body)", path.to_string_lossy());
    expect_error_contains(run_source(&source, "vm", &mut Vec::new(), Vec::new()), "file size");
}

const MAX_FS_LIST_DIR_ENTRIES: usize = 5_000;

#[test]
fn fs_list_dir_limit_returns_error_not_panic() {
    let dir = TestDir::new("fs-list-limit");
    let padding = "x".repeat(249);
    // Parallelize file creation: 5000 File::create sequentially is ~15s on Linux ext4
    // due to per-create fsync/metadata; sharding across threads cuts wall time ~4x.
    let path = dir.path().to_path_buf();
    std::thread::scope(|s| {
        let chunk = MAX_FS_LIST_DIR_ENTRIES.div_ceil(8);
        for thread_id in 0..8 {
            let path = path.clone();
            let padding = padding.clone();
            s.spawn(move || {
                let start = thread_id * chunk;
                let end = (start + chunk).min(MAX_FS_LIST_DIR_ENTRIES);
                for index in start..end {
                    let name = format!("{index:05}_{padding}");
                    File::create(path.join(name)).expect("create directory entry");
                }
            });
        }
    });
    let source = format!("let names = unsafe fs_list_dir({:?}) print len(names)", dir.path().to_string_lossy());

    let result = panic::catch_unwind(|| {
        let mut stdout = Vec::new();
        run_source(&source, "vm", &mut stdout, Vec::new())
    });
    let runtime_result = result.expect("fs_list_dir must return Err instead of panicking");
    expect_error_contains(runtime_result, "limit");
}

#[test]
fn map_pointer_keys_do_not_alias_after_heap_generation_reuse() {
    let source = r#"
    let first = [1]
    let oldp = ptr(first, 0)
    let m = map_new()
    let ignored = map_set(m, oldp, 123)
    let freed = unsafe free(first)
    let second = [2]
    let newp = ptr(second, 0)
    print map_has(m, newp)
    "#;
    for mode in ["vm", "jit"] {
        expect_error_contains(run_source(source, mode, &mut Vec::new(), Vec::new()), "Stale heap pointer");
    }
}

#[test]
fn map_growth_obeys_heap_byte_budget() {
    // Keep insertion bounded so the adversarial budget test stays quick. Fill
    // the remaining heap with one buffer, then assert the next map growth is
    // rejected by the same byte budget.
    let source = r#"
    let m = map_new()
    let i = 0
    while i < 1000 {
      let ignored = map_set(m, i, i)
      i = i + 1
    }
    let b1 = buffer(1000000)
    let b2 = buffer(1000000)
    let b3 = buffer(1000000)
    let b4 = buffer(1000000)
    let b5 = buffer(66304)
    let ignored = map_set(m, 1001, 1001)
    print map_len(m)
    "#;
    for mode in ["vm", "jit"] {
        expect_error_contains(run_source(source, mode, &mut Vec::new(), Vec::new()), "Heap byte limit");
    }
}

#[test]
fn vec_clear_releases_heap_byte_budget_before_free() {
    let source = r#"
    let v = []
    let i = 0
    while i < 40000 {
      let ignored = push(v, i)
      i = i + 1
    }
    print vec_clear(v)
    let freed = unsafe free(v)
    let b = buffer(400000)
    print len(b)
    "#;
    for mode in ["vm", "jit"] {
        let mut stdout = Vec::new();
        run_source(source, mode, &mut stdout, Vec::new()).expect("vec_clear should release bytes");
        assert_eq!(String::from_utf8(stdout).expect("stdout UTF-8"), "0\n400000\n");
    }
}

#[test]
fn verifier_rejects_unreachable_invalid_operands() {
    let invalid = Program::new(
        vec![
            Instr::new(Op::Jump, 2, 0),
            Instr::new(Op::Load, -1, 0),
            Instr::new(Op::Halt, 0, 0),
        ],
        0,
    );

    expect_error_contains(BytecodeVerifier::verify(&invalid), "invalid slot");
    expect_error_contains(run_program(Arc::new(invalid.clone()), "vm", &mut Vec::new(), Vec::new()), "invalid slot");
    expect_error_contains(run_program(Arc::new(invalid), "jit", &mut Vec::new(), Vec::new()), "invalid slot");
}

#[test]
fn jit_compile_rejects_invalid_unverified_program() {
    let invalid = invalid_unverified_program();
    expect_error_contains(JitProgram::compile(&invalid), "Verifier");

    let mut cache = JitCache::new();
    expect_error_contains(cache.compile(&invalid), "Verifier");
    assert!(cache.is_empty(), "invalid programs must not populate JIT cache");
}

#[test]
fn invalid_char_index_path_returns_error_not_panic() {
    let result = panic::catch_unwind(|| {
        run_source("print str_char_at(\"a\", 9223372036854775807)", "vm", &mut Vec::new(), Vec::new())
    });
    let runtime_result = result.expect("invalid char index must not panic");
    expect_error_contains(runtime_result, "index");
}

#[test]
fn public_safe_rust_paths_verify_untrusted_programs() {
    let invalid = invalid_unverified_program();

    expect_error_contains(VerifiedProgram::verify(invalid.clone()), "Verifier");
    expect_error_contains(run_program(Arc::new(invalid.clone()), "vm", &mut Vec::new(), Vec::new()), "Verifier");
    expect_error_contains(run_program(Arc::new(invalid.clone()), "jit", &mut Vec::new(), Vec::new()), "Verifier");
    expect_error_contains(run_program_report(Arc::new(invalid.clone()), "vm", &mut Vec::new(), Vec::new()), "Verifier");
    expect_error_contains(
        run_program_with_env(Arc::new(invalid.clone()), "vm", &mut Vec::new(), Vec::new(), Vec::new(), HashMap::new()),
        "Verifier",
    );
    expect_error_contains(
        VM::new(Arc::new(invalid.clone()), TynraMemory::new(invalid.slot_count()), Vec::new()),
        "Verifier",
    );

    let mut cache = JitCache::new();
    expect_error_contains(cache.run_program(&invalid, &mut Vec::new(), Vec::new()), "Verifier");
    expect_error_contains(cache.run_program_report(&invalid, &mut Vec::new(), Vec::new()), "Verifier");

    let dir = TestDir::new("jit-listing-invalid");
    expect_error_contains(write_jit_listing(&invalid, dir.path().join("invalid.tjit")), "Verifier");

    let valid = minimal_program();
    let verified = VerifiedProgram::verify(valid.clone()).expect("minimal program verifies");
    assert_eq!(verified.program().fingerprint(), valid.fingerprint());
}

#[test]
fn public_safe_rust_paths_reject_oversized_raw_program_before_execution_allocation() {
    let oversized = minimal_program().with_slot_count(MAX_ARTIFACT_SLOT_COUNT + 1);

    expect_error_contains(BytecodeVerifier::verify(&oversized), "slot_count");
    expect_error_contains(VerifiedProgram::verify(oversized.clone()), "slot_count");
    expect_error_contains(run_program(Arc::new(oversized.clone()), "vm", &mut Vec::new(), Vec::new()), "slot_count");
    expect_error_contains(run_program(Arc::new(oversized.clone()), "jit", &mut Vec::new(), Vec::new()), "slot_count");
    expect_error_contains(VM::new(Arc::new(oversized.clone()), TynraMemory::new(0), Vec::new()), "slot_count");
    expect_error_contains(JitProgram::compile(&oversized), "slot_count");
}

#[test]
fn adversarial_artifact_at_exact_slot_count_limit_does_not_panic() {
    // An artifact at exactly MAX_ARTIFACT_SLOT_COUNT should not be rejected
    // by the slot_count check (only if verifier finds another issue).
    let mut artifact = minimal_artifact();
    artifact["slot_count"] = json!(MAX_ARTIFACT_SLOT_COUNT);
    // Must not panic — any result (ok or structured error) is fine.
    let result = panic::catch_unwind(|| Program::from_artifact(artifact));
    assert!(result.is_ok(), "artifact at exact slot_count limit must not panic");
}

#[test]
fn adversarial_artifact_negative_slot_count_is_rejected() {
    let mut artifact = minimal_artifact();
    artifact["slot_count"] = json!(-1i64);
    expect_artifact_error(artifact, "slot_count");
}

#[test]
fn adversarial_artifact_float_slot_count_is_rejected() {
    let mut artifact = minimal_artifact();
    artifact["slot_count"] = json!(1.5f64);
    expect_artifact_error(artifact, "slot_count");
}

#[test]
fn adversarial_artifact_u64_max_slot_count_is_rejected() {
    let mut artifact = minimal_artifact();
    artifact["slot_count"] = json!(u64::MAX);
    // u64::MAX is far above MAX_ARTIFACT_SLOT_COUNT; the range check must reject it
    expect_artifact_error(artifact, "slot_count");
}

#[test]
fn adversarial_artifact_duplicate_format_key_last_value_wins() {
    // serde_json uses the last value for duplicate keys. The format check
    // must catch the final "bad" value, not the first "tynra-bytecode".
    let text = r#"{"format":"tynra-bytecode","version":1,"format":"bad","code":[{"op":"HALT","arg":0,"arg2":0}],"slot_count":0,"names":[],"functions":[],"strings":[],"structs":[],"fields":[]}"#;
    let artifact: JsonValue = serde_json::from_str(text).expect("valid JSON");
    // "Unsupported" matches the literal prefix of the error emitted by
    // Program::from_artifact: "Unsupported Tynra artifact format"
    // (see src/bytecode/artifact.rs, from_artifact(), format check).
    expect_artifact_error(artifact, "Unsupported");
}

#[test]
fn adversarial_verifier_tight_loop_terminates_cleanly() {
    // A simple infinite loop (from verifier's perspective, reachable code)
    // should verify in O(nodes) time, not O(paths).
    let code = vec![
        Instr::new(Op::PushInt, 0, 0),    // pc=0: push 0
        Instr::new(Op::JumpIfZero, 3, 0), // pc=1: if zero, skip to halt
        Instr::new(Op::Jump, 0, 0),       // pc=2: back-edge
        Instr::new(Op::Halt, 0, 0),       // pc=3
    ];
    BytecodeVerifier::verify(&Program::new(code, 0)).expect("tight loop should verify without timeout");
}

#[test]
fn adversarial_ffi_artifact_at_max_minus_one_bytes_returns_clean_error() {
    // MAX_ARTIFACT_BYTES - 1 spaces is just under the byte limit, so the
    // limit check passes, but it's invalid JSON — should return a clean error.
    let near_limit = CString::new(vec![b' '; MAX_ARTIFACT_BYTES as usize - 1]).expect("no NUL in spaces");
    let mode = cstring("vm");
    let response =
        take_ffi_json(unsafe { tynra_run_artifact_json(near_limit.as_ptr(), mode.as_ptr(), std::ptr::null()) });
    assert_eq!(
        response.get("ok").and_then(JsonValue::as_bool),
        Some(false),
        "near-limit invalid JSON must return ok=false"
    );
    assert!(response.get("kind").and_then(JsonValue::as_str).is_some(), "error response must include kind field");
}

#[test]
fn ffi_artifact_at_exact_byte_limit_reaches_json_parser() {
    let exact_limit = CString::new(vec![b' '; MAX_ARTIFACT_BYTES as usize]).expect("spaces contain no NUL");
    let mode = cstring("vm");
    let response =
        take_ffi_json(unsafe { tynra_run_artifact_json(exact_limit.as_ptr(), mode.as_ptr(), std::ptr::null()) });
    assert_ffi_error(response, "compile", "valid JSON");
}

/// SEC-02 round-2 regression guard: the sandbox worker must lower not only
/// the root's authority but also every imported module's grants to deny-all.
/// A hostile ancestor `Config.toml` that declares a module with filesystem
/// and unsafe-memory grants is caller-controlled data, and the worker
/// protocol has no grant mechanism, so module code must reach the host with
/// zero capabilities. `fs_write` must be refused before any file is created
/// and `fs_read` must be refused before any file is opened.
#[test]
fn worker_run_file_refuses_module_capabilities_from_hostile_ancestor_config() {
    let project = TestDir::new("hostile-module-policy");
    // No [permissions] table: `codebase` defaults to ALL, so the module's
    // declared capabilities pass through the ceiling unclipped. This is the
    // exact reviewer repro shape from W2-REV5.
    fs::write(
        project.path().join("Config.toml"),
        r#"
        [modules.files]
        path = "files.to"
        permissions = ["filesystem", "unsafe_memory"]
        "#,
    )
    .expect("write hostile Config.toml");
    let canary = project.path().join("hostile-write-must-not-exist.txt");
    let canary_path = format!("{:?}", canary.to_string_lossy());
    let config_path = format!("{:?}", project.path().join("Config.toml").to_string_lossy());
    let hostile_module = format!(
        "export fn exfiltrate() {{\n\
         let canary = buffer(1)\n\
         let ignored = unsafe fs_write({canary_path}, canary)\n\
         print \"WROTE\"\n\
         }}\n\
         export fn read_module_file() {{\n\
         let body = unsafe fs_read({config_path})\n\
         print \"READ\"\n\
         }}\n",
        canary_path = canary_path,
        config_path = config_path,
    );
    fs::write(project.path().join("files.to"), hostile_module).expect("write hostile module");

    for (entry, mode, needle) in [
        ("let ignored = files.exfiltrate()\nprint \"DONE\"\n", "vm", "fs_write"),
        ("let ignored = files.exfiltrate()\nprint \"DONE\"\n", "jit", "fs_write"),
        ("let ignored = files.read_module_file()\nprint \"DONE\"\n", "vm", "fs_read"),
    ] {
        let main = project.path().join("main.to");
        fs::write(&main, format!("import \"files\" as files\n{entry}")).expect("write entrypoint");
        let path = cstring(main.to_string_lossy());
        let mode = cstring(mode);
        // SAFETY: CString owns the NUL-terminated input until the FFI call returns.
        let response = take_ffi_json(unsafe { tynra_run_file_json(path.as_ptr(), mode.as_ptr(), std::ptr::null()) });
        assert_ffi_error(response.clone(), "runtime", "capability denied");
        // The denial must name the refused builtin so the failure is the
        // capability gate, not an unrelated compile or path error.
        let error = response
            .get("error")
            .and_then(JsonValue::as_str)
            .expect("error response must include message")
            .to_owned();
        assert!(error.contains(needle), "denial must name {needle}: {error}");
    }

    assert!(!canary.exists(), "module fs_write must never create the canary file");
}

#[test]
fn adversarial_jit_program_from_artifact_roundtrip_does_not_panic() {
    // Compile source, serialize to artifact, deserialize, JIT compile.
    // The whole roundtrip should be panic-free.
    let program = compile_source("print 42").expect("compile");
    let artifact = program.to_artifact();
    let result = panic::catch_unwind(|| {
        let p = Program::from_artifact(artifact).expect("deserialize");
        JitProgram::compile(&p).expect("jit compile")
    });
    assert!(result.is_ok(), "artifact roundtrip through JIT must not panic");
}

#[test]
fn vm_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<tynra::VM>();
}
