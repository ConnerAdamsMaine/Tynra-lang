use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use crate::language::bytecode::artifact::MAX_ARTIFACT_BYTES;
use crate::language::bytecode::binary::{BINARY_ARTIFACT_MAGIC, MAX_BINARY_ARTIFACT_BYTES};
use crate::{Program, Result, TynraError, VerifiedProgram};

/// Maximum accepted artifact size in bytes (larger of the JSON and binary
/// format limits). Authorized readers bound their reads to this value.
pub fn artifact_byte_limit() -> usize {
    MAX_ARTIFACT_BYTES.max(MAX_BINARY_ARTIFACT_BYTES)
}

/// Loads a program artifact from disk and returns the verified [`Program`].
///
/// # Errors
///
/// Returns an error if the file cannot be read from `path`, the bytes are not
/// valid UTF-8 or JSON, the binary magic header is invalid, or bytecode
/// verification fails.
pub fn load_artifact(path: impl AsRef<Path>) -> Result<Program> {
    load_verified_artifact(path).map(VerifiedProgram::into_program)
}

/// Loads and verifies a program artifact from disk, returning a [`VerifiedProgram`].
///
/// # Errors
///
/// Returns an error if the file cannot be read from `path`, the bytes are not
/// valid UTF-8 or JSON, the binary magic header is invalid, or bytecode
/// verification fails.
pub fn load_verified_artifact(path: impl AsRef<Path>) -> Result<VerifiedProgram> {
    load_verified_untrusted_artifact(path.as_ref())
}

/// Parse and verify a program artifact from in-memory bytes.
///
/// No filesystem access occurs here.
///
/// # Errors
///
/// Returns an error if the bytes are not valid UTF-8 or JSON, the binary
/// magic header is invalid, or bytecode verification fails.
pub fn load_verified_artifact_bytes(bytes: &[u8]) -> Result<VerifiedProgram> {
    enforce_artifact_byte_limit(bytes.len())?;
    if bytes.starts_with(BINARY_ARTIFACT_MAGIC) {
        return VerifiedProgram::from_binary_artifact(bytes);
    }
    let text = String::from_utf8(bytes.to_vec())
        .map_err(|error| TynraError::compile(format!("Artifact must be UTF-8: {error}")))?;
    let data =
        serde_json::from_str(&text).map_err(|error| TynraError::compile(format!("Artifact JSON error: {error}")))?;
    VerifiedProgram::from_artifact(data)
}

fn enforce_artifact_byte_limit(len: usize) -> Result<()> {
    let max_bytes = artifact_byte_limit();
    if len > max_bytes {
        return Err(TynraError::compile(format!("Artifact rejected: byte size limit {max_bytes} exceeded")));
    }
    Ok(())
}

fn load_verified_untrusted_artifact(path: &Path) -> Result<VerifiedProgram> {
    let bytes = read_limited_artifact(path)?;
    if bytes.starts_with(BINARY_ARTIFACT_MAGIC) {
        return VerifiedProgram::from_binary_artifact(&bytes);
    }
    let text =
        String::from_utf8(bytes).map_err(|error| TynraError::compile(format!("Artifact must be UTF-8: {error}")))?;
    let data =
        serde_json::from_str(&text).map_err(|error| TynraError::compile(format!("Artifact JSON error: {error}")))?;
    VerifiedProgram::from_artifact(data)
}

/// Serializes `program` to a pretty-printed JSON artifact and writes it to `path`.
///
/// # Errors
///
/// Returns an error if `program` cannot be serialized to JSON, or if the file
/// cannot be written to `path`.
pub fn write_artifact(program: &Program, path: impl AsRef<Path>) -> Result<()> {
    let text = serde_json::to_string_pretty(&program.to_artifact())
        .map_err(|error| TynraError::compile(format!("Artifact JSON error: {error}")))?;
    fs::write(path, format!("{text}\n")).map_err(|error| TynraError::compile(format!("Artifact write error: {error}")))
}

/// Serializes `program` to its binary artifact format and writes it to `path`.
///
/// # Errors
///
/// Returns an error if `program` cannot be encoded to binary (for example if
/// an encoded field exceeds the format's `u32` size limit, or the artifact
/// exceeds [`MAX_BINARY_ARTIFACT_BYTES`]), or if the file cannot be written to
/// `path`.
pub fn write_binary_artifact(program: &Program, path: impl AsRef<Path>) -> Result<()> {
    let bytes = program.to_binary_artifact()?;
    fs::write(path, bytes).map_err(|error| TynraError::compile(format!("Binary artifact write error: {error}")))
}

fn read_limited_artifact(path: &Path) -> Result<Vec<u8>> {
    let mut file = File::open(path).map_err(|error| TynraError::compile(format!("Artifact read error: {error}")))?;
    let size = file
        .metadata()
        .map_err(|error| TynraError::compile(format!("Artifact metadata error: {error}")))?
        .len();
    let max_bytes = MAX_ARTIFACT_BYTES.max(MAX_BINARY_ARTIFACT_BYTES);
    if size > max_bytes as u64 {
        return Err(TynraError::compile(format!(
            "Artifact rejected: byte size limit {max_bytes} exceeded (got {size})"
        )));
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| TynraError::compile(format!("Artifact read error: {error}")))?;
    if bytes.len() > max_bytes {
        return Err(TynraError::compile(format!("Artifact rejected: byte size limit {max_bytes} exceeded")));
    }
    Ok(bytes)
}
