# rattlex-anything

Record a stateful API once and replay each call against a [Rattlex](https://github.com/chigwell/rattlex) implementation. An external agent or a human writes the port. The CLI returns one JSON report per command and never calls an AI service.

The first consumer is [rattlex-io](https://github.com/chigwell/rattlex-io), a native port of Python's `io.BytesIO`. Each project supplies its own adapters and operations.

## Try it locally

Use stable Rust and Cargo on macOS or Linux. The example uses Python 3 and needs no Rattlex compiler.

```sh
cargo install --locked --path .
work=$(mktemp -d)
export RATTLEX_REFERENCE_VERSION="$(python3 -V)"
rattlex-anything record examples/cases.jsonl "$work/ref.jsonl" -- python3 examples/counter.py
rattlex-anything compare "$work/ref.jsonl" -- python3 examples/counter.py
rattlex-anything compare "$work/ref.jsonl" -- python3 examples/counter.py --wrong
```

The first replay checks the plumbing. The final command intentionally exits with code 1. At row 2, step 1, the candidate reports position 3 instead of 2. The report includes `input`, `expected`, `actual` and `replay_argv` under `details`. Rerun the whole trace to reproduce the state leading to the mismatch.

## Port a package

### Create a workspace

With [Cookiecutter](https://github.com/chigwell/cookiecutter-rattlex-package) 2.6.0 on PATH, run this from the parent directory.

```sh
rattlex-anything scaffold my_port my-github-account
```

The command uses the [pinned template](https://github.com/chigwell/cookiecutter-rattlex-package/tree/86635f10fb1d14146ff1888c602110a2743c7549) and runs its hooks. To work offline, supply a trusted local checkout as the third argument. The command refuses to overwrite an existing package. Examine the generated compiler pin, license and workflows before publishing. Replace the example code, specs, proofs and tests, including the sample rpack consumer.

### Record and compare

Pass the executable and arguments separately after `--`. Each adapter runs once and receives the complete sequence on stdin, one UTF-8 JSON value per line. Write exactly one JSON value per input on stdout, in the same order. Write diagnostics to stderr. Reset state explicitly on a new scenario. Capture errors as data when they are part of the API. Exit nonzero for a broken adapter.

For a byte-oriented adapter, one input and its observation might look like this.

```json
{"case":"overwrite","seed":379,"step":2,"object":1,"op":"write","args":["00ff"]}
```

```json
{"return":2,"position":2,"contents":"00ff","closed":false}
```

Use a lossless representation such as hex for binary data. Define error categories, handle identity and observable state in the adapter. JSON object field order is immaterial. Use unique keys and agree on number formatting. Include modified destination buffers for operations like `readinto`.

From the [rattlex-io](https://github.com/chigwell/rattlex-io) project root, after building its compatibility driver, run both suites.

```sh
work=$(mktemp -d)
export RATTLEX_REFERENCE_VERSION="$(python3 -V)"
for split in train heldout; do
    python3 compat/cases.py --split "$split" > "$work/$split.jsonl" || exit 1
    rattlex-anything record "$work/$split.jsonl" "$work/$split.trace" -- python3 compat/adapter.py reference || exit 1
    rattlex-anything compare "$work/$split.trace" -- python3 compat/adapter.py candidate .build/compat || exit 1
done
```

Record once per reference version with fresh output paths. Use training cases for development and a separate, previously unused set for acceptance. Replay compares all reported observations. Equality on this input set leaves behavior on other inputs open.

### Check contracts

Use the project's pinned Bazel and Rattlex toolchain on Linux x86-64 with AVX2. Supply one explicit library target.

```sh
rattlex-anything prove -- bazel build //verify:io_kernel
```

The CLI queries the configured target, checks that its excluded-module list is empty and requires its own `RattlexTyping` action output in the default files. It then runs a default-output build. Developer targets, code-only options and missing proof outputs fail the check. A passing report applies only to the contracts of the named target. Review the contracts against the intended specification and keep the proved implementation connected to the port.

### Check speed

Run a native benchmark driver that times the operations internally. Avoid recording, JSON decoding, startup and result validation inside the timed section. Use equivalent inputs, verify outputs and save raw times for both implementations on one host.

```sh
rattlex-anything benchmark -- python3 bench/run.py
```

Pass any required driver arguments after its name. The driver must exit zero on a valid run. Its last stdout line must be a JSON object with the point estimate and 95% interval, for example `{"ratio":1.09,"lower95":1.02,"upper95":1.16}`. These numbers illustrate the protocol. Use baseline time divided by candidate time. The CLI requires finite positive values, ordered confidence limits and both the estimate and lower limit strictly above 1. The driver owns sampling, statistics and verification of equivalent work. Save per-scenario losses alongside aggregate results.

## Reports and trust

Successful commands exit 0. Failures exit nonzero. Read `ok` and `checks` together. Each invocation only updates its own check and marks the others `skipped`. Neither recording nor scaffolding marks any check as passed. Preserve all reports with the tested source revision.

The `rattlex-anything/jsonl-v1` header stores the CLI version, reference argv, optional `RATTLEX_REFERENCE_VERSION`, SHA-256 of the original input file and count of steps. Each body line contains `input` and `expected`. The final line stores a SHA-256 of all preceding bytes including newlines. Replay checks that digest before invoking the caller-supplied command. Protect the original recording separately since anyone who can edit it can recompute the digest.

Use trusted commands, toolchains, templates and workspaces. No commands are read from recordings. The CLI runs local processes with your permissions, buffers a full sequence in memory and does not impose a timeout. Use an external timeout and bounded suites when automating. Keep secrets out of arguments, traces, environment labels and reports.

## Develop

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

The recording and replay workflow was inspired by [fatihuzuntas/rattle-anything](https://github.com/fatihuzuntas/rattle-anything/tree/2f3c4c4a40ce967c458a120169917e50ffdc7006). This implementation uses its own stateful protocol and Rattlex integration. The software is [MIT licensed](LICENSE).
