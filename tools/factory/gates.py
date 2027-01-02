"""Fixed acceptance commands. Tickets cannot supply shell commands or expected values."""
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import shutil


class Regression(ValueError):
    """A candidate can be repaired. Missing or changed inputs always block."""


def expect(ok, reason):
    if not ok:
        raise Regression(reason)


def check(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def digest(path):
    with path.open("rb") as handle:
        return hashlib.file_digest(handle, "sha256").hexdigest()


def snapshot(job, cwd, year):
    version = f"r{year % 100}-advanced"
    baseline = cwd / "reports/round16-structural-material" / version / "report.json"
    prior = json.loads(baseline.read_bytes())
    run = job.out / version
    run.mkdir()
    args = [str(job.source / ".venv/Scripts/python.exe"), "-B", "-m", "ifc_sqlite_verify",
            "--label", f"official-{year}-rst_advanced",
            "--out", str(run), "--reference-attribution", "profiles/reference-attribution-r23.json"]
    inputs = {}
    for kind, flag in (("ifc", "--ifc"), ("sqlite", "--db"), ("truth", "--truth")):
        item = prior["inputs"]["input_files"][kind]
        source = Path(item["path"])
        if os.environ.get("RVT_REPLAY_DIR"):
            source = Path(os.environ["RVT_REPLAY_DIR"]) / version / source.name
        check(digest(source) == item["sha256"], f"Stale input: {source}")
        copy = run / source.name
        shutil.copyfile(source, copy)
        inputs[kind] = item["sha256"]
        args.extend([flag, str(copy)])

    # Negative control: these historical static exports came from rvt-rs itself.
    static = Path(os.environ["RVT_STATIC_IFC"]) / f"Revit{year}/rst_advanced_sample_project/model.ifc"
    control = run / "control.ifc"
    shutil.copyfile(static, control)
    fingerprint = digest(control)
    return prior, inputs, fingerprint, args + ["--reference-ifc", str(control)]


def prepare_inputs(job):
    if job.task["gate"] == "rust":
        return {}
    cwd = job.repo / "tools/rvt-rs-verify"
    return {year: snapshot(job, cwd, year) for year in (2023, 2019, 2020)}


def replay(job, cwd, year):
    prior, inputs, fingerprint, args = job.snapshots[year]
    version = f"r{year % 100}-advanced"
    run = job.out / (job.prefix + version)
    args = args.copy()
    args[args.index("--out") + 1] = str(run)
    try:
        job.run(args, version, cwd=cwd)
    except ValueError as exc:
        log = job.out / (job.prefix + version + ".log")
        if not log.exists():
            raise
        raise Regression(str(exc) + log.read_text(encoding="utf8", errors="replace")[-2000:]) from exc
    finally:
        # Evidence drift takes precedence even if the verifier process failed.
        for kind, flag in (("ifc", "--ifc"), ("sqlite", "--db"), ("truth", "--truth")):
            check(digest(Path(args[args.index(flag) + 1])) == inputs[kind], "Verification input changed")
        check(digest(Path(args[-1])) == fingerprint, "Static control changed")
    actual = json.loads((run / "report.json").read_bytes())
    summary = actual["summary"]
    for kind, expected in inputs.items():
        check(actual["inputs"]["input_files"][kind]["sha256"] == expected, f"{kind} drift")

    def issues(report):
        return Counter((i["code"], i["severity"]) for i in report["issues"])

    expect(issues(prior) == issues(actual), f"{version}: raw issues or severity changed")
    expected = {"material_sets_equal": 690, "material_sets_mismatched": 217,
                "api_truth_material_mismatch_elements": 0, "reference_attribution_confirmed_rules": 0}
    for key, value in expected.items():
        expect(summary[key] == value, f"{version}: unexpected {key}")
    block = actual["reference_attribution"]
    origin = block["reference_origin"]
    check(origin["sha256"] == fingerprint and "rvt-rs" in origin["reason"]
          and "rvt-rs" in origin["preprocessor"], "Self-comparison not recognized")
    codes = {"material_assignment_mismatch", "material_name_gap", "ifc_duplicate_tags"}
    expect(Counter(a["code"] for a in block["applied"]) == Counter(codes if year == 2023 else ())
          and summary["reference_attribution_needs_review_rules"] == len(block["applied"])
          and all(a["classification"] == "needs_review" for a in block["applied"]),
          f"{version}: unexpected labels or attribution")
    if year == 2023:
        expect([item["code"] for item in block["unmatched"]] == ["ifc_approximation_body_bbox_diff"],
              "Historical bbox signature must remain unmatched")
    return dict(year=year, inputs=inputs, control=fingerprint, issues=len(actual["issues"]),
                review=len(block["applied"]), **expected)


def check_format(job):
    # cargo fmt --all expands all 516 probe targets to absolute paths,
    # exceeding CreateProcessW's 32,767 UTF-16 code units on this checkout.
    workspace = json.loads(job.run(["cargo", "metadata", "--format-version", "1", "--no-deps"],
                                   "metadata"))
    for package in workspace["packages"]:
        root = Path(package["manifest_path"]).parent
        targets = sorted({os.path.relpath(t["src_path"], root) for t in package["targets"]})
        # Keep a batch below half the Windows limit even with quoting.
        while targets:
            batch = []
            size = 0
            while targets and size < 16000:
                name = targets.pop()
                size += len(name.encode("utf-16-le")) // 2 + 3
                batch.append(name)
            job.run(["rustfmt", "--edition", package["edition"], "--check", *batch],
                    "fmt", cwd=root)


def verify(job):
    if job.task["gate"] == "rust":
        check_format(job)
        job.run(["cargo", "clippy", "--all-targets", "--all-features", "--", "-D", "warnings"], "clippy")
        job.run([os.environ.get("GIT_BASH", "bash"), "tools/ci/verify-real-files.sh",
                 "--profile", "ci"], "real-files")
        return {"local": "fmt, clippy, available real-file targets", "Measure": "pending upstream"}

    cwd = job.repo / "tools/rvt-rs-verify"
    python = str(job.source / ".venv/Scripts/python.exe")
    log = job.run([python, "-B", "-m", "pytest", "tests", "-q"], "pytest", cwd=cwd)
    result = re.search(r"(?m)^(\d+) passed(?:, \d+ warnings?)? in ", log)
    expect(result and int(result[1]) >= 38, "Verifier tests missing, skipped or incomplete")
    with ThreadPoolExecutor(max_workers=len(job.snapshots)) as workers:
        runs = [workers.submit(replay, job, cwd, year) for year in job.snapshots]
    # All workers have joined. A repairable regression cannot mask a blocked
    # sibling, regardless of submission order.
    for run in runs:
        error = run.exception()
        if error is not None and not isinstance(error, Regression):
            raise error
    return {"pytest": int(result[1]), "replay": [run.result() for run in runs]}
