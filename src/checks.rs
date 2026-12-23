use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    io,
    path::Path,
    process::{Command, Stdio},
};

// The executable, workspace and analyzer are trusted. Restrict the invocation
// so code-only builds and developer targets cannot be mistaken for proofs.
pub fn prove(argv: &[String]) -> Result<Value> {
    ensure!(
        argv.len() == 3
            && matches!(
                Path::new(&argv[0]).file_name().and_then(|s| s.to_str()),
                Some("bazel" | "bazelisk")
            )
            && argv[1] == "build",
        "expected bazel build //package:library"
    );
    let label = &argv[2];
    let (package, target) = label
        .strip_prefix("//")
        .and_then(|s| s.split_once(':'))
        .context("expected //package:library")?;
    let valid = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    };
    ensure!(
        (package.is_empty() || package.split('/').all(valid))
            && valid(target)
            && !matches!(target, "all" | "all-targets"),
        "expected one Rattlex library label"
    );
    // Bazel's attr() renders an empty string list as []. Only a checked
    // Rattlex library includes its own .typing file in the default outputs.
    let query = format!(r#"attr("unproved", "^..$", {label})"#);
    let expression = "--starlark:expr=' '.join([f.short_path for a in target.actions \
                      if a.mnemonic == 'RattlexTyping' for f in a.outputs.to_list() \
                      if f in target.files.to_list()])";
    let output = Command::new(&argv[0])
        .args(["cquery", &query, "--output=starlark", expression])
        .stderr(Stdio::inherit())
        .output()
        .context("query proof outputs")?;
    ensure!(
        output.status.success(),
        "Bazel cquery failed: {}",
        output.status
    );
    let path = Path::new(package).join(format!("{target}.typing"));
    ensure!(
        std::str::from_utf8(&output.stdout)?
            .lines()
            .any(|s| Path::new(s) == path),
        "unchecked target {label}: expected default proof output {} with no excluded modules",
        path.display()
    );
    let status = Command::new(&argv[0])
        .args(["build", label, "--build", "--output_groups=default"])
        .stdout(io::stderr())
        .status()
        .context("start proof build")?;
    ensure!(status.success(), "proof build failed: {status}");
    Ok(json!({"checked_target":label}))
}

pub fn benchmark(argv: &[String]) -> Result<Value> {
    let output = Command::new(&argv[0])
        .args(&argv[1..])
        .stderr(Stdio::inherit())
        .output()
        .context("start benchmark")?;
    ensure!(
        output.status.success(),
        "benchmark exited with {}",
        output.status
    );
    let line = std::str::from_utf8(&output.stdout)?
        .lines()
        .last()
        .context("empty benchmark output")?;
    let summary: Value =
        serde_json::from_str(line).context("expected JSON on last benchmark line")?;
    let number = |key: &str| {
        summary[key]
            .as_f64()
            .filter(|x| x.is_finite() && *x > 0.0)
            .with_context(|| format!("missing or invalid positive {key}"))
    };
    let (ratio, low, high) = (number("ratio")?, number("lower95")?, number("upper95")?);
    // A skewed bootstrap interval need not contain the point estimate.
    ensure!(low <= high, "invalid confidence interval");
    if low <= 1.0 || ratio <= 1.0 {
        return Ok(json!({"summary": summary, "failure":"speed threshold not reached"}));
    }
    Ok(json!({"summary":summary}))
}
