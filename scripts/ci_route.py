"""Classify the full Git diff. A missing comparison requests every check."""
import os
from pathlib import Path, PurePosixPath
import subprocess


def publishing(path):
    return (
        path in {"site/public/index.html", "docs-site/astro.config.mjs"}
        or path.startswith("site/public/screens/") and path.endswith(".webp")
        or path.startswith("docs-site/src/content/docs/") and path.endswith((".md", ".mdx"))
        or path.startswith("docs-site/src/assets/") and path.endswith((".webp", ".png"))
        or path.startswith("docs-site/src/styles/") and path.endswith(".css")
    )


def classify(paths):
    if not paths:
        return dict(desktop=True, site=True, isolation=True, candidate=True, warm_only=False)
    full = [p for p in paths if not publishing(p)]
    # Limit exclusions to components whose changes cannot alter the sandbox.
    isolation = any(not p.startswith(("ui/", "docs-site/", "site/")) for p in full)
    site = any(p.startswith(("site/", "docs-site/", ".github/", "scripts/ci_"))
               or p == "Makefile" for p in paths)
    candidate = any(p.startswith((".github/", ".cargo/", "scripts/release", "crates/hotline-app/"))
                    or PurePosixPath(p).name in {"Cargo.toml", "Cargo.lock", "build.rs", "rust-toolchain.toml"}
                    for p in paths)
    # These test inputs are outside the shipped release build. Unknown inputs
    # must still compile in release mode even if the dependency cache hits.
    warm_only = all(p.startswith("ui/tests/") or (PurePosixPath(p).parent == PurePosixPath("scripts") and PurePosixPath(p).match("test_*.py"))
                    or (p.startswith("crates/") and len(p.split("/")) > 3 and p.split("/")[2] == "tests")
                    for p in full)
    return dict(desktop=bool(full), site=site, isolation=isolation, candidate=candidate, warm_only=warm_only)


def changed_paths(event, base, head, cwd=None):
    if event not in {"pull_request", "push"} or not base or not head:
        return []
    revision = base + ("..." if event == "pull_request" else "..") + head
    if not base.strip("0") or not head.strip("0"):
        return []
    diff = subprocess.run(["git", "diff", "--no-renames", "--name-only", "-z", revision, "--"],
                          cwd=cwd, stdout=subprocess.PIPE, check=False)
    return [os.fsdecode(p) for p in diff.stdout.split(b"\0") if p] if diff.returncode == 0 else []


if __name__ == "__main__":
    event = os.environ["GITHUB_EVENT_NAME"]
    paths = changed_paths(event, os.environ.get("BASE"), os.environ.get("HEAD"))
    proposed = classify(paths)
    selected = proposed.copy()
    selective = os.environ.get("SELECTIVE") == "true"
    if not selective:
        selected["desktop"] = True
    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as out:
        for job, run in selected.items():
            print(f"{job}={str(run).lower()}", file=out)
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a") as out:
        print("### Verification route", file=out)
        print(f"Compared {len(paths)} paths. Selective mode: {selective}.", file=out)
        if not paths:
            print("No complete nonempty comparison was available; running full verification.", file=out)
        print("| Job | Proposed | Selected |\n|---|---|---|", file=out)
        for job, run in selected.items():
            print(f"| {job} | {proposed[job]} | {run} |", file=out)
