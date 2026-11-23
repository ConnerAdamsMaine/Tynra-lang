#![doc = include_str!("../README.md")]
// Clippy pedantic: lints allowed at crate level because they conflict with this
// codebase's intentional design (VM/pointer-heavy, FFI-facing, public API ergonomics).
// Genuine pedantic lints elsewhere are still fixed by hand; only the categories below
// are suppressed wholesale. Doc-comment lints (missing_errors_doc / missing_panics_doc)
// are tracked separately in docs/clippy_doc_lints.md for a later sweep.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_ptr_alignment,
    clippy::checked_conversions,
    clippy::needless_pass_by_value,
    clippy::implicit_hasher,
    clippy::too_many_lines,
    clippy::struct_excessive_bools,
    clippy::fn_params_excessive_bools,
    clippy::unnecessary_wraps,
    clippy::similar_names,
    clippy::float_cmp,
    clippy::match_same_arms,
    clippy::redundant_closure_for_method_calls,
    clippy::needless_raw_string_hashes // TODO: fix this lint up properly!
)]

mod api;
mod artifact_io;
mod builtins;
mod config;
mod execution;
mod language;

// Compatibility re-export: preserve the historical public `engine` module path
// (`tynra::engine::cli::run`) used by the `tynra-v2` binary.
pub use execution::engine;
mod error;
#[cfg(any(test, feature = "testing-hooks"))]
mod internal_testing;
mod interoperability;
mod memory;
mod runner;
mod source;
#[cfg(feature = "testing-hooks")]
pub mod testing;
pub mod vm_hooks;

pub use api::{
    AuthorizedPermissions,
    compile_authorized_source_verified,
    compile_authorized_source_verified_with_policy,
    compile_file,
    compile_file_cached,
    compile_file_cached_verified,
    compile_file_cached_verified_with_options,
    compile_file_cached_verified_with_options_and_root_grants,
    compile_file_cached_verified_with_status,
    compile_file_unoptimized,
    compile_file_unoptimized_verified,
    compile_file_unoptimized_verified_with_root_grants,
    compile_file_verified,
    compile_file_verified_with_root_grants,
    compile_source,
    compile_source_unoptimized,
    compile_source_unoptimized_verified,
    compile_source_unoptimized_verified_with_filename,
    compile_source_unoptimized_with_filename,
    compile_source_verified,
    compile_source_verified_with_filename,
    compile_source_with_filename,
    lex_source,
    optimize_program,
    validate_authorized_digest,
};
pub use artifact_io::{
    artifact_byte_limit,
    load_artifact,
    load_authorized_artifact,
    load_verified_artifact,
    load_verified_artifact_bytes,
    write_artifact,
    write_binary_artifact,
};
pub(crate) use builtins::{BUILTINS, builtin_index};
pub(crate) use config::ProjectConfig;
pub use config::{
    RootGrantFallback,
    authority_certificate_digest,
    authority_certificate_payload,
    canonical_module_signature_payload,
    module_dependency_lock_hash,
    module_signature_digest,
    module_source_hash,
};
pub use error::{Result, TynraError};
pub use execution::jit::{
    DEFAULT_COMPILED_CACHE_MAX_BYTES,
    DEFAULT_COMPILED_CACHE_MAX_ENTRIES,
    DEFAULT_HOT_BACK_EDGE_THRESHOLD,
    DEFAULT_SOURCE_CACHE_MAX_BYTES,
    DEFAULT_SOURCE_CACHE_MAX_ENTRIES,
    JitCache,
    JitCacheStats,
    JitCompiledCacheStats,
    JitExecutionProfile,
    JitOpcodeProfile,
    JitOptions,
    JitProgram,
    JitStats,
    write_jit_listing,
    write_verified_jit_listing,
};
pub(crate) use execution::jit::{JitBuiltin, JitChunk, JitOp, JitVm};
pub(crate) use execution::runtime::{
    HeapData,
    MAX_ARRAY_LENGTH,
    MAX_BUFFER_BYTES,
    MAX_CALL_DEPTH,
    MAX_HEAP_OBJECTS,
    TynraHeap,
    TynraRuntimeContext,
    VALUE_BYTES,
    Value,
    VmSettings,
    checked_bounded_len,
    checked_byte_range,
    checked_collection_index,
    checked_div,
    checked_div_int,
    checked_non_negative_usize,
    checked_payload_bytes,
    expect_int,
    expect_pointer,
    expect_string,
    floor_div,
    integer_value_from_kind,
    pop_args,
    require_builtin_capability,
    round_to_kind,
    runtime_add,
    runtime_add_int,
    runtime_array_pop,
    runtime_array_push,
    runtime_call_builtin,
    runtime_cast_int,
    runtime_cast_pointer,
    runtime_compare,
    runtime_compare_int,
    runtime_get_field,
    runtime_index,
    runtime_integer_kind,
    runtime_integer_value,
    runtime_is_false,
    runtime_make_array,
    runtime_make_buffer,
    runtime_make_enum,
    runtime_make_field_pointer,
    runtime_make_pointer,
    runtime_make_struct,
    runtime_mul,
    runtime_mul_int,
    runtime_neg,
    runtime_null,
    runtime_pointer_add,
    runtime_pointer_address,
    runtime_pointer_at,
    runtime_pointer_base,
    runtime_pointer_eq,
    runtime_pointer_field,
    runtime_pointer_kind,
    runtime_pointer_load,
    runtime_pointer_offset,
    runtime_pointer_store,
    runtime_pointer_type,
    runtime_print,
    runtime_read_uint,
    runtime_set_field,
    runtime_set_index,
    runtime_sub,
    runtime_sub_int,
    runtime_write_uint,
    validate_pointer_base,
};
pub use execution::runtime::{
    HeapRef,
    RawPointer,
    RuntimeValue,
    TynraHeapStats,
    TynraMemory,
    TynraRunReport,
    TypeKind,
    VM,
    VmExecutionLimits,
    VmHeapValue,
};
#[doc(hidden)]
pub use interoperability::ffi::sandbox_worker_main;
/// Tynra v2 binary ABI: framed requests, handles, sessions, and wire values.
pub use interoperability::ffi::v2;
pub use language::bytecode::{
    BytecodeVerifier,
    EnumVariantDef,
    Function,
    Instr,
    ModuleDef,
    ModuleImportDef,
    Op,
    PeepholeOptimizer,
    Program,
    StructDef,
    VerifiedProgram,
};
pub(crate) use language::bytecode::{ModuleCapabilities, ModuleCapability, ModulePermissions};
pub use language::compile_cache::CompileCacheStatus;
pub(crate) use language::compiler::{
    Compiler,
    CompilerSharedState,
    ModuleInfo,
    ModuleResolver,
    Resolver,
    ResolverInput,
    SharedState,
    SymbolTable,
    content_digest,
    default_import_alias,
    module_name_from_import,
    patch_module,
    read_source_file,
    unique_module_name,
};
pub use language::decorators::{Decorator, DecoratorArgument};
// Compatibility re-exports: preserve externally visible public paths after moving
// the implementation into the domain-first `memory` subsystem.
pub(crate) use language::syntax::{Lexer, Token, TokenKind};
pub use memory::{alloc_table, allocator as tynra_allocator, memory_log};
pub use runner::{
    run_program,
    run_program_report,
    run_program_with_env,
    run_program_with_env_and_jit_options,
    run_program_with_jit_options,
    run_source,
    run_source_report,
    run_verified_program,
    run_verified_program_report,
    run_verified_program_with_env,
    run_verified_program_with_env_and_jit_options,
    run_verified_program_with_jit_options,
};
pub(crate) use source::SourceMap;
