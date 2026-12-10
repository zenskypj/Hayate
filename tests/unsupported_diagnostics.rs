use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn run(source: &str, path: &Path, enabled: bool, private: bool) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hayate"));
    command
        .env_remove("KAZE_LOG")
        .env_remove("KAZE_LOG_URLS")
        .env_remove("KAZE_PRIVATE")
        .env("KAZE_UNSUPPORTED_LOG", path);
    if enabled {
        command.env("KAZE_LOG", "unsupported");
    }
    if private {
        command.env("KAZE_PRIVATE", "1");
    }
    let mut child = command
        .args(["--run-js", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(source.as_bytes())
        .unwrap();
    assert!(
        !child.wait().unwrap().success(),
        "fixture should report its JS error"
    );
}

#[test]
fn cli_collects_missing_api_names_without_recording_source() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("diagnostics.jsonl");
    run(
        "const secret = 'PRIVATE PAGE TEXT'; MissingPlatformFeature;",
        &path,
        true,
        false,
    );
    run("({}).unsupportedMethod();", &path, true, false);
    let data = std::fs::read_to_string(path).unwrap();
    let records: Vec<hayate::diagnostics::Record> = data
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        records
            .iter()
            .any(|record| record.kind == "js-global" && record.name == "MissingPlatformFeature")
    );
    assert!(
        records
            .iter()
            .any(|record| record.kind == "js-method" && record.name == "unsupportedMethod")
    );
    assert!(!data.contains("PRIVATE PAGE TEXT"));
}

#[test]
fn cli_diagnostics_are_disabled_by_default_and_for_private_contexts() {
    let directory = tempfile::tempdir().unwrap();
    for (name, enabled, private) in [("disabled", false, false), ("private", true, true)] {
        let path = directory.path().join(name);
        run("MissingPlatformFeature;", &path, enabled, private);
        assert!(!path.exists());
    }
}

#[test]
fn cli_syntax_records_use_offsets_and_token_classes() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("syntax.jsonl");
    run(
        "const secret = 'PRIVATE PAGE TEXT'; const invalid = ;",
        &path,
        true,
        false,
    );
    run("const secret = 'PRIVATE PAGE TEXT", &path, true, false);
    let data = std::fs::read_to_string(path).unwrap();
    let records = data
        .lines()
        .map(|line| serde_json::from_str::<hayate::diagnostics::Record>(line).unwrap())
        .collect::<Vec<_>>();
    assert!(
        records.len() >= 2,
        "parser and lexer failures must both be collected"
    );
    for record in records {
        assert_eq!(record.kind, "js-syntax");
        assert!(record.name.contains("byte:") && record.name.contains(":token:"));
    }
    assert!(!data.contains("PRIVATE PAGE TEXT"));
}
