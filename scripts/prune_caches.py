#!/usr/bin/env python3
"""Delete the Rust caches an earlier lockfile left behind.

rust-cache names a cache `v0-rust-<job>-<system>-<arch>-<toolchain hash>-<lockfile
hash>`, so each change to Cargo.lock, or a new Rust stable, saves one more cache
beside the last and leaves that one until GitHub, past the repository's 10 GB,
evicts whichever was used least recently, which was as likely to be the one a pull
request needed. The name here is everything before the two hashes: it keeps the
newest cache of each job on each system on main and deletes the others. It runs
after main's Verify has saved, so a newer cache is always there when an older one
goes, and touches nothing but main's `v0-rust-` caches.

That a new toolchain supersedes the old holds while every job sharing a cache key
runs one toolchain and one environment, as the Desktop and isolation jobs do. Two
jobs sharing a key with different toolchains would delete each other's caches on
every run.

    GH_REPO=owner/name python3 scripts/prune_caches.py [--dry-run]
"""
import json
import os
import re
import subprocess
import sys

MAIN = "refs/heads/main"
KEY = re.compile(r"^(v0-rust-.+)-[0-9a-f]{8}-[0-9a-f]{8}$")


def stale(caches):
    """The caches to delete: every main `v0-rust-` cache but the newest of its name."""
    newest = {}
    for cache in caches:
        found = KEY.match(cache["key"])
        if cache["ref"] != MAIN or not found:
            continue
        name = found.group(1)
        if name not in newest or cache["created_at"] > newest[name]["created_at"]:
            newest[name] = cache
    keep = {cache["id"] for cache in newest.values()}
    return [c for c in caches if c["ref"] == MAIN and KEY.match(c["key"]) and c["id"] not in keep]


def listing():
    pages = subprocess.run(
        ["gh", "api", "--paginate", "repos/{owner}/{repo}/actions/caches?per_page=100"],
        check=True, capture_output=True, text=True).stdout
    caches = []
    decoder = json.JSONDecoder()
    at = 0
    while at < len(pages):
        page, at = decoder.raw_decode(pages, at)
        caches += page["actions_caches"]
        while at < len(pages) and pages[at].isspace():
            at += 1
    return caches


def main():
    dry = "--dry-run" in sys.argv
    caches = listing()
    doomed = stale(caches)
    freed = sum(c["size_in_bytes"] for c in doomed)
    for cache in doomed:
        print(f"{'would delete' if dry else 'deleting'} {cache['key']} ({cache['size_in_bytes'] / 1e6:.0f} MB, saved {cache['created_at']})")
        if not dry:
            subprocess.run(["gh", "api", "-X", "DELETE", f"repos/{{owner}}/{{repo}}/actions/caches/{cache['id']}"],
                           check=True, capture_output=True)
    total = sum(c["size_in_bytes"] for c in caches)
    print(f"{len(caches)} caches, {total / 1e9:.2f} GB; {len(doomed)} stale, {freed / 1e9:.2f} GB"
          f"{' (dry run)' if dry else ' deleted'}; {(total - freed) / 1e9:.2f} GB left")
    return 0


if __name__ == "__main__":
    sys.exit(main())
