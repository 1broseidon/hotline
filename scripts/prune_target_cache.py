#!/usr/bin/env python3
"""Prune stale Cargo build-dir hashes and always-rebuilt speech artifacts before saving CI caches.

Cargo 1.100's build-dir layout stores compiled units under
`target/<profile>/build/<package>/<hash16>/`. Swatinem/rust-cache@v2 deletes
workspace packages at the `<package>` level, but keeps every `<hash16>`
subdirectory inside external dependencies forever. Each Cargo.lock bump or
feature-set change adds new `<hash16>` directories beside old ones, growing
each cache by 350-600 MB per bump until the repository crosses GitHub's 10 GiB
cap and evicts active caches.

Running this right before `Swatinem/rust-cache@v2`'s post-job save asks Cargo
(`--message-format=json`) for the exact live `(profile_rel, package, hash16)`
units of the job's commands, deletes every other `<hash16>` directory inside
those `build/` roots, and removes `target/sherpa-onnx-prebuilt`,
`sherpa-onnx-sys` (which every CI job deletes right after restore anyway), and
ephemeral nextest/timings directories. If a Cargo query fails or reports no
units, hash pruning is skipped safely without failing the job.

    python3 scripts/prune_target_cache.py --mode desktop [--dry-run]
    python3 scripts/prune_target_cache.py --mode release --target <triple> [--dry-run]
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

HASH_DIR = re.compile(r"^[0-9a-f]{16}$")
ALWAYS_DROP_PKGS = {"sherpa-onnx-sys"}
EPHEMERAL_TOP_DIRS = ("sherpa-onnx-prebuilt", "nextest", "cargo-timings", "tmp")


def _norm(path: str) -> str:
    return path.replace("\\", "/")


def extract_live_hashes(json_stream: str, target_dir: Path) -> dict[str, dict[str, set[str]]]:
    """Parse Cargo `--message-format=json` lines into `{profile_rel: {pkg: {hash16}}}`."""
    root = _norm(str(target_dir.resolve())).rstrip("/")
    prefix = root + "/"
    live: dict[str, dict[str, set[str]]] = {}

    for line in json_stream.splitlines():
        if not line.startswith("{"):
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        paths = list(msg.get("filenames") or [])
        if msg.get("executable"):
            paths.append(msg["executable"])
        if msg.get("out_dir"):
            paths.append(msg["out_dir"])

        for raw in paths:
            normed = _norm(str(raw))
            if normed.lower().startswith(prefix.lower()):
                rel = normed[len(prefix):]
            else:
                # Fall back to matching from `/build/<pkg>/<hash16>` if symlinked/aliased.
                idx = normed.find("/target/")
                if idx == -1:
                    continue
                rel = normed[idx + len("/target/"):]

            parts = rel.split("/")
            try:
                build_idx = parts.index("build")
            except ValueError:
                continue
            if build_idx == 0 or build_idx + 2 >= len(parts):
                continue
            profile_rel = "/".join(parts[:build_idx])
            pkg = parts[build_idx + 1]
            unit_hash = parts[build_idx + 2]
            if not HASH_DIR.match(unit_hash):
                continue
            live.setdefault(profile_rel, {}).setdefault(pkg, set()).add(unit_hash)

    return live


def merge_live(
    target: dict[str, dict[str, set[str]]],
    source: dict[str, dict[str, set[str]]],
) -> None:
    for profile_rel, pkgs in source.items():
        dst_pkgs = target.setdefault(profile_rel, {})
        for pkg, hashes in pkgs.items():
            dst_pkgs.setdefault(pkg, set()).update(hashes)


def dir_size(path: Path) -> int:
    if not path.exists():
        return 0
    if path.is_file() or path.is_symlink():
        return 0 if path.is_symlink() else path.stat().st_size
    total = 0
    for item in path.rglob("*"):
        if item.is_file() and not item.is_symlink():
            total += item.stat().st_size
    return total


def remove_path(path: Path, dry_run: bool) -> int:
    size = dir_size(path)
    if not dry_run:
        if path.is_dir() and not path.is_symlink():
            shutil.rmtree(path, ignore_errors=True)
        elif path.exists() or path.is_symlink():
            path.unlink(missing_ok=True)
    return size


def prune_target(
    target_dir: Path,
    live: dict[str, dict[str, set[str]]] | None,
    dry_run: bool = False,
) -> tuple[int, int, int]:
    """Prune ephemeral directories, always-dropped packages, and stale `<hash16>` dirs.

    Returns `(removed_hash_dirs, removed_other_dirs, freed_bytes)`.
    """
    removed_hashes = 0
    removed_other = 0
    freed = 0

    for name in EPHEMERAL_TOP_DIRS:
        candidate = target_dir / name
        if candidate.exists():
            freed += remove_path(candidate, dry_run)
            removed_other += 1

    # Always remove packages that CI deletes immediately after cache restore.
    for build_dir in _find_build_dirs(target_dir):
        for pkg in ALWAYS_DROP_PKGS:
            candidate = build_dir / pkg
            if candidate.exists():
                freed += remove_path(candidate, dry_run)
                removed_other += 1

    if not live:
        return removed_hashes, removed_other, freed

    for profile_rel, keep_pkgs in live.items():
        build_dir = target_dir / Path(profile_rel) / "build"
        if not build_dir.is_dir():
            continue
        for pkg_dir in build_dir.iterdir():
            if not pkg_dir.is_dir() or pkg_dir.name in ALWAYS_DROP_PKGS:
                continue
            keep_hashes = keep_pkgs.get(pkg_dir.name)
            if not keep_hashes:
                # Package is not part of any live command in this profile (e.g. removed dep
                # or workspace-only crate); let rust-cache handle workspace crates, remove
                # only when all subdirectories are stale 16-hex hashes.
                hash_children = [c for c in pkg_dir.iterdir() if c.is_dir() and HASH_DIR.match(c.name)]
                for child in hash_children:
                    freed += remove_path(child, dry_run)
                    removed_hashes += 1
                if not dry_run and not any(pkg_dir.iterdir()):
                    pkg_dir.rmdir()
                continue
            for child in pkg_dir.iterdir():
                if child.is_dir() and HASH_DIR.match(child.name) and child.name not in keep_hashes:
                    freed += remove_path(child, dry_run)
                    removed_hashes += 1

    return removed_hashes, removed_other, freed


def _find_build_dirs(target_dir: Path) -> list[Path]:
    found: list[Path] = []
    if not target_dir.is_dir():
        return found
    for child in target_dir.iterdir():
        if not child.is_dir():
            continue
        direct = child / "build"
        if direct.is_dir():
            found.append(direct)
        for grand in child.iterdir():
            if grand.is_dir():
                nested = grand / "build"
                if nested.is_dir():
                    found.append(nested)
    return found


def commands_for(mode: str, target: str | None) -> list[list[str]]:
    if mode == "desktop":
        return [
            ["cargo", "clippy", "--workspace", "--all-targets", "--locked", "--offline", "--message-format=json", "--", "-D", "warnings"],
            ["cargo", "test", "--workspace", "--locked", "--offline", "--no-run", "--message-format=json"],
            ["cargo", "test", "-p", "hotline-contract", "--locked", "--offline", "--no-run", "--message-format=json"],
        ]
    if mode == "release":
        cmd = [
            "cargo", "build",
            "--manifest-path", "crates/hotline-app/Cargo.toml",
            "--release",
            "--bins",
            "--features", "tauri/custom-protocol",
            "--locked", "--offline",
            "--message-format=json",
        ]
        if target:
            cmd.extend(["--target", target])
        return [cmd]
    raise ValueError(f"unknown mode: {mode}")


def collect_live(mode: str, target: str | None, target_dir: Path, cwd: Path) -> dict[str, dict[str, set[str]]] | None:
    live: dict[str, dict[str, set[str]]] = {}
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(target_dir)
    for cmd in commands_for(mode, target):
        result = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, text=True, check=False)
        if result.returncode != 0:
            print(f"prune-target-cache: skipping hash prune ({' '.join(cmd)} exited {result.returncode})", file=sys.stderr)
            return None
        merge_live(live, extract_live_hashes(result.stdout, target_dir))
    if not live:
        print("prune-target-cache: Cargo reported no build-dir hashes; skipping hash prune", file=sys.stderr)
        return None
    return live


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Prune stale Cargo V2 build-dir hashes before CI cache save.")
    parser.add_argument("--mode", choices=("desktop", "release"), required=True)
    parser.add_argument("--target", default=None, help="Target triple for release mode.")
    parser.add_argument("--target-dir", default=None, help="Cargo target directory (defaults to CARGO_TARGET_DIR or target).")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args(argv)

    cwd = Path.cwd()
    target_dir = Path(args.target_dir or os.environ.get("CARGO_TARGET_DIR") or "target")
    if not target_dir.is_absolute():
        target_dir = cwd / target_dir
    if not target_dir.is_dir():
        print(f"prune-target-cache: {target_dir} does not exist; nothing to prune")
        return 0

    live = collect_live(args.mode, args.target, target_dir, cwd)
    removed_hashes, removed_other, freed = prune_target(target_dir, live, dry_run=args.dry_run)
    verb = "would free" if args.dry_run else "freed"
    print(
        f"prune-target-cache ({args.mode}): {removed_hashes} stale hash dirs, "
        f"{removed_other} ephemeral/rebuilt dirs, {verb} {freed / 1e6:.1f} MB"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
