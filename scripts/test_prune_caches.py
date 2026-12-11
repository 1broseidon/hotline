import unittest

from prune_caches import stale


def cache(key, created, ref="refs/heads/main", ident=None):
    return dict(id=ident or hash((key, created)) % 10**6, key=key, ref=ref, created_at=created, size_in_bytes=1)


class Prune(unittest.TestCase):
    def test_the_newest_cache_of_each_name_stays(self):
        old = cache("v0-rust-ci-windows-check-Windows_NT-x64-404943f5-aaaaaaaa", "2026-12-01T00:00:00Z")
        new = cache("v0-rust-ci-windows-check-Windows_NT-x64-404943f5-bbbbbbbb", "2026-12-05T00:00:00Z")
        other = cache("v0-rust-ci-macos-macos-Darwin-arm64-d4ec2477-aaaaaaaa", "2026-12-01T00:00:00Z")
        self.assertEqual(stale([old, new, other]), [old])

    def test_a_new_toolchain_supersedes_the_old_one(self):
        a = cache("v0-rust-ci-linux-check-Linux-x64-bdcd9416-aaaaaaaa", "2026-12-01T00:00:00Z")
        b = cache("v0-rust-ci-linux-check-Linux-x64-11111111-bbbbbbbb", "2026-12-02T00:00:00Z")
        self.assertEqual(stale([a, b]), [a])

    def test_a_new_toolchain_on_the_same_lockfile_supersedes_it_too(self):
        a = cache("v0-rust-ci-linux-check-Linux-x64-bdcd9416-aaaaaaaa", "2026-12-01T00:00:00Z")
        b = cache("v0-rust-ci-linux-check-Linux-x64-11111111-aaaaaaaa", "2026-12-02T00:00:00Z")
        self.assertEqual(stale([a, b]), [a])

    def test_jobs_and_systems_never_prune_each_other(self):
        keys = ["v0-rust-ci-linux-check-Linux-x64-bdcd9416-aaaaaaaa",
                "v0-rust-ci-macos-macos-Darwin-arm64-d4ec2477-bbbbbbbb",
                "v0-rust-ci-windows-check-Windows_NT-x64-404943f5-cccccccc",
                "v0-rust-release-x86_64-unknown-linux-gnu-Linux-x64-bdcd9416-aaaaaaaa",
                "v0-rust-release-aarch64-unknown-linux-gnu-Linux-arm64-6577a697-aaaaaaaa",
                "v0-rust-ci-linux-check-Linux-arm64-6577a697-aaaaaaaa"]
        caches = [cache(key, f"2026-12-0{n}T00:00:00Z") for n, key in enumerate(keys, 1)]
        self.assertEqual(stale(caches), [])

    def test_only_mains_rust_caches_are_touched(self):
        pull = [cache("v0-rust-ci-linux-check-Linux-x64-bdcd9416-aaaaaaaa", "2026-12-01T00:00:00Z", ref="refs/pull/9/merge"),
                cache("v0-rust-ci-linux-check-Linux-x64-bdcd9416-bbbbbbbb", "2026-12-02T00:00:00Z", ref="refs/pull/9/merge")]
        bun = [cache("bun-aaaaaaaaaaaa", "2026-12-01T00:00:00Z"), cache("bun-bbbbbbbbbbbb", "2026-12-02T00:00:00Z")]
        self.assertEqual(stale(pull + bun), [])

    def test_a_name_with_one_cache_loses_nothing(self):
        self.assertEqual(stale([cache("v0-rust-release-aarch64-apple-darwin-Darwin-arm64-d4ec2477-30da098a", "2026-12-07T00:00:00Z")]), [])
