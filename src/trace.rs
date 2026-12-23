use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Write,
    process::{Command, Stdio},
    thread,
};

const FORMAT: &str = "rattlex-anything/jsonl-v1";

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn json_lines(bytes: &[u8], source: &str) -> Result<Vec<Value>> {
    let text = std::str::from_utf8(bytes).with_context(|| format!("non-UTF8 {source}"))?;
    ensure!(!text.is_empty(), "empty {source}");
    text.lines()
        .enumerate()
        .map(|(i, s)| {
            serde_json::from_str(s)
                .with_context(|| format!("invalid JSON in {source} line {}", i + 1))
        })
        .collect()
}

fn execute(argv: &[String], inputs: &[Value]) -> Result<Vec<Value>> {
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| format!("start adapter {}", argv[0]))?;
    // The adapter may emit a response before consuming the rest of stdin.
    // Drain stdout concurrently, even for cases larger than a pipe buffer.
    let mut stdin = child.stdin.take().context("missing adapter input pipe")?;
    let output = thread::scope(|scope| {
        let writer = scope.spawn(move || {
            for step in inputs {
                writeln!(stdin, "{step}")?;
            }
            std::io::Result::Ok(())
        });
        let result = child.wait_with_output()?;
        let wrote = writer
            .join()
            .map_err(|_| anyhow::anyhow!("adapter writer panicked"))?;
        ensure!(
            result.status.success(),
            "adapter exited with {}",
            result.status
        );
        wrote.context("write adapter input")?;
        Ok::<_, anyhow::Error>(result.stdout)
    })?;
    let actual = json_lines(&output, "adapter output")?;
    ensure!(
        actual.len() == inputs.len(),
        "adapter returned {} rows for {} steps",
        actual.len(),
        inputs.len()
    );
    Ok(actual)
}

pub fn record(cases: &str, path: &str, argv: &[String]) -> Result<Value> {
    ensure!(
        !std::path::Path::new(path).try_exists()?,
        "refusing to replace {path}"
    );
    let raw = fs::read(cases).context("read input cases")?;
    let inputs = json_lines(&raw, "input")?;
    let outputs = execute(argv, &inputs)?;
    let header = json!({
        "format": FORMAT, "cli": env!("CARGO_PKG_VERSION"),
        "reference": argv,
        "reference_version": env::var("RATTLEX_REFERENCE_VERSION").ok(),
        "cases_sha256": digest(&raw), "steps": inputs.len(),
    });
    let mut bytes = Vec::new();
    writeln!(bytes, "{header}")?;
    for (input, expected) in inputs.iter().zip(outputs) {
        writeln!(bytes, "{}", json!({"input":input,"expected":expected}))?;
    }
    let checksum = digest(&bytes);
    writeln!(bytes, "{}", json!({"sha256":checksum}))?;
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .context("create new recording")?;
    out.write_all(&bytes)?;
    out.sync_all()?;
    Ok(json!({"recording":path,"steps":inputs.len(),"sha256":checksum}))
}

pub fn compare(path: &str, argv: &[String]) -> Result<Value> {
    let trace = fs::read_to_string(path).context("read recording")?;
    let (payload, footer) = trace
        .strip_suffix('\n')
        .and_then(|s| s.rsplit_once('\n'))
        .context("missing recording checksum")?;
    let signature: Value = serde_json::from_str(footer).context("invalid recording footer")?;
    let checksum = digest(&trace.as_bytes()[..payload.len() + 1]);
    ensure!(
        signature["sha256"] == checksum,
        "recording checksum mismatch"
    );
    let rows = json_lines(payload.as_bytes(), "recording")?;
    let (header, steps) = rows.split_first().context("missing header")?;
    ensure!(header["format"] == FORMAT, "unsupported recording format");
    ensure!(
        !steps.is_empty() && header["steps"] == steps.len(),
        "recording step count mismatch"
    );
    let mut inputs = Vec::with_capacity(steps.len());
    for step in steps {
        ensure!(step.get("expected").is_some(), "missing expected result");
        inputs.push(step.get("input").context("missing recorded input")?.clone());
    }
    let actual = execute(argv, &inputs)?;
    for (i, (step, result)) in steps.iter().zip(actual).enumerate() {
        if result != step["expected"] {
            let replay: Vec<_> = env::args().collect();
            return Ok(json!({
                "failure":"different result", "row":i+1, "input":step["input"],
                "expected":step["expected"], "actual":result, "replay_argv":replay,
                "sha256":checksum,
            }));
        }
    }
    Ok(
        json!({"matched":steps.len(),"sha256":checksum,"reference_version":header["reference_version"]}),
    )
}
