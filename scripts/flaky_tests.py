#!/usr/bin/env python3
"""Name every test that failed and then passed on its retry, so a flake is never silent.

CI runs the Rust tests under nextest's `ci` profile (`.config/nextest.toml`),
which retries a failed test once. That retry is not there to turn a red run
green: it is how nextest tells a flaky test from a broken one. A test that
passes on its retry leaves the job green, and nextest writes it into the JUnit
report as a passing `<testcase>` carrying a `<flakyFailure>` (or `<flakyError>`)
for the attempt that failed. This reads that report and says each one by name:
a `::warning::` annotation on the run, and a table in the job's summary.

It never fails the step. A test that failed both times already failed the job;
a report that is missing (the build failed before any test ran) is said and
left at that.

    python3 scripts/flaky_tests.py target/nextest/ci/junit.xml
"""
import os
import sys
import xml.etree.ElementTree as ElementTree
from pathlib import Path

FLAKY = ("flakyFailure", "flakyError")


def flaky(report: str) -> list[tuple[str, str, int]]:
    """Each flaky test in a nextest JUnit report: its binary, its name, and how many attempts failed."""
    found = []
    for case in ElementTree.fromstring(report).iter("testcase"):
        failed = sum(1 for child in case if child.tag in FLAKY)
        if failed:
            found.append((case.get("classname", ""), case.get("name", ""), failed))
    return found


def escape(text: str) -> str:
    """A workflow command's message, as GitHub reads it back."""
    return text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


def summary(tests: list[tuple[str, str, int]], where: str) -> str:
    lines = [
        f"### Flaky tests on {where}",
        "",
        "Each failed and then passed on its retry. The job is green; the flake is not fixed. "
        "Rerun one alone with `cargo nextest run -E 'test(=NAME)'` and fix it at its cause.",
        "",
        "| Binary | Test | Failed attempts |",
        "| --- | --- | --- |",
    ]
    lines += [f"| `{binary}` | `{name}` | {failed} |" for binary, name, failed in tests]
    return "\n".join(lines) + "\n"


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print("usage: flaky_tests.py <junit.xml>", file=sys.stderr)
        return 0
    path = Path(argv[1])
    if not path.is_file():
        print(f"No test report at {path}: no test ran, so none was flaky.")
        return 0
    tests = flaky(path.read_text(encoding="utf-8"))
    if not tests:
        print("No flaky tests.")
        return 0
    where = os.environ.get("RUNNER_OS", "this runner")
    for binary, name, failed in tests:
        print(f"::warning title=Flaky test::{escape(f'{binary} {name} failed {failed} time(s), then passed on its retry')}")
    written = os.environ.get("GITHUB_STEP_SUMMARY")
    if written:
        with open(written, "a", encoding="utf-8") as out:
            out.write(summary(tests, where))
    else:
        print(summary(tests, where))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
