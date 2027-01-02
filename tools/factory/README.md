# Local RVT factory

Run one trusted ticket per Windows PowerShell invocation from the repository
root. This port of the local ACadSharp workflow keeps the source checkout
and the verifier checkout separate. It does not start Revit. Use previously
exported SQLite, API truth and IFC inputs for the reference-origin job.

## Requirements

Use Python 3.11+, Git for Windows and authenticated Codex and DeepSeek
Harness CLIs. See [factory.json](factory.json) for launch arguments, worker
count, time budget and repair limit. In the configured sources workspace the
Codex CLI reads model choices from the user's pstack role table. DeepSeek
uses a per-invocation overlay. Models receive the ticket and may read local
repository content. Use only approved data and trusted repositories.
Isolation prevents accidental edits to the original checkout. It does not
provide OS-level protection from malicious code.

## Run

```powershell
$env:YUNCHENG_ROOT = (Resolve-Path ../YunchengExport4Revit).Path
$env:RVT_STATIC_IFC = (Resolve-Path exports/official-samples/static-ifc).Path
python -B tools/factory/factory.py tools/factory/pilot.json
```

The [pilot](pilot.json) targets the external Yuncheng verifier. Its pre-fix
base is `5336a268857ce74c2e3daef6457d0f2c0c65adbe`. Use a local checkout at
that revision with a working .venv containing pytest and IfcOpenShell.
The gate reads the three round16-structural-material advanced report
manifests. Set RVT_REPLAY_DIR to relocate inputs under r19-advanced,
r20-advanced and r23-advanced using the original basenames. All nine
digests must match. Static controls live under
`Revit<year>/rst_advanced_sample_project/model.ifc` in RVT_STATIC_IFC.

A handoff skips initial implementation and checks the entire supplied patch.
Use a UTF-8 JSON object with `base` (full source HEAD), `patch` (sibling
filename) and `sha256` (lowercase digest of a git diff --binary patch).

```powershell
python -B tools/factory/factory.py tools/factory/pilot.json --handoff .factory-run/pilot.json
```

To create a Rust ticket, set target to `rvt`, gate to `rust`, and give
a specific goal, reproducible accept criteria and exact paths under src,
tests, probes/examples or docs. The Rust lane runs fmt, clippy and the
repository real-file script with the ci profile. Set GIT_BASH if bash
resolves to WSL. Supply corpus environment variables for required data.
A local pass covers available targets only. Follow AGENTS.md for the
unfiltered Measure run before merging changes to src or gate files.
Natural-language criteria guide review. Add executable checks for new
behavior before treating a new ticket as validated.

## Evidence and delivery

1. The first output line gives the private .factory-run directory. Keep it
   local. Each run clones committed HEAD without remotes, reserves edit
   paths and a worker slot, and checks any handoff before planning.
2. Codex plans and independently reviews. Production code and complex
   changes go to Codex. Small, simple tickets go to DeepSeek. Codex can
   repair once after a test or review rejection.
3. The pilot reruns the verifier suite and all three real datasets. Each
   must preserve 690 equal and 217 different material sets, issue codes
   and severities. Static controls are rvt-rs outputs and must never count
   as independent evidence. R23 must annotate both material issues and
   duplicate Tags for review. R19 and R20 have no matching R23 rules.
4. Inspect report.json, logs, numbered patches and review text. Only
   `awaiting_local_review` produces a reusable handoff.json. A blocked run
   returns nonzero. After inspecting the evidence, create a new local
   branch from the reviewed bytes using a temporary index.

```powershell
python -B tools/factory/deliver.py .factory-run/<run> fix/verify-reference-origin "fix(verify) require independent IFC evidence"
```

The delivery step never changes the current branch or pushes. Publish the
named branch to your own remote after review. Leave upstream merging to
maintainers. Retain the run directory for audit and remove it manually
when no longer needed.
