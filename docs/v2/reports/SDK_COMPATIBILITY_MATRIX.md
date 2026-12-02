# Tynra v2 SDK compatibility

| Surface | Status | Compatibility boundary |
| --- | --- | --- |
| Rust core | Existing compiler/VM implemented | Compile and verify source, binary artifacts, persistent function invocation |
| Experimental Rust scalar engine | Partial | Checked-i64 functions only; explicit backend preparation and fuel |
| C v2 ABI | Partial, existing tests pass | Versioned wire protocol and runtime/program/VM handles; scalar, uniform-scalar-array, and heap-string invocation; minor-2 VM_INVOKE stdout envelope |
| Python ctypes | Compiler-artifact integration tested | 10 tests, including real DLL add(19,23)=42 and lifecycle; format-1 default preserved |
| Node wire codec | Compiler-artifact codec tested | 15 tests; format 2 supported; no native Node FFI execution SDK installed |
| Optional Python LLVM validation | Tested tooling, not an SDK dependency | LLVM 20.1.8 verifies/compiles/loads objects from the Rust emitter; 4 tests passed |
| General host registration | Not started in this milestone | No new native callback/typed aggregate ownership surface |

The v1 ABI remains on `release/v1`. On `main`, inherited JSON exports use
the `tynra_*` namespace and ABI version 2; the experimental binary exports
retain their separate `tynra_v2_*` namespace. Compiler format and
invocation protocol versions are separate contracts; selecting compiler
artifact format 2 does not change the wire protocol version.

VM values currently support null, unit, bool, integer, f32 and f64 scalar wire
records on wire protocol 2.2, plus VM heap arrays of one uniform scalar
element type, which marshal as the existing Slice record (tag 16) in both
invocation directions; empty arrays use the canonical U8 element tag. Heap
strings marshal as the existing UTF-8 record (tag 13) in both invocation
directions. Since minor 2, a successful VM_INVOKE response is one Sequence
stdout envelope (tag 17): the result record if any, followed by one UTF-8
record of the captured interpreter stdout, sharing the declared
`max_result_bytes` budget. Heap byte buffers are mutable,
pointer-addressed VM memory and
do not marshal; other aggregate and opaque language-handle marshalling
remains incomplete.
The scalar native profile uses only i64 and
is not automatically installed behind the C ABI's existing JIT-permission flag.

The integration example generates a genuine compiler `TYNRA\0\0\0` version-6
artifact (230 bytes), then verifies it through the untrusted decoder.
Python invokes export 0 through the DLL, releases program and VM handles,
destroys the runtime and uses host-owned response buffers. Invalid selectors,
empty/oversized artifacts and format mismatches fail explicitly.

Host commands and results are in [test report](V2_TEST_REPORT.md) and
[SDK artifact documentation](../../ffi/v2-sdk-artifacts.md).
