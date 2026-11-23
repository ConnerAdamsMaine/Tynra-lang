use std::env;
use std::io::{self, Read};

use tynra::{
    AuthorizedPermissions,
    CompileCacheStatus,
    JitOptions,
    TynraError,
    compile_file_cached_verified_with_options_and_root_grants,
    compile_file_unoptimized_verified_with_root_grants,
    compile_file_verified_with_root_grants,
    load_verified_artifact,
    run_verified_program_with_jit_options,
    write_artifact,
    write_binary_artifact,
    write_verified_jit_listing,
};

#[derive(Debug)]
struct Args {
    path:                   Option<String>,
    mode:                   String,
    check:                  bool,
    emit_bytecode:          Option<String>,
    emit_jit:               Option<String>,
    run_bytecode:           Option<String>,
    expect_source_digest:   Option<String>,
    expect_artifact_digest: Option<String>,
    authorized_permissions: Option<String>,
    grant_full_authority:   bool,
    source_from_stdin:      bool,
    inputs:                 Vec<String>,
    stdin:                  bool,
    verbose:                bool,
    optimize:               bool,
    cache:                  bool,
    jit_threshold:          u16,
    help:                   bool,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            path:                   None,
            mode:                   "jit".to_string(),
            check:                  false,
            emit_bytecode:          None,
            emit_jit:               None,
            run_bytecode:           None,
            expect_source_digest:   None,
            expect_artifact_digest: None,
            authorized_permissions: None,
            grant_full_authority:   false,
            source_from_stdin:      false,
            inputs:                 Vec::new(),
            stdin:                  false,
            verbose:                false,
            optimize:               true,
            cache:                  true,
            jit_threshold:          tynra::DEFAULT_HOT_BACK_EDGE_THRESHOLD,
            help:                   false,
        }
    }
}

fn parse_args(argv: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut args = Args::default();
    let mut iter = argv.into_iter();
    let _ = iter.next();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => args.help = true,
            "--mode" => {
                args.mode = iter.next().ok_or("--mode requires a value")?;
                if args.mode != "jit" && args.mode != "vm" {
                    return Err("--mode must be 'jit' or 'vm'".to_string());
                }
            }
            "-j" | "--jit" => args.mode = "jit".to_string(),
            "--vm" => args.mode = "vm".to_string(),
            "-O0" | "--no-optimize" => args.optimize = false,
            "-O1" | "--optimize" => args.optimize = true,
            "--no-cache" => args.cache = false,
            "--no-jit-quickening" => args.jit_threshold = 0,
            "--jit-threshold" => {
                let value = iter.next().ok_or("--jit-threshold requires a value")?;
                args.jit_threshold = value
                    .parse::<u16>()
                    .map_err(|_| "--jit-threshold must be an integer from 0 to 65535".to_string())?;
            }
            "--check" => args.check = true,
            "--emit-bytecode" => {
                args.emit_bytecode = Some(iter.next().ok_or("--emit-bytecode requires a path")?);
            }
            "--emit-jit" => {
                args.emit_jit = Some(iter.next().ok_or("--emit-jit requires a path")?);
            }
            "--run-bytecode" => {
                args.run_bytecode = Some(iter.next().ok_or("--run-bytecode requires a path")?);
            }
            "--expect-source-digest" => {
                args.expect_source_digest = Some(iter.next().ok_or("--expect-source-digest requires a value")?);
            }
            "--expect-artifact-digest" => {
                args.expect_artifact_digest = Some(iter.next().ok_or("--expect-artifact-digest requires a value")?);
            }
            "--authorized-permissions" => {
                args.authorized_permissions = Some(iter.next().ok_or("--authorized-permissions requires a value")?);
            }
            "--grant-full-authority" => args.grant_full_authority = true,
            "--source-from-stdin" => args.source_from_stdin = true,
            "--input" => {
                args.inputs.push(iter.next().ok_or("--input requires a value")?);
            }
            "--stdin" => args.stdin = true,
            "--verbose" => args.verbose = true,
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}")),
            _ => {
                if args.path.is_some() {
                    return Err(format!("unexpected extra path {arg}"));
                }
                args.path = Some(arg);
            }
        }
    }
    Ok(args)
}

fn print_help() {
    println!("usage: tynra [OPTIONS] [path]");
    println!();
    println!("Options:");
    println!("  --mode {{jit,vm}}        Execution mode (default: jit)");
    println!("  -j, --jit               Use adaptive JIT mode");
    println!("  --vm                    Use portable VM mode");
    println!("  -O0, --no-optimize      Disable bytecode optimization");
    println!("  -O1, --optimize         Enable bytecode optimization (default)");
    println!("  --no-cache              Disable the dependency-validated disk compile cache");
    println!("  --jit-threshold N       Quicken loops after N back edges (default: 8)");
    println!("  --no-jit-quickening     Disable adaptive JIT quickening");
    println!("  --check                 Compile only, do not run");
    println!("  --emit-bytecode PATH    Write JSON, or compact binary when PATH ends in .tob");
    println!("  --emit-jit PATH         Write a JIT listing to PATH");
    println!("  --run-bytecode PATH     Run a compiled bytecode artifact");
    println!("  --expect-source-digest DIGEST");
    println!("                          Authorized execution: refuse to compile source");
    println!("                          unless its sha256: digest matches (implies --no-cache)");
    println!("  --grant-full-authority  Config-less plain source runs: grant full host");
    println!("                          authority (default is deny-all, SEC-03); refused");
    println!("                          with pinned-policy or artifact flags");
    println!("  --expect-artifact-digest DIGEST");
    println!("                          Authorized execution: refuse to run --run-bytecode");
    println!("                          bytes unless their sha256: digest matches");
    println!("  --authorized-permissions TOML");
    println!("                          Pin the authorized root's host policy to the given");
    println!("                          module.toml [capabilities] table body; denied entries");
    println!("                          and omitted fields fail closed. Requires an authorized");
    println!("                          source path (--source-from-stdin or");
    println!("                          --expect-source-digest)");
    println!("  --source-from-stdin     Read the program source from stdin (authorized");
    println!("                          package runtimes bind verified bytes this way)");
    println!("  --input VALUE           Supply a program input value (repeatable)");
    println!("  --stdin                 Read input values from stdin");
    println!("  --verbose               Print program metadata before running");
    println!("  -h, --help              Show this help message");
}

pub(crate) fn run() -> Result<i32, TynraError> {
    let mut args = parse_args(env::args()).map_err(TynraError::Compile)?;
    if args.help {
        print_help();
        return Ok(0);
    }
    // Flag-combination guards come before the stdin read so a doomed
    // invocation never consumes stdin.
    let authorized_source = args.source_from_stdin || args.expect_source_digest.is_some();
    if args.authorized_permissions.is_some() && args.run_bytecode.is_some() {
        return Err(TynraError::Compile(
            "--authorized-permissions cannot be combined with --run-bytecode: artifact policy is data, not a grant"
                .to_string(),
        ));
    }
    if args.authorized_permissions.is_some() && !authorized_source {
        return Err(TynraError::Compile(
            "--authorized-permissions requires an authorized source path (--source-from-stdin or --expect-source-digest)"
                .to_string(),
        ));
    }
    // SEC-03 default-deny (owner decision 2026-11-16): --grant-full-authority
    // is only meaningful for plain source runs; the authorized and artifact
    // paths pin their own policy, so combining is refused fail-closed.
    if args.grant_full_authority {
        for (flag, taken) in [
            ("--authorized-permissions", args.authorized_permissions.is_some()),
            ("--run-bytecode", args.run_bytecode.is_some()),
            ("--expect-source-digest", args.expect_source_digest.is_some()),
            ("--expect-artifact-digest", args.expect_artifact_digest.is_some()),
            ("--source-from-stdin", args.source_from_stdin),
        ] {
            if taken {
                return Err(TynraError::Compile(format!(
                    "--grant-full-authority cannot be combined with {flag}: full authority only applies to plain Config.toml-less source runs"
                )));
            }
        }
    }
    let root_grant_fallback = if args.grant_full_authority {
        tynra::RootGrantFallback::FullAuthority
    } else {
        tynra::RootGrantFallback::DenyAll
    };
    if args.stdin {
        let mut text = String::new();
        io::stdin()
            .read_to_string(&mut text)
            .map_err(|error| TynraError::Compile(format!("File error: {error}")))?;
        args.inputs.extend(text.lines().map(str::to_string));
    }

    let mut cache_status = None;
    let pinned_policy = args
        .authorized_permissions
        .as_deref()
        .map(AuthorizedPermissions::parse)
        .transpose()?;
    let program = if let Some(path) = args.run_bytecode {
        match (&args.expect_artifact_digest, &args.expect_source_digest) {
            (Some(expected), _) => {
                let bytes = read_authorized_artifact_bytes(&path)?;
                tynra::load_authorized_artifact(&bytes, expected)?
            }
            (None, Some(_)) => {
                return Err(TynraError::Compile(
                    "--expect-source-digest applies to source execution, not --run-bytecode".to_string(),
                ));
            }
            (None, None) => load_verified_artifact(path)?,
        }
    } else if args.source_from_stdin {
        let expected = args
            .expect_source_digest
            .as_deref()
            .ok_or_else(|| TynraError::Compile("--source-from-stdin requires --expect-source-digest".to_string()))?;
        if args.path.is_some() {
            return Err(TynraError::Compile("--source-from-stdin takes no source path".to_string()));
        }
        let mut bytes = Vec::new();
        io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|error| TynraError::Compile(format!("stdin read error: {error}")))?;
        match &pinned_policy {
            Some(policy) => {
                tynra::compile_authorized_source_verified_with_policy(&bytes, expected, "<authorized-source>", policy)?
            }
            None => tynra::compile_authorized_source_verified(&bytes, expected, "<authorized-source>")?,
        }
    } else {
        let Some(path) = args.path else {
            return Err(TynraError::Compile("File error: a source path is required".to_string()));
        };
        match &args.expect_source_digest {
            Some(expected) => {
                let bytes = read_authorized_source_bytes(&path)?;
                match &pinned_policy {
                    Some(policy) => {
                        tynra::compile_authorized_source_verified_with_policy(&bytes, expected, &path, policy)?
                    }
                    None => tynra::compile_authorized_source_verified(&bytes, expected, &path)?,
                }
            }
            None => {
                if args.cache {
                    let (program, status) = compile_file_cached_verified_with_options_and_root_grants(
                        path,
                        args.optimize,
                        root_grant_fallback,
                    )?;
                    cache_status = Some(status);
                    program
                } else if args.optimize {
                    compile_file_verified_with_root_grants(path, root_grant_fallback)?
                } else {
                    compile_file_unoptimized_verified_with_root_grants(path, root_grant_fallback)?
                }
            }
        }
    };

    if let Some(path) = args.emit_bytecode {
        if path.to_ascii_lowercase().ends_with(".tob") {
            write_binary_artifact(program.program(), path)?;
        } else {
            write_artifact(program.program(), path)?;
        }
    }
    if let Some(path) = args.emit_jit {
        write_verified_jit_listing(&program, path)?;
    }
    if args.verbose {
        eprintln!(
            "tynra: mode={} optimize={} cache={} jit_threshold={} check={} slots={} functions={} structs={} modules={} fingerprint={}",
            args.mode,
            args.optimize,
            match cache_status {
                Some(CompileCacheStatus::Hit) => "hit",
                Some(CompileCacheStatus::Incremental) => "incremental",
                Some(CompileCacheStatus::Miss) => "miss",
                Some(CompileCacheStatus::Bypassed) => "bypassed",
                None => "off",
            },
            args.jit_threshold,
            args.check,
            program.program().slot_count(),
            program.program().functions().len(),
            program.program().structs().len(),
            program.program().modules().len(),
            program.fingerprint()
        );
    }
    if !args.check {
        let mut stdout = io::stdout();
        let jit_options = JitOptions::new().with_hot_back_edge_threshold(args.jit_threshold);
        run_verified_program_with_jit_options(&program, &args.mode, &mut stdout, args.inputs, jit_options)?;
    }
    Ok(0)
}

/// Read authorized source bytes exactly once with a bounded size.
///
/// The executed bytes are the returned bytes; callers must pass them (or
/// equivalent stdin bytes) to the digest-binding compile entry point.
fn read_authorized_source_bytes(path: &str) -> Result<Vec<u8>, TynraError> {
    const MAX_AUTHORIZED_SOURCE_BYTES: u64 = 16 * 1024 * 1024;
    let mut file = std::fs::File::open(path).map_err(|error| TynraError::Compile(format!("File error: {error}")))?;
    let size = file
        .metadata()
        .map_err(|error| TynraError::Compile(format!("File error: {error}")))?
        .len();
    if size > MAX_AUTHORIZED_SOURCE_BYTES {
        return Err(TynraError::Compile(format!(
            "authorized execution refused: source size limit {MAX_AUTHORIZED_SOURCE_BYTES} bytes exceeded"
        )));
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(MAX_AUTHORIZED_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| TynraError::Compile(format!("File error: {error}")))?;
    if bytes.len() as u64 > MAX_AUTHORIZED_SOURCE_BYTES {
        return Err(TynraError::Compile(format!(
            "authorized execution refused: source size limit {MAX_AUTHORIZED_SOURCE_BYTES} bytes exceeded"
        )));
    }
    Ok(bytes)
}

/// Read authorized artifact bytes exactly once with the artifact size limit.
fn read_authorized_artifact_bytes(path: &str) -> Result<Vec<u8>, TynraError> {
    let mut file =
        std::fs::File::open(path).map_err(|error| TynraError::Compile(format!("Artifact read error: {error}")))?;
    let max_bytes = tynra::artifact_byte_limit();
    let size = file
        .metadata()
        .map_err(|error| TynraError::Compile(format!("Artifact metadata error: {error}")))?
        .len();
    if size > max_bytes as u64 {
        return Err(TynraError::Compile(format!(
            "Artifact rejected: byte size limit {max_bytes} exceeded (got {size})"
        )));
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take(max_bytes as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| TynraError::Compile(format!("Artifact read error: {error}")))?;
    if bytes.len() > max_bytes {
        return Err(TynraError::Compile(format!("Artifact rejected: byte size limit {max_bytes} exceeded")));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(values: &[&str]) -> Result<Args, String> {
        parse_args(values.iter().map(|value| (*value).to_string()))
    }

    #[test]
    fn ergonomic_execution_and_optimization_flags_parse() {
        let args = parse(&["tynra", "--vm", "-O0", "--jit-threshold", "3", "program.to"]).unwrap();
        assert_eq!(args.mode, "vm");
        assert!(!args.optimize);
        assert!(args.cache);
        assert_eq!(args.jit_threshold, 3);
        assert_eq!(args.path.as_deref(), Some("program.to"));

        let args = parse(&["tynra", "-j", "--no-jit-quickening", "program.to"]).unwrap();
        assert_eq!(args.mode, "jit");
        assert_eq!(args.jit_threshold, 0);

        let args = parse(&["tynra", "--no-cache", "program.to"]).unwrap();
        assert!(!args.cache);
    }

    #[test]
    fn jit_threshold_rejects_out_of_range_values() {
        let error = parse(&["tynra", "--jit-threshold", "65536", "program.to"]).unwrap_err();
        assert!(error.contains("0 to 65535"));
    }
}
