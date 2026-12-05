# Tynra v2 SDK compatibility

| Surface | Status | Compatibility boundary |
| --- | --- | --- |
| Rust core | Existing compiler/VM implemented | Compile and verify source, binary artifacts, persistent function invocation |
| Experimental Rust scalar engine | Partial | Checked-i64 functions only; explicit backend preparation and fuel |
| C v2 ABI | Partial, existing tests pass | Versioned wire protocol and runtime/program/VM handles; scalar, Char, uniform-scalar-array, heap-string, typed Struct and Map invocation; minor-2 VM_INVOKE stdout envelope |
| Python ctypes | Compiler-artifact integration tested | Compiler artifacts and v2 value codecs tested; format-1 default preserved |
| Node wire codec | Compiler-artifact codec tested | Wire schema 2.4 codecs and format 2 supported; no native Node FFI execution SDK installed |
| Optional Python LLVM validation | Tested tooling, not an SDK dependency | LLVM 20.1.8 verifies/compiles/loads objects from the Rust emitter; 4 tests passed |
| General host registration | Not started in this milestone | No new native callback/typed aggregate ownership surface |

The v1 ABI remains on `release/v1`. On `main`, inherited JSON exports use
the `tynra_*` namespace and ABI version 2; the experimental binary exports
retain their separate `tynra_v2_*` namespace. Compiler format and
invocation protocol versions are separate contracts; selecting compiler
artifact format 2 does not change the wire protocol version.

VM invocation values include null, unit, bool, integer, f32/f64 and Unicode
scalar records; VM heap arrays of one uniform scalar element type marshal as
Slice (tag 16), with U8 as the canonical empty-array element tag. Heap strings
marshal as UTF-8 (tag 13), and recursive named Struct (tag 20) and ordered Map
(tag 21) records are supported as specified in schema minor 4. Since minor 2,
a successful VM_INVOKE response is one Sequence stdout envelope (tag 17):
the result record if any, followed by UTF-8 captured interpreter stdout,
sharing the declared `max_result_bytes` budget. Heap byte buffers remain
unmarshalled because they are mutable, pointer-addressed VM memory; opaque
language handles and other unsupported aggregates are also not marshalled.
The scalar native profile uses only i64 and
is not automatically installed behind the C ABI's existing JIT-permission flag.

The integration example generates a genuine compiler `TYNRA\0\0\0` version-6
artifact (230 bytes), then verifies it through the untrusted decoder.
Python invokes export 0 through the DLL, releases program and VM handles,
destroys the runtime and uses host-owned response buffers. Invalid selectors,
empty/oversized artifacts and format mismatches fail explicitly.

Host commands and results are in [test report](V2_TEST_REPORT.md) and
[SDK artifact documentation](../../ffi/v2-sdk-artifacts.md).
