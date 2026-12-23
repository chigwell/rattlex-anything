//! Trusted local subprocesses only. Commands in recordings are never executed.
mod checks;
mod trace;

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    env,
    path::Path,
    process::{Command, ExitCode},
};

const HELP: &str = "rattlex-anything
  record CASES.jsonl TRACE.jsonl -- REFERENCE [ARGS...]
  compare TRACE.jsonl -- CANDIDATE [ARGS...]
  prove -- bazel build //package:library
  benchmark -- DRIVER [ARGS...]
  scaffold NAME OWNER [LOCAL_TEMPLATE]

Adapters consume and produce one JSON value per step on standard I/O.
Use a fresh TRACE path. Set RATTLEX_REFERENCE_VERSION to label the oracle.
A benchmark driver's last stdout line must contain ratio, lower95, upper95.
See README.md for the recording format and trust boundaries.";

const TEMPLATE_PIN: &str = "86635f10fb1d14146ff1888c602110a2743c7549";

fn scaffold(args: &[String]) -> Result<Value> {
    ensure!(
        (2..=3).contains(&args.len()),
        "expected NAME OWNER [LOCAL_TEMPLATE]"
    );
    let (name, owner) = (&args[0], &args[1]);
    ensure!(
        name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_'),
        "invalid package name"
    );
    ensure!(
        !owner.is_empty()
            && owner
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-'),
        "invalid owner"
    );
    ensure!(
        !Path::new(name).try_exists()?,
        "destination already exists, refusing to overwrite: {name}"
    );
    let mut cookie = Command::new("cookiecutter");
    cookie.args(["--no-input", "--default-config"]);
    if let Some(dir) = args.get(2) {
        cookie.arg(
            Path::new(dir)
                .canonicalize()
                .context("local template path")?,
        );
    } else {
        cookie.args([
            "--checkout",
            TEMPLATE_PIN,
            "https://github.com/chigwell/cookiecutter-rattlex-package.git",
        ]);
    }
    let status = cookie
        .arg(format!("project_slug={name}"))
        .arg(format!("github_owner={owner}"))
        .stdout(std::io::stderr())
        .status()
        .context("launch Cookiecutter 2.6.0")?;
    ensure!(status.success(), "Cookiecutter exited with {status}");
    for file in [
        "rattle.toml",
        "BUILD.bazel",
        "src/lib.rt",
        "src/tests.rt",
        "specs/Lib.antt",
        "proofs/Lib.antt",
        "examples/consumer/rattle.toml",
    ] {
        ensure!(
            Path::new(name).join(file).is_file(),
            "incomplete template, missing {file}"
        );
    }
    Ok(json!({"path": name}))
}

fn run(args: &[String]) -> Result<Value> {
    let (command, rest) = args.split_first().context("missing command")?;
    if command == "scaffold" {
        return scaffold(rest);
    }
    let separator = rest
        .iter()
        .position(|arg| arg == "--")
        .context("expected -- before command")?;
    let (files, adapter) = (&rest[..separator], &rest[separator + 1..]);
    ensure!(!adapter.is_empty(), "empty command");
    match (command.as_str(), files) {
        ("record", [inputs, path]) => trace::record(inputs, path, adapter),
        ("compare", [path]) => trace::compare(path, adapter),
        ("prove", []) => checks::prove(adapter),
        ("benchmark", []) => checks::benchmark(adapter),
        _ => bail!("invalid arguments, run rattlex-anything --help"),
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("unknown");
    match command {
        "--help" | "-h" => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        "--version" | "-V" => {
            println!("rattlex-anything {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let mut status = json!({"compatibility":"skipped","proof":"skipped","speed":"skipped"});
    let (details, success) = match run(&args) {
        Ok(details) => {
            let success = details.get("failure").is_none();
            (details, success)
        }
        Err(err) => (json!({"error":format!("{err:#}")}), false),
    };
    if let Some(key) = match command {
        "compare" => Some("compatibility"),
        "prove" => Some("proof"),
        "benchmark" => Some("speed"),
        _ => None,
    } {
        status[key] = json!(if success { "passed" } else { "failed" });
    }
    println!(
        "{}",
        json!({"command":command, "ok":success,"checks":status,"details":details})
    );
    if success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
