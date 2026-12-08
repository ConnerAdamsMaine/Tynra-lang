use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use crate::language::compile_cache;
use crate::{
    CompileCacheStatus,
    Compiler,
    CompilerSharedState,
    Lexer,
    ModuleCapabilities,
    ModulePermissions,
    ModuleResolver,
    PeepholeOptimizer,
    Program,
    Result,
    SourceMap,
    TynraError,
    VerifiedProgram,
    read_source_file,
};

/// Compile `source` into a verified program and return it as a shareable `Program`.
///
/// # Errors
///
/// Returns [`Err`] if lexing, parsing, or bytecode verification fails.
pub fn compile_source(source: &str) -> Result<Arc<Program>> {
    Ok(compile_source_verified(source)?.program_arc())
}

/// Compile `source` into a `VerifiedProgram`, reporting verification errors.
///
/// # Errors
///
/// Returns [`Err`] if lexing, parsing, or bytecode verification fails.
pub fn compile_source_verified(source: &str) -> Result<VerifiedProgram> {
    compile_source_verified_with_filename(source, "<source>")
}

/// Lex `source` and return the number of tokens produced.
///
/// # Errors
///
/// Returns [`Err`] if lexing fails on a malformed token.
pub fn lex_source(source: &str) -> Result<usize> {
    let source_map = SourceMap::new(source, "<source>");
    Ok(Lexer::new(&source_map).tokenize()?.len())
}

/// Compile `source` without peephole optimization.
///
/// # Errors
///
/// Returns [`Err`] if lexing, parsing, or bytecode verification fails.
pub fn compile_source_unoptimized(source: &str) -> Result<Arc<Program>> {
    Ok(compile_source_unoptimized_verified(source)?.program_arc())
}

/// Compile `source` without optimization and return a `VerifiedProgram`.
///
/// # Errors
///
/// Returns [`Err`] if lexing, parsing, or bytecode verification fails.
pub fn compile_source_unoptimized_verified(source: &str) -> Result<VerifiedProgram> {
    compile_source_unoptimized_verified_with_filename(source, "<source>")
}

/// Compile `source` without optimization, tagging errors with `filename`.
///
/// # Errors
///
/// Returns [`Err`] if lexing, parsing, or bytecode verification fails.
pub fn compile_source_unoptimized_with_filename(source: &str, filename: &str) -> Result<Arc<Program>> {
    Ok(compile_source_unoptimized_verified_with_filename(source, filename)?.program_arc())
}

/// Compile `source` without optimization and return a `VerifiedProgram` tagged with `filename`.
///
/// # Errors
///
/// Returns [`Err`] if lexing, parsing, or bytecode verification fails.
pub fn compile_source_unoptimized_verified_with_filename(source: &str, filename: &str) -> Result<VerifiedProgram> {
    let permissions = ModulePermissions::from_capabilities(ModuleCapabilities::all());
    VerifiedProgram::verify(compile_source_unoptimized_program(source, filename, &permissions)?)
}

fn compile_source_unoptimized_program(
    source: &str,
    filename: &str,
    permissions: &ModulePermissions,
) -> Result<Program> {
    let shared = Rc::new(RefCell::new(CompilerSharedState::default()));
    let compiler = Compiler::new(source, filename, None, false, "", permissions.clone(), shared)?;
    compiler.compile()
}

#[must_use]
pub fn optimize_program(program: Arc<Program>) -> Arc<Program> {
    Arc::new(PeepholeOptimizer::optimize(Arc::try_unwrap(program).unwrap_or_else(|arc| (*arc).clone())))
}

/// Compile `source` and tag any errors with `filename`.
///
/// # Errors
///
/// Returns [`Err`] if lexing, parsing, or bytecode verification fails.
pub fn compile_source_with_filename(source: &str, filename: &str) -> Result<Arc<Program>> {
    Ok(compile_source_verified_with_filename(source, filename)?.program_arc())
}

/// Compile `source` into a `VerifiedProgram` tagged with `filename`.
///
/// # Errors
///
/// Returns [`Err`] if lexing, parsing, or bytecode verification fails.
pub fn compile_source_verified_with_filename(source: &str, filename: &str) -> Result<VerifiedProgram> {
    let permissions = ModulePermissions::from_capabilities(ModuleCapabilities::all());
    let program = PeepholeOptimizer::optimize(compile_source_unoptimized_program(source, filename, &permissions)?);
    VerifiedProgram::verify(program)
}


/// Compile the source file at `path`.
///
/// # Errors
///
/// Returns [`Err`] if the file cannot be read or if lexing, parsing, or
/// verification fails.
pub fn compile_file(path: impl AsRef<Path>) -> Result<Arc<Program>> {
    Ok(compile_file_verified(path)?.program_arc())
}

/// Compile the source file at `path` into a `VerifiedProgram`.
///
/// # Errors
///
/// Returns [`Err`] if the file cannot be read or if lexing, parsing, or
/// verification fails.
pub fn compile_file_verified(path: impl AsRef<Path>) -> Result<VerifiedProgram> {
    compile_file_verified_with_options(path, true, crate::config::RootGrantFallback::DenyAll)
}

/// Compile `path`, reusing the on-disk compile cache when valid.
///
/// # Errors
///
/// Returns [`Err`] if the file cannot be read/canonicalized, the module
/// resolver fails to build, or lexing/parsing/verification fails.
pub fn compile_file_cached(path: impl AsRef<Path>) -> Result<Arc<Program>> {
    Ok(compile_file_cached_verified(path)?.program_arc())
}

/// Compile `path` via the cache, returning a `VerifiedProgram`.
///
/// # Errors
///
/// Returns [`Err`] if the file cannot be read/canonicalized, the module
/// resolver fails to build, or lexing/parsing/verification fails.
pub fn compile_file_cached_verified(path: impl AsRef<Path>) -> Result<VerifiedProgram> {
    compile_file_cached_verified_with_status(path).map(|(program, _)| program)
}

/// Compile `path` via the cache, also reporting whether the result was a hit.
///
/// # Errors
///
/// Returns [`Err`] if the file cannot be read/canonicalized, the module
/// resolver fails to build, or lexing/parsing/verification fails.
pub fn compile_file_cached_verified_with_status(
    path: impl AsRef<Path>,
) -> Result<(VerifiedProgram, CompileCacheStatus)> {
    compile_file_cached_verified_with_options(path, true)
}

/// Compile `path` without optimization.
///
/// # Errors
///
/// Returns [`Err`] if the file cannot be read or if lexing, parsing, or
/// verification fails.
pub fn compile_file_unoptimized(path: impl AsRef<Path>) -> Result<Arc<Program>> {
    Ok(compile_file_unoptimized_verified(path)?.program_arc())
}

/// Compile `path` without optimization, returning a `VerifiedProgram`.
///
/// # Errors
///
/// Returns [`Err`] if the file cannot be read or if lexing, parsing, or
/// verification fails.
pub fn compile_file_unoptimized_verified(path: impl AsRef<Path>) -> Result<VerifiedProgram> {
    compile_file_verified_with_options(path, false, crate::config::RootGrantFallback::DenyAll)
}

/// Compile `path` with an explicit no-`Config.toml` root-grant fallback.
///
/// Owner decision (2026-11-16, SEC-03): [`compile_file_verified`] and friends
/// default to [`RootGrantFallback::DenyAll`] when a project has no
/// `Config.toml`. A present `Config.toml` is always authoritative for its
/// declared grants.
///
/// # Errors
///
/// Same conditions as [`compile_file_unoptimized_verified`].
pub fn compile_file_unoptimized_verified_with_root_grants(
    path: impl AsRef<Path>,
    fallback: crate::config::RootGrantFallback,
) -> Result<VerifiedProgram> {
    compile_file_verified_with_options(path, false, fallback)
}

/// Optimized counterpart of [`compile_file_unoptimized_verified_with_root_grants`].
///
/// # Errors
///
/// Same conditions as [`compile_file_verified`].
pub fn compile_file_verified_with_root_grants(
    path: impl AsRef<Path>,
    fallback: crate::config::RootGrantFallback,
) -> Result<VerifiedProgram> {
    compile_file_verified_with_options(path, true, fallback)
}

fn compile_file_verified_with_options(
    path: impl AsRef<Path>,
    optimize: bool,
    fallback: crate::config::RootGrantFallback,
) -> Result<VerifiedProgram> {
    let path = path
        .as_ref()
        .canonicalize()
        .map_err(|error| TynraError::compile(format!("File error: {error}")))?;
    compile_canonical_file(&path, optimize, fallback).map(|(program, _, _)| program)
}

/// Compile `path` via the cache with an explicit `optimize` flag, returning the
/// program plus a [`CompileCacheStatus`] describing how the result was obtained.
///
/// # Errors
///
/// Returns [`Err`] if `path` cannot be canonicalized, the module resolver fails
/// to build (e.g. certificate/authority checks), or lexing/parsing/verification
/// fails. Cache-store failures are swallowed and do not produce an error.
pub fn compile_file_cached_verified_with_options(
    path: impl AsRef<Path>,
    optimize: bool,
) -> Result<(VerifiedProgram, CompileCacheStatus)> {
    compile_file_cached_verified_with_options_and_root_grants(path, optimize, crate::config::RootGrantFallback::DenyAll)
}

/// Cached compile with an explicit no-`Config.toml` root-grant fallback
/// (see [`compile_file_unoptimized_verified_with_root_grants`]).
///
/// # Errors
///
/// Same conditions as [`compile_file_cached_verified_with_options`].
pub fn compile_file_cached_verified_with_options_and_root_grants(
    path: impl AsRef<Path>,
    optimize: bool,
    fallback: crate::config::RootGrantFallback,
) -> Result<(VerifiedProgram, CompileCacheStatus)> {
    let path = path
        .as_ref()
        .canonicalize()
        .map_err(|error| TynraError::compile(format!("File error: {error}")))?;
    // The disk cache stores signature-sidecar digests, while this inexpensive
    // policy load rechecks central authority certificate validity (including
    // expiry) before a cache hit can be accepted.
    let _ = ModuleResolver::new_with_root_grant_fallback(&path, fallback)?;
    if compile_cache::should_bypass_filesystem(&path) {
        let (program, _, _) = compile_canonical_file(&path, optimize, fallback)?;
        return Ok((program, CompileCacheStatus::Bypassed));
    }
    if compile_cache::is_known_bypass(&path, optimize) {
        let (program, _, _) = compile_canonical_file(&path, optimize, fallback)?;
        return Ok((program, CompileCacheStatus::Bypassed));
    }
    match compile_cache::lookup(&path, optimize)? {
        compile_cache::CacheLookup::Hit(program) => {
            return Ok((program, CompileCacheStatus::Hit));
        }
        compile_cache::CacheLookup::Incremental(mut candidate) => {
            let module_source = candidate
                .module_source
                .take()
                .ok_or_else(|| TynraError::compile("Incremental cache source missing"))?;
            if let Ok((replacement, resolver)) = compile_module_fragment(
                &candidate.module_path,
                &candidate.module_name,
                module_source,
                optimize,
                fallback,
            ) {
                let cached = candidate
                    .program
                    .take()
                    .ok_or_else(|| TynraError::compile("Incremental cache program missing"))?;
                if let Ok(program) = crate::patch_module(cached, &replacement, &candidate.module_name) {
                    let _ = compile_cache::store_incremental(&path, optimize, &program, *candidate, &resolver.borrow());
                    return Ok((program, CompileCacheStatus::Incremental));
                }
            }
        }
        compile_cache::CacheLookup::Bypass => {
            let (program, _, _) = compile_canonical_file(&path, optimize, fallback)?;
            compile_cache::remember_bypass(&path, optimize);
            return Ok((program, CompileCacheStatus::Bypassed));
        }
        compile_cache::CacheLookup::Miss => {}
    }
    let (program, source, resolver) = compile_canonical_file(&path, optimize, fallback)?;
    if compile_cache::should_bypass(&source, &resolver.borrow()) {
        compile_cache::remember_bypass(&path, optimize);
        return Ok((program, CompileCacheStatus::Bypassed));
    }
    // A cache write is an optimization. Read-only source trees and transient
    // cache failures must not prevent a correctly compiled program from
    // running.
    let _ = compile_cache::store(&path, &source, optimize, &program, &resolver.borrow());
    Ok((program, CompileCacheStatus::Miss))
}

fn compile_module_fragment(
    path: &Path,
    module_name: &str,
    source: String,
    optimize: bool,
    fallback: crate::config::RootGrantFallback,
) -> Result<(Program, Rc<RefCell<ModuleResolver>>)> {
    let shared = Rc::new(RefCell::new(CompilerSharedState::default()));
    let resolver = Rc::new(RefCell::new(ModuleResolver::new_with_root_grant_fallback(path, fallback)?));
    let compiler = Compiler::new(
        source,
        path.to_string_lossy().to_string(),
        Some(Rc::clone(&resolver)),
        true,
        module_name,
        ModulePermissions::from_capabilities(ModuleCapabilities::none()),
        shared,
    )?;
    let program = compiler.compile()?;
    let program = if optimize {
        PeepholeOptimizer::optimize(program)
    } else {
        program
    };
    Ok((program, resolver))
}

fn compile_canonical_file(
    path: &Path,
    optimize: bool,
    fallback: crate::config::RootGrantFallback,
) -> Result<(VerifiedProgram, String, Rc<RefCell<ModuleResolver>>)> {
    let source = read_source_file(path)?;
    let shared = Rc::new(RefCell::new(CompilerSharedState::default()));
    let resolver = Rc::new(RefCell::new(ModuleResolver::new_with_root_grant_fallback(path, fallback)?));
    let (root_capabilities, vm_settings) = {
        let resolver = resolver.borrow();
        (resolver.root_capabilities(), resolver.vm_settings())
    };
    let compiler = Compiler::new(
        source.clone(),
        path.to_string_lossy().to_string(),
        Some(Rc::clone(&resolver)),
        false,
        "",
        ModulePermissions::from_capabilities(ModuleCapabilities::all()),
        shared,
    )?
    .with_runtime_policy(root_capabilities, vm_settings);
    let program = compiler.compile()?;
    let program = if optimize {
        PeepholeOptimizer::optimize(program)
    } else {
        program
    };
    Ok((VerifiedProgram::verify(program)?, source, resolver))
}

