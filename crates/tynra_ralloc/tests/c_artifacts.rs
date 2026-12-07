use std::path::PathBuf;
use std::process::Command;

#[test]
fn release_build_emits_c_linkable_library_artifacts() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    // Build the debug allocator so there is a stable rlib to snapshot. `cargo
    // test` does not emit a top-level `target/debug/libralloc.rlib`, and the
    // hash-named `build/.../out/` dir cannot be derived from `current_exe()`,
    // so we build debug first and read the rlib cargo emits at the target dir.
    let output = Command::new("cargo")
        .args(["build", "-p", "tynra_ralloc", "--locked"])
        .current_dir(manifest_dir)
        .output()
        .expect("debug build should execute");
    assert!(
        output.status.success(),
        "debug build failed\nstatus: {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let rlib = PathBuf::from(manifest_dir)
        .join("../..")
        .join("target")
        .join("debug")
        .join("libralloc.rlib");
    let original_rlib = std::fs::read(&rlib).expect("read allocator dependency before release build");
    let target_dir = tempfile::tempdir().expect("create isolated release build directory");

    let output = Command::new("cargo")
        .args(["build", "--release", "--target-dir"])
        .arg(target_dir.path())
        .current_dir(manifest_dir)
        .output()
        .expect("release build should execute");

    assert!(
        output.status.success(),
        "release build failed\nstatus: {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let release_dir = target_dir.path().join("release");
    let expected_static = if cfg!(windows) { "ralloc.lib" } else { "libralloc.a" };
    let expected_shared = if cfg!(windows) {
        "ralloc.dll"
    } else if cfg!(target_os = "macos") {
        "libralloc.dylib"
    } else {
        "libralloc.so"
    };
    assert!(
        release_dir.join(expected_static).is_file(),
        "missing C static library at {}",
        release_dir.join(expected_static).display()
    );
    assert!(
        release_dir.join(expected_shared).is_file(),
        "missing C shared library at {}",
        release_dir.join(expected_shared).display()
    );
    assert!(
        std::fs::read(&rlib).expect("read allocator dependency after release build") == original_rlib,
        "release artifact test must not overwrite the parent build's allocator dependency at {}",
        rlib.display()
    );
}
