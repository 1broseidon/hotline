import io
import os
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

from flaky_tests import flaky, main

# The shape nextest 0.9.152 writes for the `ci` profile: a passing test, one
# that passed on its retry, one that failed both attempts, and a plain failure.
REPORT = """<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="4" failures="2" errors="0" uuid="x" timestamp="2026-12-01T00:00:00Z" time="3.0">
  <testsuite name="hotline-voice" tests="2" disabled="0" errors="0" failures="0">
    <testcase name="steady" classname="hotline-voice" timestamp="2026-12-01T00:00:00Z" time="0.1"/>
    <testcase name="voice::acknowledge::a_teammate_working_in_silence_is_heard_saying_what_it_is_doing" classname="hotline-voice" timestamp="2026-12-01T00:00:00Z" time="1.2">
      <flakyFailure timestamp="2026-12-01T00:00:00Z" time="1.1" type="test failure">
        <system-out>said too late</system-out>
      </flakyFailure>
    </testcase>
  </testsuite>
  <testsuite name="hotline-core::integration" tests="2" disabled="0" errors="0" failures="2">
    <testcase name="broken" classname="hotline-core::integration" timestamp="2026-12-01T00:00:00Z" time="0.2">
      <failure type="test failure"/>
      <rerunFailure timestamp="2026-12-01T00:00:00Z" time="0.2" type="test failure"/>
    </testcase>
    <testcase name="plain" classname="hotline-core::integration" timestamp="2026-12-01T00:00:00Z" time="0.2">
      <failure type="test failure"/>
    </testcase>
  </testsuite>
</testsuites>
"""


class FlakyTests(unittest.TestCase):
    def test_only_a_test_that_passed_on_its_retry_is_flaky(self):
        self.assertEqual(flaky(REPORT), [(
            "hotline-voice",
            "voice::acknowledge::a_teammate_working_in_silence_is_heard_saying_what_it_is_doing",
            1,
        )])

    def test_each_flaky_test_is_an_annotation_and_a_summary_row_and_the_step_passes(self):
        with tempfile.TemporaryDirectory() as folder:
            report = Path(folder) / "junit.xml"
            report.write_text(REPORT, encoding="utf-8")
            summary = Path(folder) / "summary.md"
            said = io.StringIO()
            with mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": str(summary), "RUNNER_OS": "Windows"}), \
                    redirect_stdout(said):
                self.assertEqual(main(["flaky_tests.py", str(report)]), 0)
            self.assertEqual(said.getvalue().splitlines(), [
                "::warning title=Flaky test::hotline-voice "
                "voice::acknowledge::a_teammate_working_in_silence_is_heard_saying_what_it_is_doing "
                "failed 1 time(s), then passed on its retry",
            ])
            written = summary.read_text(encoding="utf-8")
            self.assertIn("### Flaky tests on Windows", written)
            self.assertIn("| `hotline-voice` | `voice::acknowledge::a_teammate_working_in_silence_is_heard_saying_what_it_is_doing` | 1 |", written)
            self.assertNotIn("broken", written)

    def test_no_report_or_no_flake_says_so_and_passes(self):
        with tempfile.TemporaryDirectory() as folder:
            said = io.StringIO()
            with redirect_stdout(said):
                self.assertEqual(main(["flaky_tests.py", str(Path(folder) / "missing.xml")]), 0)
            self.assertIn("no test ran", said.getvalue())
            clean = Path(folder) / "junit.xml"
            clean.write_text('<testsuites><testsuite name="a"><testcase name="t" classname="a"/></testsuite></testsuites>')
            said = io.StringIO()
            with redirect_stdout(said):
                self.assertEqual(main(["flaky_tests.py", str(clean)]), 0)
            self.assertEqual(said.getvalue().strip(), "No flaky tests.")


if __name__ == "__main__":
    unittest.main()
