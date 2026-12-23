use serde_json::Value;
use std::{
    env, fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Project(PathBuf);
impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = env::temp_dir().join(format!(
            "rx-anything-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn run(&self, args: &[&str], ok: bool) -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_rattlex-anything"))
            .current_dir(&self.0)
            .args(args)
            .env("RATTLEX_REFERENCE_VERSION", "fixture 1")
            .output()
            .unwrap();
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(out.status.success(), ok, "{args:?} => {json}");
        assert_eq!(json["ok"], ok);
        json
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
const RECORD: &[&str] = &["record", "in", "out", "--", "cat"];
const COMPARE: &[&str] = &["compare", "out", "--", "cat"];

#[test]
fn round_trip_across_pipe_buffers() {
    let project = Project::new();
    let step = "{\"step\":0,\"args\":[18446744073709551616,\"00ff\"]}\n";
    fs::write(project.0.join("in"), step.repeat(5000)).unwrap();
    let recorded = project.run(RECORD, true);
    assert_eq!(recorded["checks"]["compatibility"], "skipped");
    let matched = project.run(COMPARE, true);
    assert_eq!(matched["details"]["matched"], 5000);
    assert_eq!(matched["details"]["reference_version"], "fixture 1");
    assert_eq!(matched["details"]["sha256"], recorded["details"]["sha256"]);
    assert_eq!(matched["checks"]["proof"], "skipped");
    assert_eq!(matched["checks"]["speed"], "skipped");
}
#[test]
fn first_wrong_position_has_replay_command() {
    let project = Project::new();
    fs::write(
        project.0.join("in"),
        "{\"pos\":0}\n{\"pos\":1}\n{\"pos\":2}\n",
    )
    .unwrap();
    project.run(RECORD, true);
    let mismatch = project.run(&["compare", "out", "--", "sed", "s/:1/:9/"], false);
    assert_eq!(mismatch["checks"]["compatibility"], "failed");
    assert_eq!(mismatch["details"]["row"], 2);
    assert_eq!(mismatch["details"]["expected"]["pos"], 1);
    assert_eq!(mismatch["details"]["actual"]["pos"], 9);
    assert_eq!(mismatch["details"]["replay_argv"][1], "compare");
}
#[test]
fn refuses_overwrite_and_rejects_corruption_before_execution() {
    let project = Project::new();
    fs::write(project.0.join("in"), "true\n").unwrap();
    project.run(RECORD, true);
    project.run(RECORD, false);
    let path = project.0.join("out");
    let body = fs::read_to_string(&path).unwrap();
    fs::write(path, body.replace("true", "false")).unwrap();
    let err = project.run(&["compare", "out", "--", "not-an-adapter"], false);
    assert_eq!(err["details"]["error"], "recording checksum mismatch");
}
#[test]
fn rejects_empty_cases_missing_extra_invalid_or_crashed_responses() {
    let project = Project::new();
    fs::write(project.0.join("in"), "").unwrap();
    project.run(RECORD, false);
    fs::write(project.0.join("in"), "0\n1\n").unwrap();
    for command in [
        "cat >/dev/null",
        "head -n 1",
        "cat; echo 3",
        "echo invalid",
        "cat; exit 3",
    ] {
        project.run(&["record", "in", "out", "--", "sh", "-c", command], false);
        assert!(!project.0.join("out").exists());
    }
    project.run(RECORD, true);
    let result = project.run(&["compare", "out", "--", "sh", "-c", "cat; exit 5"], false);
    assert!(result["details"]["error"]
        .as_str()
        .unwrap()
        .contains("adapter exited"));
}
#[test]
fn speed_needs_a_positive_lower_bound_above_one() {
    let project = Project::new();
    for (report, ok) in [
        (r#"{"ratio":1.3,"lower95":1.1,"upper95":1.5}"#, true),
        (r#"{"ratio":1.3,"lower95":1,"upper95":1.5}"#, false),
        (r#"{"ratio":1.3,"lower95":1.4,"upper95":1.5}"#, true),
        (r#"{"ratio":0.9,"lower95":1.4,"upper95":1.5}"#, false),
        (r#"{"ratio":1.3,"lower95":1.6,"upper95":1.5}"#, false),
        (r#"{"ratio":1.3}"#, false),
        ("", false),
    ] {
        let result = project.run(&["benchmark", "--", "echo", report], ok);
        assert_eq!(
            result["checks"]["speed"],
            if ok { "passed" } else { "failed" }
        );
        assert_eq!(result["checks"]["compatibility"], "skipped");
    }
    project.run(&["benchmark", "--", "false"], false);
}
#[test]
fn refuses_bypass_build_options_and_unrelated_outputs() {
    use std::os::unix::fs::PermissionsExt;
    let project = Project::new();
    for args in [
        vec!["prove", "--", "true"],
        vec![
            "prove",
            "--",
            "bazel",
            "build",
            "//:x",
            "--output_groups=code",
        ],
        vec!["prove", "--", "bazel", "build", "//verify:io_kernel.dev"],
        vec!["prove", "--", "bazel", "build", "//:all"],
    ] {
        assert_eq!(project.run(&args, false)["checks"]["proof"], "failed");
    }
    let bazel = project.0.join("bazel");
    fs::write(&bazel, "#!/bin/sh\necho verify/other.typing\n").unwrap();
    fs::set_permissions(&bazel, fs::Permissions::from_mode(0o700)).unwrap();
    let args = ["prove", "--", "./bazel", "build", "//verify:io_kernel"];
    let err = project.run(&args, false);
    assert!(err["details"]["error"]
        .as_str()
        .unwrap()
        .contains("unchecked target"));
    fs::write(
        &bazel,
        "#!/bin/sh\n[ \"$1\" = cquery ] || exit 7\necho verify/io_kernel.typing\n",
    )
    .unwrap();
    let err = project.run(&args, false);
    assert!(err["details"]["error"]
        .as_str()
        .unwrap()
        .contains("proof build failed"));
}
#[test]
fn scaffold_never_replaces_existing_directory() {
    let project = Project::new();
    let folder = project.0.join("edited");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("manual"), "keep").unwrap();
    project.run(&["scaffold", "edited", "chigwell"], false);
    project.run(&["scaffold", "../invalid", "chigwell"], false);
    assert_eq!(fs::read_to_string(folder.join("manual")).unwrap(), "keep");
}
