from pathlib import Path
import subprocess
import tempfile
import unittest

from ci_route import changed_paths, classify


class Routes(unittest.TestCase):
    def test_docs_and_screenshot_changes_take_the_publishing_route(self):
        route = classify(["docs-site/src/content/docs/setup/start.mdx", "site/public/screens/desk.webp"])
        self.assertEqual(route, dict(desktop=False, site=True, isolation=False, candidate=False, warm_only=True))

    def test_installer_mixed_and_unknown_paths_keep_native_checks(self):
        for paths in (["site/public/install"], ["site/public/index.html", "Cargo.lock"], ["new-file"]):
            with self.subTest(paths=paths):
                self.assertTrue(classify(paths)["desktop"])
        self.assertTrue(classify(["site/public/index.html", "Cargo.lock"])["site"])
        self.assertTrue(classify(["new-file"])["isolation"])
        self.assertFalse(classify([])["warm_only"])
        self.assertTrue(classify(["ui/tests/window.test.ts"])["warm_only"])
        self.assertFalse(classify(["ui/tests/window.test.ts", "ui/src/plan.ts"])["warm_only"])

    def test_both_ends_of_renames_and_deleted_files_are_classified(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            def git(*args):
                return subprocess.check_output(["git", "-C", str(root), *args], text=True).strip()
            git("init", "-q")
            old = root / "source.rs"
            old.write_text("source")
            (root / "removed.rs").write_text("removed")
            git("add", ".")
            def commit():
                git("-c", "user.name=CI", "-c", "user.email=ci@example.invalid", "commit", "-qm", "fixture")
                return git("rev-parse", "HEAD")
            base = commit()
            (root / "site/public").mkdir(parents=True)
            old.rename(root / "site/public/index.html")
            (root / "removed.rs").unlink()
            git("add", "-A")
            head = commit()
            for event in ("pull_request", "push"):
                paths = changed_paths(event, base, head, cwd=root)
                self.assertEqual(set(paths), {"source.rs", "removed.rs", "site/public/index.html"})
                self.assertTrue(classify(paths)["desktop"])
            self.assertEqual(classify(changed_paths("push", "0" * 40, head, cwd=root)), classify([]))
