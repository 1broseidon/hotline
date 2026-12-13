import json
from pathlib import Path
import tempfile
import unittest

from prune_target_cache import collect_live, extract_live_hashes, merge_live, prune_target


def artifact(filenames=None, executable=None, out_dir=None):
    payload = {"reason": "compiler-artifact"}
    if filenames is not None:
        payload["filenames"] = filenames
    if executable is not None:
        payload["executable"] = executable
    if out_dir is not None:
        payload["reason"] = "build-script-executed"
        payload["out_dir"] = out_dir
    return json.dumps(payload)


class PruneTargetCacheTests(unittest.TestCase):
    def test_extract_live_hashes_handles_unix_and_windows_paths(self):
        with tempfile.TemporaryDirectory() as tmp:
            tdir = Path(tmp) / "target"
            tdir.mkdir()
            resolved = tdir.resolve()
            unix_lib = f"{resolved}/debug/build/tokio/0123456789abcdef/out/libtokio.rlib"
            unix_bs = f"{resolved}/x86_64-unknown-linux-gnu/release/build/aws-lc-sys/fedcba9876543210/out"
            win_like = str(resolved).replace("/", "\\") + "\\x86_64-pc-windows-msvc\\release\\build\\ring\\aaaaaaaaaaaaaaaa\\out\\libring.rlib"
            stream = "\n".join([
                "not json",
                artifact(filenames=[unix_lib]),
                artifact(out_dir=unix_bs),
                artifact(filenames=[win_like]),
            ])
            live = extract_live_hashes(stream, tdir)
            self.assertEqual(live["debug"]["tokio"], {"0123456789abcdef"})
            self.assertEqual(live["x86_64-unknown-linux-gnu/release"]["aws-lc-sys"], {"fedcba9876543210"})
            self.assertEqual(live["x86_64-pc-windows-msvc/release"]["ring"], {"aaaaaaaaaaaaaaaa"})

    def test_prune_removes_stale_hashes_and_sherpa_while_keeping_live_and_non_hashes(self):
        with tempfile.TemporaryDirectory() as tmp:
            tdir = Path(tmp) / "target"
            live_dir = tdir / "debug" / "build" / "tokio" / "0123456789abcdef" / "out"
            stale_dir = tdir / "debug" / "build" / "tokio" / "deadbeefdeadbeef" / "out"
            non_hash = tdir / "debug" / "build" / "tokio" / "notes"
            removed_dep = tdir / "debug" / "build" / "old-dep" / "1111111111111111" / "out"
            sherpa_pkg = tdir / "debug" / "build" / "sherpa-onnx-sys" / "2222222222222222" / "out"
            prebuilt = tdir / "sherpa-onnx-prebuilt" / "lib"
            nextest = tdir / "nextest" / "ci"

            for path in (live_dir, stale_dir, non_hash, removed_dep, sherpa_pkg, prebuilt, nextest):
                path.mkdir(parents=True)
                (path / "file.bin").write_bytes(b"x" * 100)

            live = {"debug": {"tokio": {"0123456789abcdef"}}}
            hashes, other, freed = prune_target(tdir, live)

            self.assertEqual(hashes, 2)
            self.assertEqual(other, 3)  # sherpa-onnx-prebuilt, nextest, sherpa-onnx-sys
            self.assertEqual(freed, 500)
            self.assertTrue(live_dir.exists())
            self.assertTrue(non_hash.exists())
            self.assertFalse(stale_dir.exists())
            self.assertFalse((tdir / "debug" / "build" / "old-dep").exists())
            self.assertFalse((tdir / "debug" / "build" / "sherpa-onnx-sys").exists())
            self.assertFalse((tdir / "sherpa-onnx-prebuilt").exists())
            self.assertFalse((tdir / "nextest").exists())

    def test_fail_safe_when_live_is_none_keeps_dependency_hashes(self):
        with tempfile.TemporaryDirectory() as tmp:
            tdir = Path(tmp) / "target"
            dep = tdir / "debug" / "build" / "tokio" / "0123456789abcdef" / "out"
            prebuilt = tdir / "sherpa-onnx-prebuilt"
            dep.mkdir(parents=True)
            prebuilt.mkdir(parents=True)
            (dep / "libtokio.rlib").write_bytes(b"1234")
            (prebuilt / "a.lib").write_bytes(b"12345")

            hashes, other, freed = prune_target(tdir, None)
            self.assertEqual(hashes, 0)
            self.assertEqual(other, 1)
            self.assertEqual(freed, 5)
            self.assertTrue(dep.exists())
            self.assertFalse(prebuilt.exists())

    def test_dry_run_deletes_nothing(self):
        with tempfile.TemporaryDirectory() as tmp:
            tdir = Path(tmp) / "target"
            stale = tdir / "debug" / "build" / "tokio" / "deadbeefdeadbeef" / "out"
            stale.mkdir(parents=True)
            (stale / "a").write_bytes(b"123456")

            hashes, _, freed = prune_target(tdir, {"debug": {"tokio": {"0123456789abcdef"}}}, dry_run=True)
            self.assertEqual(hashes, 1)
            self.assertEqual(freed, 6)
            self.assertTrue(stale.exists())

    def test_desktop_needs_every_completed_stream(self):
        with tempfile.TemporaryDirectory() as tmp:
            logs = Path(tmp)
            target = logs / 'target'
            for index, name in enumerate(('clippy', 'contract', 'nextest')):
                path = logs / f'cargo-{name}.jsonl'
                unit = artifact([f'{target}/debug/build/syn/{index:016x}/libsyn.rlib'])
                path.write_text(unit + '\n{"reason":"build-finished","success":true}\n', encoding='utf-8')
            self.assertEqual(collect_live('desktop', logs, target),
                             {'debug': {'syn': {f'{i:016x}' for i in range(3)}}})
            for invalid in [unit, unit + '\n{"reason":"build-finished","success":false}',
                            unit + '\n{"reason":"compiler-artifact"\n{"reason":"build-finished","success":true}',
                            '{"reason":"build-finished","success":true}']:
                path.write_text(invalid, encoding='utf-8')
                self.assertIsNone(collect_live('desktop', logs, target))
            path.unlink()
            self.assertIsNone(collect_live('desktop', logs, target))

    def test_release_reads_windows_utf8_and_crlf(self):
        with tempfile.TemporaryDirectory() as tmp:
            logs = Path(tmp)
            path = logs / 'cargo-release.jsonl'
            unit = artifact(out_dir=r'C:\桌\target\x86_64-pc-windows-msvc\release\build\ring\0123456789abcdef\out')
            path.write_bytes(('Build → Á\r\n' + unit + '\r\n{"reason":"build-finished","success":true}\r\n').encode())
            self.assertEqual(collect_live('release', logs, logs / 'target'),
                             {'x86_64-pc-windows-msvc/release': {'ring': {'0123456789abcdef'}}})
            path.write_bytes(b'\xff')
            self.assertIsNone(collect_live('release', logs, logs / 'target'))

    def test_log_paths_cannot_select_an_external_build_folder(self):
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / 'target'
            target.mkdir()
            victim = target.parent / 'build' / 'ring' / '0123456789abcdef'
            victim.mkdir(parents=True)
            prune_target(target, {'..': {'ring': {'aaaaaaaaaaaaaaaa'}}})
            self.assertTrue(victim.exists())

    def test_merge_live_unions_hashes_across_commands(self):
        a = {"debug": {"tokio": {"0123456789abcdef"}}}
        b = {"debug": {"tokio": {"fedcba9876543210"}, "syn": {"aaaaaaaaaaaaaaaa"}}}
        merge_live(a, b)
        self.assertEqual(a["debug"]["tokio"], {"0123456789abcdef", "fedcba9876543210"})
        self.assertEqual(a["debug"]["syn"], {"aaaaaaaaaaaaaaaa"})


if __name__ == "__main__":
    unittest.main()
