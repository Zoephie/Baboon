//! Compiling GLSL through `glslangValidator`, for the tests that check a
//! program compiles before any context links it.

/// Whether `glslangValidator` is missing, saying so, for a test that needs
/// it to skip.
pub(in crate::app::model_preview) fn glslang_missing() -> bool {
    let missing = std::process::Command::new("glslangValidator")
        .arg("--version")
        .output()
        .is_err();
    if missing {
        eprintln!("skipping: glslangValidator is not on PATH (brew install glslang)");
    }
    missing
}

/// A vertex and a fragment shader linked by `glslangValidator -l`, failing
/// with `name` and what it printed when they do not link. Ask
/// [`glslang_missing`] first.
pub(in crate::app::model_preview) fn assert_links_under_glslang(
    name: &str,
    vertex: &str,
    fragment: &str,
) {
    let dir = crate::core::test_kits::unique_temp_dir("model_preview_glsl_link");
    let (vertex_path, fragment_path) = (dir.join("pass.vert"), dir.join("pass.frag"));
    std::fs::write(&vertex_path, vertex).expect("write vertex shader");
    std::fs::write(&fragment_path, fragment).expect("write fragment shader");
    let output = std::process::Command::new("glslangValidator")
        .arg("-l")
        .arg(&vertex_path)
        .arg(&fragment_path)
        .output()
        .expect("run glslangValidator");
    assert!(
        output.status.success(),
        "{name} does not link:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
    // Only once it linked: a failure leaves the sources to read.
    std::fs::remove_dir_all(&dir).ok();
}

/// Each `(stage, source)` of `name` through `glslangValidator`; without
/// it, skip by name.
pub(in crate::app::model_preview) fn assert_compiles_under_glslang(
    name: &str,
    stages: &[(&str, &str)],
) {
    if glslang_missing() {
        return;
    }
    let dir = crate::core::test_kits::unique_temp_dir(&format!("model_preview_{name}_glsl"));
    for (_, source) in stages {
        super::glsl::record_source(source);
    }
    for (stage, source) in stages {
        let path = dir.join(format!("{name}.{stage}"));
        std::fs::write(&path, source).expect("write shader");
        let output = std::process::Command::new("glslangValidator")
            .arg(&path)
            .output()
            .expect("run glslangValidator");
        let printed = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "{name} {stage} does not compile:\n{printed}"
        );
    }
    // Only once every stage compiled: a failure leaves the sources to read.
    std::fs::remove_dir_all(&dir).ok();
}
