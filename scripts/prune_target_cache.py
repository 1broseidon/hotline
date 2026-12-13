#!/usr/bin/env python3
"""Prune stale Cargo build-dir hashes and always-rebuilt speech artifacts before saving CI caches.

Cargo 1.100's build-dir layout stores compiled units under
`target/<profile>/build/<package>/<hash16>/`. Swatinem/rust-cache@v2 deletes
workspace packages at the `<package>` level, but keeps every `<hash16>`
subdirectory inside external dependencies forever. Each Cargo.lock bump or
feature-set change adds new `<hash16>` directories beside old ones, growing
each cache by 350-600 MB per bump until the repository crosses GitHub's 10 GiB
cap and evicts active caches.

Read the actual build's UTF-8 Cargo messages, not a second, subtly different
build. A missing or incomplete stream keeps all dependency hashes. Always
remove unpacked speech artifacts (discarded on restore) and ephemeral output.

    python3 scripts/prune_target_cache.py --mode desktop --logs DIR [--dry-run]
    python3 scripts/prune_target_cache.py --mode release --logs DIR [--dry-run]
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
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

    for line in json_stream.split("\n"):
        if not line.startswith("{"):
            continue
        # A torn record may hide a live dependency even if the final
        # build-finished line survived. Let collect_live reject the stream.
        msg = json.loads(line)
        if msg.get("reason") not in ("compiler-artifact", "build-script-executed"):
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
        # Never let a path printed by a build select a deletion root.
        build_dir = target_dir / Path(profile_rel) / "build"
        if build_dir not in _find_build_dirs(target_dir):
            continue
        for pkg_dir in build_dir.iterdir():
            if pkg_dir.is_symlink() or not pkg_dir.is_dir() or pkg_dir.name in ALWAYS_DROP_PKGS:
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
        if child.is_symlink() or not child.is_dir():
            continue
        direct = child / "build"
        if direct.is_dir() and not direct.is_symlink():
            found.append(direct)
        for grand in child.iterdir():
            if grand.is_dir() and not grand.is_symlink():
                nested = grand / "build"
                if nested.is_dir() and not nested.is_symlink():
                    found.append(nested)
    return found


STREAMS = {"desktop": ("clippy", "nextest", "contract"), "release": ("release",)}


def collect_live(mode: str, logs: Path, target_dir: Path) -> dict[str, dict[str, set[str]]] | None:
    live: dict[str, dict[str, set[str]]] = {}
    for name in STREAMS[mode]:
        path = logs / f"cargo-{name}.jsonl"
        try:
            # Git Bash pipes Cargo's bytes unchanged. Python's Windows locale
            # may be cp1252; the actual protocol is always UTF-8.
            stream = path.read_text(encoding="utf-8")
            units = extract_live_hashes(stream, target_dir)
            finished = [json.loads(line).get("success") for line in stream.split("\n")
                        if line.startswith('{"reason":"build-finished"')]
            if finished != [True] or not units:
                raise ValueError("incomplete Cargo output or no build hashes")
        except (OSError, ValueError, TypeError) as exc:
            print(f"prune-target-cache: skipping hash prune ({name}: {exc})", file=sys.stderr)
            return None
        merge_live(live, units)
    return live


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Prune stale Cargo V2 build-dir hashes before CI cache save.")
    parser.add_argument("--mode", choices=("desktop", "release"), required=True)
    parser.add_argument("--logs", type=Path, required=True, help="Directory of Cargo JSONL streams.")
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

    live = collect_live(args.mode, args.logs, target_dir)
    removed_hashes, removed_other, freed = prune_target(target_dir, live, dry_run=args.dry_run)
    verb = "would free" if args.dry_run else "freed"
    print(
        f"prune-target-cache ({args.mode}): {removed_hashes} stale hash dirs, "
        f"{removed_other} ephemeral/rebuilt dirs, {verb} {freed / 1e6:.1f} MB"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
