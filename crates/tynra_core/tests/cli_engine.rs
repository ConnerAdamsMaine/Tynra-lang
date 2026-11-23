use std::process::Command;

#[test]
fn cli_rejects_unknown_backend_and_bad_arguments_without_success_output() {
    for args in [vec!["--backend", "pretend"], vec!["--fuel", "zero"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_tynra-v2"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}

/// `--authorized-permissions` is a source-path authority and must be refused
/// when pointed at an artifact run: artifact policy is data, not a grant.
#[test]
fn cli_rejects_authorized_permissions_with_run_bytecode() {
    let output = Command::new(env!("CARGO_BIN_EXE_tynra"))
        .args(["--run-bytecode", "unused.tynrac", "--authorized-permissions", "{}"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(
            "--authorized-permissions cannot be combined with --run-bytecode: artifact policy is data, not a grant",
        ),
        "{stderr}",
    );
}

#[test]
fn cli_executes_source_via_explicit_backend_and_emits_llvm_ir() {
    let source = std::env::temp_dir().join(format!("tynra-v2-cli-{}.tynra", std::process::id(),));
    std::fs::write(&source, "fn add(a,b) { return a+b }").unwrap();
    for backend in ["interpreter", "asm"] {
        let output = Command::new(env!("CARGO_BIN_EXE_tynra-v2"))
            .args(["--backend", backend])
            .arg(&source)
            .args(["add", "19", "23"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout, b"42\n");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_tynra-v2"))
        .args(["--backend", "llvm"])
        .arg(&source)
        .arg("add")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8(output.stdout).unwrap().contains("define"));
    std::fs::remove_file(source).unwrap();
}

/// Source whose entry contains a call: leaf lowering rejects `CALL`, the CLI
/// must escalate to the program profile on the interpreter and ASM backends,
/// and the backends without a program implementation must fail explicitly
/// rather than fall back.
#[test]
fn cli_program_fallback_executes_call_closures_and_reports_missing_backends() {
    let source = std::env::temp_dir().join(format!("tynra-v2-cli-prog-{}.tynra", std::process::id(),));
    std::fs::write(&source, "fn fact(n) { if n < 2 { return 1 } return n * fact(n - 1) }").unwrap();
    for backend in ["interpreter", "asm"] {
        for (argument, expected) in [("5", "120\n"), ("10", "3628800\n")] {
            let output = Command::new(env!("CARGO_BIN_EXE_tynra-v2"))
                .args(["--backend", backend])
                .arg(&source)
                .args(["fact", argument])
                .output()
                .unwrap();
            assert!(output.status.success(), "{backend} {argument}: {}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(output.stdout, expected.as_bytes(), "{backend} {argument}");
        }
    }
    // `cranelift` executes when compiled in and reports unavailability
    // otherwise; `llvm` emits the program-profile IR for the same closure
    // instead of reporting a gap.
    let output = Command::new(env!("CARGO_BIN_EXE_tynra-v2"))
        .args(["--backend", "cranelift"])
        .arg(&source)
        .args(["fact", "5"])
        .output()
        .unwrap();
    if cfg!(feature = "cranelift") {
        assert!(output.status.success(), "cranelift: {}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(output.stdout, b"120\n", "cranelift");
    } else {
        assert!(!output.status.success(), "cranelift must not report success");
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("unavailable"), "cranelift: {stderr}");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_tynra-v2"))
        .args(["--backend", "llvm"])
        .arg(&source)
        .arg("fact")
        .output()
        .unwrap();
    assert!(output.status.success(), "llvm: {}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("; entry: tynra_program_"), "llvm program header: {stdout}");
    assert!(stdout.contains("call i64 @tynra_program_"), "llvm program call: {stdout}");
    std::fs::remove_file(source).unwrap();
}

/// SEC-03 (owner decision 2026-11-16): a config-less source run is deny-all by
/// default; full authority requires the explicit `--grant-full-authority` flag.
#[test]
fn cli_configless_source_is_deny_all_by_default() {
    let directory = tempfile::tempdir().expect("project");
    let source = directory.path().join("probe.to");
    std::fs::write(
        &source,
        "let ignored = unsafe fs_write(\"tynra-deny-all-probe.txt\", \"denied\")\nprint \"WROTE\"\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tynra")).arg(&source).output().unwrap();
    assert!(!output.status.success(), "host access must be denied without a config");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("requires \"filesystem\""), "{stderr}");
    assert!(
        !directory.path().join("tynra-deny-all-probe.txt").exists(),
        "no file may be created by a denied builtin"
    );
}

/// The explicit opt-in restores the legacy full-authority grant for
/// config-less projects (the file write must actually happen).
#[test]
fn cli_grant_full_authority_opts_in_for_configless_sources() {
    let directory = tempfile::tempdir().expect("project");
    let source = directory.path().join("probe.to");
    std::fs::write(&source, "let ignored = unsafe fs_write(\"tynra-optin-probe.txt\", buffer(2))\nprint \"WROTE\"\n")
        .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_tynra"))
        .arg("--grant-full-authority")
        .arg(&source)
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, b"WROTE\n");
    assert!(
        directory.path().join("tynra-optin-probe.txt").exists(),
        "the opted-in run must be able to perform host filesystem access"
    );
}

/// `--grant-full-authority` only applies to plain Config.toml-less source
/// runs; combining it with pinned-policy or artifact flags is refused
/// fail-closed (artifact policy is data, not a grant).
#[test]
fn cli_rejects_grant_full_authority_combinations() {
    for args in [
        vec!["--run-bytecode", "unused.tynrac", "--grant-full-authority"],
        vec![
            "--expect-artifact-digest",
            "sha256:0000000000000000000000000000000000000000000000000000000000000000",
            "--grant-full-authority",
            "unused.tynra",
        ],
        vec![
            "--source-from-stdin",
            "--expect-source-digest",
            "sha256:0000000000000000000000000000000000000000000000000000000000000000",
            "--grant-full-authority",
        ],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_tynra")).args(args).output().unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("--grant-full-authority cannot be combined with"), "{stderr}");
    }
}
