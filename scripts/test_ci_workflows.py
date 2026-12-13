"""Regression checks for Hotline's GitHub Actions workflows, cache parity, and build profiles.

Each assertion guards a concrete failure mode:
- Env-hash drift between jobs sharing a `Swatinem/rust-cache` key (e.g. setting
  `CARGO_PROFILE_DEV_DEBUG` on `release-cache` caused 0% cache hits in Release).
- Duplicate cache writers racing on `main`, dead `save-if: main` in tag-only
  workflows, or missing pre-save pruning (`prune_target_cache.py`).
- Cache bloat regressions (`cache-bin: false`, Bun `no-cache: true`, external
  dep `debug = 0`, `hotline-app` `crate-type = ["rlib"]`).
- Accidental weakening or dropping of required CI gates, platforms, security
  checks, or release validations.
"""

from pathlib import Path
import re
import tomllib
import unittest

ROOT = Path(__file__).resolve().parent.parent
WORKFLOWS = ROOT / ".github" / "workflows"
RUST_CACHE_ENV_PREFIXES = ("CARGO", "CC", "CFLAGS", "CXX", "CMAKE", "RUST")


def _strip_comment(line: str) -> str:
    in_single = False
    in_double = False
    for idx, ch in enumerate(line):
        if ch == "'" and not in_double:
            in_single = not in_single
        elif ch == '"' and not in_single:
            in_double = not in_double
        elif ch == "#" and not in_single and not in_double:
            if idx == 0 or line[idx - 1].isspace():
                return line[:idx].rstrip()
    return line.rstrip()


def _parse_scalar(text: str):
    val = text.strip()
    if val == "":
        return ""
    if (val.startswith('"') and val.endswith('"')) or (val.startswith("'") and val.endswith("'")):
        return val[1:-1]
    if val.startswith("[") and val.endswith("]"):
        inner = val[1:-1].strip()
        if not inner:
            return []
        return [_parse_scalar(part) for part in inner.split(",")]
    if val == "true":
        return True
    if val == "false":
        return False
    if re.fullmatch(r"-?\d+", val):
        return int(val)
    return val


def _split_kv(text: str) -> tuple[str, str] | None:
    in_single = False
    in_double = False
    for idx, ch in enumerate(text):
        if ch == "'" and not in_double:
            in_single = not in_single
        elif ch == '"' and not in_single:
            in_double = not in_double
        elif ch == ":" and not in_single and not in_double:
            if idx + 1 == len(text) or text[idx + 1].isspace():
                return text[:idx].strip(), text[idx + 1:].strip()
    return None


def parse_yaml(text: str):
    """Minimal pure-stdlib YAML parser for GitHub Actions workflow files."""
    raw_lines = text.splitlines()

    def next_nonempty(i: int) -> int:
        while i < len(raw_lines):
            stripped = _strip_comment(raw_lines[i])
            if stripped.strip():
                return i
            i += 1
        return i

    def parse_block_scalar(i: int, parent_indent: int, style: str) -> tuple[str, int]:
        lines: list[str] = []
        block_indent: int | None = None
        while i < len(raw_lines):
            raw = raw_lines[i]
            if not raw.strip():
                lines.append("")
                i += 1
                continue
            indent = len(raw) - len(raw.lstrip(" "))
            if indent <= parent_indent:
                break
            if block_indent is None:
                block_indent = indent
            lines.append(raw[min(block_indent, indent):])
            i += 1
        while lines and lines[-1] == "":
            lines.pop()
        if style.startswith(">"):
            joined = " ".join(part.strip() for part in lines if part.strip())
        else:
            joined = "\n".join(lines)
        return joined, i

    def parse_node(i: int, min_indent: int):
        i = next_nonempty(i)
        if i >= len(raw_lines):
            return None, i
        line = _strip_comment(raw_lines[i])
        indent = len(line) - len(line.lstrip(" "))
        if indent < min_indent:
            return None, i
        if line.lstrip(" ").startswith("- ") or line.strip() == "-":
            return parse_seq(i, indent)
        return parse_map(i, indent)

    def parse_seq(i: int, seq_indent: int):
        items = []
        while True:
            i = next_nonempty(i)
            if i >= len(raw_lines):
                break
            line = _strip_comment(raw_lines[i])
            indent = len(line) - len(line.lstrip(" "))
            if indent != seq_indent:
                break
            content = line.lstrip(" ")
            if not (content.startswith("- ") or content == "-"):
                break
            rest = content[2:].lstrip(" ") if content.startswith("- ") else ""
            item_indent = indent + 2
            if not rest:
                val, i = parse_node(i + 1, item_indent)
                items.append(val)
                continue
            kv = _split_kv(rest)
            if kv is not None:
                key, val_text = kv
                entry = {}
                if val_text in ("|", "|-", ">", ">-"):
                    entry[key], i = parse_block_scalar(i + 1, item_indent, val_text)
                elif val_text == "":
                    entry[key], i = parse_node(i + 1, item_indent + 1)
                else:
                    entry[key] = _parse_scalar(val_text)
                    i += 1
                # Continue reading sibling keys of this mapping item.
                while True:
                    j = next_nonempty(i)
                    if j >= len(raw_lines):
                        i = j
                        break
                    nxt = _strip_comment(raw_lines[j])
                    nxt_indent = len(nxt) - len(nxt.lstrip(" "))
                    if nxt_indent < item_indent:
                        i = j
                        break
                    if nxt_indent == item_indent and nxt.lstrip(" ").startswith("- "):
                        i = j
                        break
                    sub_kv = _split_kv(nxt.lstrip(" "))
                    if sub_kv is None:
                        i = j + 1
                        break
                    sk, sv = sub_kv
                    if sv in ("|", "|-", ">", ">-"):
                        entry[sk], i = parse_block_scalar(j + 1, nxt_indent, sv)
                    elif sv == "":
                        entry[sk], i = parse_node(j + 1, nxt_indent + 1)
                    else:
                        entry[sk] = _parse_scalar(sv)
                        i = j + 1
                items.append(entry)
            else:
                items.append(_parse_scalar(rest))
                i += 1
        return items, i

    def parse_map(i: int, map_indent: int):
        mapping = {}
        while True:
            i = next_nonempty(i)
            if i >= len(raw_lines):
                break
            line = _strip_comment(raw_lines[i])
            indent = len(line) - len(line.lstrip(" "))
            if indent != map_indent:
                break
            stripped = line.lstrip(" ")
            if stripped.startswith("- "):
                break
            kv = _split_kv(stripped)
            if kv is None:
                i += 1
                continue
            key, val_text = kv
            if val_text in ("|", "|-", ">", ">-"):
                mapping[key], i = parse_block_scalar(i + 1, map_indent, val_text)
            elif val_text == "":
                mapping[key], i = parse_node(i + 1, map_indent + 1)
            else:
                mapping[key] = _parse_scalar(val_text)
                i += 1
        return mapping, i

    result, _ = parse_node(0, 0)
    return result


def load_workflow(name: str) -> dict:
    return parse_yaml((WORKFLOWS / name).read_text())


def rust_cache_env(workflow: dict, job_name: str) -> dict[str, str]:
    merged: dict[str, str] = {}
    for scope in (workflow.get("env") or {}, (workflow["jobs"][job_name].get("env") or {})):
        for k, v in scope.items():
            if any(k.startswith(prefix) for prefix in RUST_CACHE_ENV_PREFIXES):
                merged[k] = str(v)
    return merged


def iter_steps(workflow: dict):
    for job_name, job in (workflow.get("jobs") or {}).items():
        for idx, step in enumerate(job.get("steps") or []):
            yield job_name, idx, step


class WorkflowInvariants(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.ci = load_workflow("ci.yml")
        cls.maint = load_workflow("maintenance.yml")
        cls.release = load_workflow("desktop-release.yml")

    def test_shared_rust_cache_keys_have_matching_hashed_env(self):
        maint_rel_env = rust_cache_env(self.maint, "release-cache")
        release_env = rust_cache_env(self.release, "build")
        self.assertIn("CARGO_TERM_COLOR", maint_rel_env)
        self.assertNotIn("CARGO_PROFILE_DEV_DEBUG", maint_rel_env)
        self.assertEqual(
            maint_rel_env,
            release_env,
            "maintenance.yml release-cache and desktop-release.yml build must produce identical rust-cache env hashes",
        )

        check_env = rust_cache_env(self.ci, "check")
        self.assertEqual(check_env.get("CARGO_PROFILE_DEV_DEBUG"), "line-tables-only")
        self.assertEqual(
            check_env,
            rust_cache_env(self.ci, "isolation"),
            "ci.yml check and isolation share ci-linux-check/ci-macos-macos and must keep matching rust-cache env hashes",
        )
        self.assertEqual(
            check_env,
            rust_cache_env(self.maint, "shell-probe"),
            "maintenance.yml shell-probe restores ci-macos-macos and must keep matching rust-cache env hashes",
        )

    def test_cache_hygiene_across_all_workflows(self):
        rust_cache_count = 0
        setup_bun_count = 0
        for name, wf in (("ci.yml", self.ci), ("maintenance.yml", self.maint), ("desktop-release.yml", self.release)):
            for job_name, _, step in iter_steps(wf):
                uses = str(step.get("uses") or "")
                with_cfg = step.get("with") or {}
                if uses.startswith("Swatinem/rust-cache@"):
                    rust_cache_count += 1
                    self.assertIs(
                        with_cfg.get("cache-bin"),
                        False,
                        f"{name}:{job_name} rust-cache must set cache-bin: false",
                    )
                if uses.startswith("oven-sh/setup-bun@"):
                    setup_bun_count += 1
                    self.assertIs(
                        with_cfg.get("no-cache"),
                        True,
                        f"{name}:{job_name} setup-bun must set no-cache: true",
                    )
        self.assertEqual(rust_cache_count, 5)
        self.assertEqual(setup_bun_count, 6)

        # In maintenance.yml release-cache, setup-bun and setup-node run after rust-cache
        # so an exact hit in warm mode skips installing them.
        rel_steps = self.maint["jobs"]["release-cache"]["steps"]
        cache_idx = next(i for i, s in enumerate(rel_steps) if str(s.get("uses") or "").startswith("Swatinem/rust-cache@"))
        bun_idx = next(i for i, s in enumerate(rel_steps) if str(s.get("uses") or "").startswith("oven-sh/setup-bun@"))
        node_idx = next(i for i, s in enumerate(rel_steps) if str(s.get("uses") or "").startswith("actions/setup-node@"))
        self.assertGreater(bun_idx, cache_idx)
        self.assertGreater(node_idx, cache_idx)
        self.assertIn("cache-hit != 'true'", str(rel_steps[bun_idx].get("if") or ""))
        self.assertIn("cache-hit != 'true'", str(rel_steps[node_idx].get("if") or ""))

        # Single writer per shared key on main: isolation must never save.
        iso_caches = [
            step for _, _, step in iter_steps({"jobs": {"isolation": self.ci["jobs"]["isolation"]}})
            if str(step.get("uses") or "").startswith("Swatinem/rust-cache@")
        ]
        self.assertEqual(len(iso_caches), 1)
        self.assertIs(iso_caches[0]["with"].get("save-if"), False)

        # Tag-only desktop-release.yml must never have a dead rust-cache save-if.
        for job_name, _, step in iter_steps(self.release):
            if str(step.get("uses") or "").startswith("Swatinem/rust-cache@"):
                self.assertIs(
                    step.get("with", {}).get("save-if"),
                    False,
                    f"desktop-release.yml:{job_name} cannot save main caches on tags",
                )

    def test_every_saving_rust_cache_job_prunes_target_before_save(self):
        saving_jobs = []
        for name, wf in (("ci.yml", self.ci), ("maintenance.yml", self.maint), ("desktop-release.yml", self.release)):
            for job_name, job in (wf.get("jobs") or {}).items():
                steps = job.get("steps") or []
                cache_idx = None
                for idx, step in enumerate(steps):
                    if str(step.get("uses") or "").startswith("Swatinem/rust-cache@"):
                        if step.get("with", {}).get("save-if") is not False:
                            cache_idx = idx
                if cache_idx is None:
                    continue
                saving_jobs.append(f"{name}:{job_name}")
                prune_indices = [
                    idx for idx, step in enumerate(steps)
                    if "prune_target_cache.py" in str(step.get("run") or "")
                ]
                self.assertEqual(
                    len(prune_indices),
                    1,
                    f"{name}:{job_name} saves rust-cache and must run prune_target_cache.py once",
                )
                self.assertGreater(prune_indices[0], cache_idx)
                self.assertEqual(
                    prune_indices[0],
                    len(steps) - 1,
                    f"{name}:{job_name} must run prune_target_cache.py as its final step before cache save",
                )
        self.assertEqual(set(saving_jobs), {"ci.yml:check", "maintenance.yml:release-cache"})

    def test_pruning_uses_real_build_streams_with_pipefail(self):
        for job, mode, names in [
            (self.ci["jobs"]["check"], "desktop", ["clippy", "nextest", "contract"]),
            (self.maint["jobs"]["release-cache"], "release", ["release"]),
        ]:
            steps = job["steps"]
            for name in names:
                filename = f'"$RUNNER_TEMP/cargo-{name}.jsonl"'
                capture, = [step for step in steps if filename in str(step.get("run", ""))]
                # Actions' explicit bash shell sets -eo pipefail, including on Windows.
                self.assertEqual(capture["shell"], "bash")
                flag = "--cargo-message-format json-render-diagnostics" if name == "nextest" else "--message-format=json-render-diagnostics"
                self.assertIn(flag, capture["run"])
                self.assertIn("tee " + filename, capture["run"])
            self.assertIn(f'--mode {mode} --logs "$RUNNER_TEMP"', steps[-1]["run"])
            self.assertIn("--dry-run", steps[-1]["run"])
            self.assertIn("pull_request", steps[-1]["if"])

    def test_required_ci_gates_and_platforms_are_preserved(self):
        self.assertEqual(
            set(self.ci["jobs"].keys()),
            {"route", "shared", "site", "check", "server-browser", "isolation", "release-build", "prune-caches"},
        )

        # Shared checks
        shared_runs = "\n".join(str(s.get("run") or "") for s in self.ci["jobs"]["shared"]["steps"])
        for cmd in (
            "make deps",
            "cargo fmt --all --check",
            "python3 scripts/security-citations",
            "bun run lint",
            "bun run knip",
            "bun run test",
            "unittest discover -s scripts",
            "unittest discover -s site/tests",
        ):
            self.assertIn(cmd, shared_runs)

        # Desktop matrix & gates
        check = self.ci["jobs"]["check"]
        desktop_matrix = {(row["os"], row["hosted"]) for row in check["strategy"]["matrix"]["include"]}
        self.assertEqual(
            desktop_matrix,
            {("linux", "ubuntu-24.04"), ("windows", "windows-2025"), ("macos", "macos-26")},
        )
        check_runs = "\n".join(str(s.get("run") or "") for s in check["steps"])
        for required in (
            "cargo clippy --workspace --all-targets --locked --message-format=json-render-diagnostics -- -D warnings",
            "cargo nextest run --workspace --locked --profile ci",
            "cargo test -p hotline-contract --locked",
            "scripts/flaky_tests.py",
            "git diff --exit-code -- ui/src/generated/contract.ts",
            "bun run --cwd ui typecheck",
            "credentials::tests::native_store_roundtrip",
            "--run-ignored ignored-only",
            "--no-tests fail",
        ):
            self.assertIn(required, check_runs)
        # NEXTEST_TEST_THREADS=6 stays scoped to GitHub-hosted runners, leaving grizzly untouched.
        test_step = next(s for s in check["steps"] if str(s.get("name") or "").startswith("Test on "))
        self.assertIn("github-hosted", str(test_step["run"]))
        self.assertIn("NEXTEST_TEST_THREADS=6", str(test_step["run"]))

        # Server browser job on Ubuntu 22.04
        sb = self.ci["jobs"]["server-browser"]
        self.assertEqual(sb["runs-on"], "ubuntu-22.04")
        sb_runs = "\n".join(str(s.get("run") or "") for s in sb["steps"])
        for required in ("hotline-browser", "hotline-cli", "hotline-core", "server_browser", "serve_browser", "--ignored"):
            self.assertIn(required, sb_runs)

        # Workspace isolation on ubuntu-24.04 and macos-26
        iso = self.ci["jobs"]["isolation"]
        self.assertEqual(set(iso["strategy"]["matrix"]["runner"]), {"ubuntu-24.04", "macos-26"})
        iso_runs = "\n".join(str(s.get("run") or "") for s in iso["steps"])
        for required in (
            "make check",
            "hotline-tools",
            "workspace_reach_keeps_another_projects_env_out_of_the_tools",
            "--run-ignored all",
            "shell",
        ):
            self.assertIn(required, iso_runs)

        # Release validation & cache pruner
        self.assertEqual(self.ci["jobs"]["release-build"]["uses"], "./.github/workflows/maintenance.yml")
        self.assertIn("startsWith(github.head_ref, 'release/')", str(self.ci["jobs"]["release-build"]["if"]))
        self.assertIn("needs.route.outputs.candidate == 'true'", str(self.ci["jobs"]["release-build"]["if"]))
        prune_job = self.ci["jobs"]["prune-caches"]
        self.assertIn("refs/heads/main", str(prune_job["if"]))
        self.assertIn("scripts/prune_caches.py", str(prune_job["steps"][-1]["run"]))

    def test_release_and_maintenance_targets_and_checks_match(self):
        maint_targets = {
            (row["runner"], row["target"])
            for row in self.maint["jobs"]["release-cache"]["strategy"]["matrix"]["include"]
        }
        rel_targets = {
            (row["runner"], row["target"])
            for row in self.release["jobs"]["build"]["strategy"]["matrix"]["include"]
        }
        self.assertEqual(
            maint_targets,
            {
                ("macos-26", "aarch64-apple-darwin"),
                ("ubuntu-24.04", "x86_64-unknown-linux-gnu"),
                ("ubuntu-24.04-arm", "aarch64-unknown-linux-gnu"),
                ("windows-2025", "x86_64-pc-windows-msvc"),
            },
        )
        self.assertEqual(maint_targets, rel_targets)

        maint_runs = "\n".join(str(s.get("run") or "") for s in self.maint["jobs"]["release-cache"]["steps"])
        self.assertIn("--no-bundle -- --locked", maint_runs)

        # Release gates stay intact.
        self.assertEqual(set(self.release["jobs"].keys()), {"build", "server", "manifest", "publish", "beta-track"})
        self.assertEqual(set(self.release["jobs"]["manifest"]["needs"]), {"build", "server"})
        server_runs = "\n".join(str(s.get("run") or "") for s in self.release["jobs"]["server"]["steps"])
        self.assertIn("GLIBC_2.35", server_runs)
        self.assertIn("ldd target/release/hotline", server_runs)

    def test_cargo_and_nextest_optimization_invariants(self):
        root_cargo = tomllib.loads((ROOT / "Cargo.toml").read_text())
        dev_profile = root_cargo["profile"]["dev"]
        self.assertEqual(dev_profile["package"]["*"]["debug"], 0)
        self.assertEqual(dev_profile["build-override"]["debug"], 0)
        for crate in ("resvg", "usvg", "tiny-skia", "tiny-skia-path", "svgtypes"):
            self.assertEqual(dev_profile["package"][crate]["opt-level"], 3)

        app_cargo = tomllib.loads((ROOT / "crates" / "hotline-app" / "Cargo.toml").read_text())
        self.assertEqual(app_cargo["lib"]["crate-type"], ["rlib"])

        nextest = tomllib.loads((ROOT / ".config" / "nextest.toml").read_text())
        self.assertEqual(nextest["profile"]["default"]["default-filter"], "not package(hotline-contract)")
        self.assertEqual(nextest["profile"]["ci"]["retries"], 1)
        self.assertIs(nextest["profile"]["ci"]["fail-fast"], False)
        overrides = nextest["profile"]["ci"].get("overrides") or []
        self.assertTrue(any(o.get("priority", 0) > 0 for o in overrides))

    def test_only_windows_call_start_races_reserve_every_worker(self):
        nextest = tomllib.loads((ROOT / ".config" / "nextest.toml").read_text())
        overrides = nextest["profile"]["ci"]["overrides"]
        exclusive = [o for o in overrides if o.get("threads-required") == "num-test-threads"]
        self.assertEqual(len(exclusive), 1)
        rule = exclusive[0]
        self.assertEqual(rule["platform"], "cfg(windows)")
        self.assertEqual(rule["filter"], "package(=hotline-core) & test(voice::room::tests::lock_order::calls_started_)")
        self.assertNotIn("retries", rule)
        self.assertNotIn("slow-timeout", rule)


if __name__ == "__main__":
    unittest.main()
