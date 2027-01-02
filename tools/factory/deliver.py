"""Promote a reviewed local run to a new branch in its source repository."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

from factory import ROOT, require, validate


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path)
    parser.add_argument("branch", help="New fix/, feat/ or review/ branch")
    parser.add_argument("subject", help="Commit subject")
    args = parser.parse_args()
    require(re.fullmatch(r"(fix|feat|review)/[a-z0-9][a-z0-9_-]*", args.branch), "Invalid branch")
    run = args.run.resolve()
    report = json.loads((run / "report.json").read_bytes())
    require(report["status"] == "awaiting_local_review", "Run did not pass")
    validate(report["task"])
    manifest = json.loads((run / "handoff.json").read_bytes())
    verified, review, final = [event for event in report["events"]
                               if event["stage"] in {"verified", "reviewed", "awaiting_local_review"}][-3:]
    require([e["stage"] for e in [verified, review, final]] ==
            ["verified", "reviewed", "awaiting_local_review"] and review["review"]["verdict"] == "pass",
            "Missing verification or independent review")
    base = report["base"]
    patch = (run / manifest["patch"]).resolve()
    require(patch.parent == run and final["patch"] == patch.name and
            re.fullmatch(r"[0-9a-f]{40}", base) and base == manifest["base"] == final["base"],
            "Invalid handoff")
    payload = patch.read_bytes()
    digest = hashlib.sha256(payload).hexdigest()
    require(digest == manifest["sha256"] == verified["sha256"] == review["sha256"] == final["sha256"],
            "Patch differs from reviewed bytes")
    source = ROOT if report["task"]["target"] == "rvt" else Path(os.environ["YUNCHENG_ROOT"]).resolve()
    env = os.environ.copy()
    for key in ("GIT_INDEX_FILE", "GIT_WORK_TREE", "GIT_DIR"):
        env.pop(key, None)

    def git(*cmd, data=None):
        return subprocess.check_output(["git", *cmd], cwd=source, env=env, input=data).decode().strip()

    require(git("rev-parse", "HEAD") == base, "Source HEAD moved. Reverify on the new base.")
    with tempfile.TemporaryDirectory(dir=run) as scratch:
        env["GIT_INDEX_FILE"] = str(Path(scratch) / "index")
        git("read-tree", base)
        git("apply", "--cached", "--binary", "-", data=payload)
        git("diff", "--cached", "--check", base)
        paths = git("diff", "--cached", "--name-only", "--no-renames", "-z", base).rstrip("\0")
        require(paths and set(paths.split("\0")) <= set(report["task"]["paths"]), "Unexpected paths")
        tree = git("write-tree")
        reviewed = subprocess.check_output(["git", "write-tree"], cwd=run / "repo",
                                           env={k: v for k, v in env.items() if k != "GIT_INDEX_FILE"})
        require(tree == reviewed.decode().strip(), "Replay differs from reviewed index")
        message = f"{args.subject}\n\nReviewed patch SHA-256 {digest}\n"
        commit = git("commit-tree", tree, "-p", base, data=message.encode("utf8"))
        git("update-ref", "refs/heads/" + args.branch, commit, "0" * 40)
        print(args.branch, commit)


if __name__ == "__main__":
    main()
