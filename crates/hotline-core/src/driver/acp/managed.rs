//! Hotline's own copy of a first-class agent's CLI, for a person who has none
//! new enough: fetched only when the owner asks; from a vendor-owned address
//! written into Hotline, matched exactly, no redirects, never an address from
//! the registry or the download itself; no script from the network is ever
//! run; checked with the strongest thing the vendor publishes, before first
//! execution; installed only into Hotline's data folder, version-named,
//! renamed into place, the person's own install and PATH never touched and
//! always preferred; never below the floor or the installed version;
//! self-update off and Hotline updates what it installed.
//!
//! A vendor is a [`Vendor`]: where its manifest is, the one shape its
//! archive's address may have, the program inside, the floor, and what its
//! signature must say. Antigravity's `agy` is the one there is ([`AGY`]).
//!
//! An install goes, in this order:
//!
//! 1. The manifest is fetched from the vendor's own address for this machine,
//!    at most [`MANIFEST_MOST`] bytes, no redirect followed, and read
//!    strictly: exactly `version`, `url` and `sha512`, a version of digits
//!    and dots, a SHA-512 of exactly 128 hex characters.
//! 2. Its version is held to the floor and to the newest copy installed
//!    already: never lower, and the same one is not fetched again.
//! 3. The archive's address must be the one shape the vendor publishes for
//!    this machine and this version ([`archive_url_fits`]).
//! 4. The archive is downloaded (no redirect, at most [`ARCHIVE_MOST`]
//!    bytes) into a scratch folder beside the copies and hashed before
//!    anything of it is unpacked.
//! 5. It is unpacked by the registry install's rules (`install::untar`: no
//!    link, device, set-id or world-writable entry, nothing outside its
//!    folder) and at most [`UNPACKED_MOST`] bytes.
//! 6. On macOS the program's signature is verified with `codesign` against
//!    the vendor's requirement, before it is ever run. On Linux there is no
//!    signature the vendor publishes: TLS, the exact address and the
//!    manifest's hash are all there is (`docs/security.md`).
//! 7. Only then is it run, as `--version`, with its self-update off, and it
//!    must say the manifest's version.
//! 8. Its folder is renamed into place as `<data>/managed-agents/<vendor>/<version>`.
//!    A session started after that runs it; one running an older copy keeps
//!    that one until it ends, and an older copy is removed once nothing runs
//!    on it ([`hold`]).

use async_trait::async_trait;
use serde::Deserialize;
use sha2::{Digest, Sha512};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::contract::{HarnessSetup, HarnessSetupState};

/// One platform a vendor publishes for: this machine's `std::env::consts`
/// pair, and the names the vendor gives it in the manifest's address, the
/// archive's folder and the archive's file.
#[derive(Debug)]
pub(crate) struct Platform {
    pub os: &'static str,
    pub arch: &'static str,
    pub manifest: &'static str,
    pub folder: &'static str,
    pub file: &'static str,
}

/// A CLI Hotline may install a copy of for itself.
#[derive(Debug)]
pub(crate) struct Vendor {
    /// The folder its copies live in, under `managed-agents`.
    pub id: &'static str,
    /// The harness it runs.
    pub backend_id: &'static str,
    /// The vendor's manifest for a platform: this, its `manifest`, `.json`.
    pub manifest_base: &'static str,
    /// The only host and path start the archive may have.
    pub archive_host: &'static str,
    pub archive_prefix: &'static str,
    pub platforms: &'static [Platform],
    /// The program's name in the archive, and the name it is given in its
    /// folder: the name the vendor's own install gives it.
    pub entry: &'static str,
    pub command: &'static str,
    /// The oldest version Hotline runs.
    pub floor: &'static str,
    /// What the program's signature must satisfy on macOS: a `codesign`
    /// requirement, verbatim.
    pub requirement: &'static str,
    /// The variables that keep it from updating itself, for `--version`
    /// and every session.
    pub no_self_update: &'static [(&'static str, &'static str)],
}

/// Google Antigravity's `agy`, as Google publishes it for its own updater
/// (read from 1.5.27, 2026-12-08): a manifest per platform naming one
/// `.tar.gz` on Google's public bucket holding one program, `antigravity`,
/// which Google's installer puts on PATH as `agy`; on macOS signed by
/// Google's Developer ID (team `EQHXZ8M8AV`). Windows is published as a bare
/// `.exe` with no manifest hash Hotline checks a signature against, and is
/// not offered.
pub(crate) const AGY: Vendor = Vendor {
    id: "agy",
    backend_id: super::antigravity::ANTIGRAVITY,
    manifest_base: "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/",
    archive_host: "storage.googleapis.com",
    archive_prefix: "/antigravity-public/antigravity-cli/",
    platforms: &[
        Platform {
            os: "macos",
            arch: "aarch64",
            manifest: "darwin_arm64",
            folder: "darwin-arm",
            file: "cli_mac_arm64.tar.gz",
        },
        Platform {
            os: "macos",
            arch: "x86_64",
            manifest: "darwin_amd64",
            folder: "darwin-x64",
            file: "cli_mac_x64.tar.gz",
        },
        Platform {
            os: "linux",
            arch: "x86_64",
            manifest: "linux_amd64",
            folder: "linux-x64",
            file: "cli_linux_x64.tar.gz",
        },
        Platform {
            os: "linux",
            arch: "aarch64",
            manifest: "linux_arm64",
            folder: "linux-arm",
            file: "cli_linux_arm64.tar.gz",
        },
    ],
    entry: "antigravity",
    command: "agy",
    floor: super::registry::AGY_FLOOR,
    requirement: "=anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"EQHXZ8M8AV\"",
    no_self_update: &[("AGY_CLI_DISABLE_AUTO_UPDATE", "true")],
};

/// Every vendor there is.
const VENDORS: &[&Vendor] = &[&AGY];

/// The vendor that installs `backend_id`'s CLI.
pub(crate) fn vendor_of(backend_id: &str) -> Option<&'static Vendor> {
    VENDORS
        .iter()
        .copied()
        .find(|vendor| vendor.backend_id == backend_id)
}

/// The most a manifest may be.
pub(crate) const MANIFEST_MOST: u64 = 1024 * 1024;
/// The most an archive may be: `agy` 1.5.27's is 92 MB.
pub(crate) const ARCHIVE_MOST: u64 = 1024 * 1024 * 1024;
/// The most an archive may unpack to: `agy` 1.5.27 is 266 MB.
pub(crate) const UNPACKED_MOST: u64 = 2 * 1024 * 1024 * 1024;
/// How long `codesign` and `--version` have.
const CHECK_BOUND: Duration = Duration::from_secs(120);

const SCRATCH: &str = ".fetch-";

/// This machine's platform, when the vendor publishes for it.
pub(crate) fn platform(vendor: &'static Vendor) -> Option<&'static Platform> {
    platform_for(vendor, std::env::consts::OS, std::env::consts::ARCH)
}

pub(crate) fn platform_for(
    vendor: &'static Vendor,
    os: &str,
    arch: &str,
) -> Option<&'static Platform> {
    vendor
        .platforms
        .iter()
        .find(|platform| platform.os == os && platform.arch == arch)
}

/// The vendor's manifest for `platform`, at the address written here.
pub(crate) fn manifest_url(vendor: &Vendor, platform: &Platform) -> String {
    format!("{}{}.json", vendor.manifest_base, platform.manifest)
}

/// A manifest, read strictly: these three and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub version: String,
    pub url: String,
    pub sha512: String,
}

/// Why something went wrong, in the few words the person reads.
pub(crate) mod said {
    pub const NOT_OFFERED: &str = "Not offered here";
    pub const NO_MANIFEST: &str = "Update check failed";
    pub const BAD_MANIFEST: &str = "Update check unreadable";
    pub const BELOW_FLOOR: &str = "Published version too old";
    pub const DOWNGRADE: &str = "Older than installed copy";
    pub const BAD_ADDRESS: &str = "Download address refused";
    pub const DOWNLOAD: &str = "Download failed";
    pub const TOO_LARGE: &str = "Download too large";
    pub const HASH: &str = "Download did not match";
    pub const UNPACK: &str = "Download could not unpack";
    pub const SIGNATURE: &str = "Signature check failed";
    pub const VERSION: &str = "Version check failed";
    pub const DISK: &str = "Could not save it";
    pub const BUSY: &str = "Already setting up";
    pub const OWN: &str = "Your own copy works";
}

/// `bytes` as a manifest, or why not: valid JSON of exactly the three
/// fields, a version of digits and dots, a SHA-512 of 128 hex characters.
pub(crate) fn read_manifest(bytes: &[u8]) -> Result<Manifest, &'static str> {
    if bytes.len() as u64 > MANIFEST_MOST {
        return Err(said::BAD_MANIFEST);
    }
    let manifest: Manifest = serde_json::from_slice(bytes).map_err(|_| said::BAD_MANIFEST)?;
    let hex = manifest.sha512.len() == 128
        && manifest.sha512.bytes().all(|byte| byte.is_ascii_hexdigit());
    if !plain_version(&manifest.version) || !hex {
        return Err(said::BAD_MANIFEST);
    }
    Ok(manifest)
}

/// Digits and dots only, two to four numbers of at most six digits each:
/// what can safely name a folder and be compared.
pub(crate) fn plain_version(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    (2..=4).contains(&parts.len())
        && parts.iter().all(|part| {
            !part.is_empty() && part.len() <= 6 && part.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Whether `url` is exactly where `vendor` publishes `version` for
/// `platform`: `https://<host>/<prefix><version>-<digits>/<folder>/<file>`,
/// no port, no user, no query, no fragment, no escapes, nothing more.
pub(crate) fn archive_url_fits(
    vendor: &Vendor,
    platform: &Platform,
    version: &str,
    url: &str,
) -> bool {
    if !plain_version(version) {
        return false;
    }
    let Some(path) = url
        .strip_prefix("https://")
        .and_then(|rest| rest.strip_prefix(vendor.archive_host))
    else {
        return false;
    };
    let shaped = path
        .strip_prefix(vendor.archive_prefix)
        .and_then(|rest| rest.strip_prefix(version))
        .and_then(|rest| rest.strip_prefix('-'))
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(build, rest)| {
            !build.is_empty()
                && build.len() <= 32
                && build.bytes().all(|byte| byte.is_ascii_digit())
                && rest
                    .strip_prefix(platform.folder)
                    .and_then(|rest| rest.strip_prefix('/'))
                    == Some(platform.file)
        });
    // The same address as a parser reads it: nothing it would read another
    // way (a port, a user, a query, a host spelt otherwise).
    let parsed = url::Url::parse(url).is_ok_and(|parsed| {
        parsed.scheme() == "https"
            && parsed.host_str() == Some(vendor.archive_host)
            && parsed.port().is_none()
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none()
            && parsed.path() == path
    });
    shaped && parsed
}

/// The `codesign` arguments that verify `program` against `vendor`'s
/// requirement: `/usr/bin/codesign` and these, exactly.
pub(crate) fn codesign_args<'a>(vendor: &'a Vendor, program: &'a str) -> [&'a str; 5] {
    ["--verify", "--strict", "-R", vendor.requirement, program]
}

/// Where the network and the program are reached: one seam, so tests run
/// with no network and no real signature.
#[async_trait]
pub(crate) trait Reach: Send + Sync {
    /// The body of `url`, at most `most` bytes, with no redirect followed
    /// and nothing but 200 taken; written to `into` when given (and counted
    /// in `received`), else answered.
    async fn get(
        &self,
        url: &str,
        most: u64,
        into: Option<&Path>,
        received: &AtomicU64,
    ) -> Result<Vec<u8>, &'static str>;
    /// Whether `program` carries the vendor's signature. Nothing to check
    /// where the vendor signs nothing.
    async fn signed(&self, vendor: &Vendor, program: &Path) -> Result<(), &'static str>;
    /// What `program --version` says, its self-update off.
    async fn version(&self, vendor: &Vendor, program: &Path) -> Option<String>;
}

/// This machine.
pub(crate) struct System;

/// How long a connection may take to open, and then go without a byte.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const READ_TIMEOUT: Duration = Duration::from_secs(60);

/// A client that follows no redirect: a 3xx is an answer like any other
/// that is not 200, and refused.
fn client() -> Result<reqwest::Client, &'static str> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| said::DOWNLOAD)
}

/// [`Reach::get`] on the network.
pub(crate) async fn http_get(
    url: &str,
    most: u64,
    into: Option<&Path>,
    received: &AtomicU64,
) -> Result<Vec<u8>, &'static str> {
    use futures_util::StreamExt;
    use std::io::Write;
    let response = client()?
        .get(url)
        .send()
        .await
        .map_err(|_| said::DOWNLOAD)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(said::DOWNLOAD);
    }
    if response
        .content_length()
        .is_some_and(|length| length > most)
    {
        return Err(said::TOO_LARGE);
    }
    let mut file = match into {
        Some(path) => Some(std::fs::File::create(path).map_err(|_| said::DISK)?),
        None => None,
    };
    let mut body = Vec::new();
    let mut count: u64 = 0;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| said::DOWNLOAD)?;
        count = count.saturating_add(chunk.len() as u64);
        if count > most {
            return Err(said::TOO_LARGE);
        }
        match &mut file {
            Some(file) => file.write_all(&chunk).map_err(|_| said::DISK)?,
            None => body.extend_from_slice(&chunk),
        }
        received.store(count, Ordering::Relaxed);
    }
    if let Some(file) = &mut file {
        file.flush().map_err(|_| said::DISK)?;
    }
    Ok(body)
}

#[async_trait]
impl Reach for System {
    async fn get(
        &self,
        url: &str,
        most: u64,
        into: Option<&Path>,
        received: &AtomicU64,
    ) -> Result<Vec<u8>, &'static str> {
        http_get(url, most, into, received).await
    }

    async fn signed(&self, vendor: &Vendor, program: &Path) -> Result<(), &'static str> {
        if !cfg!(target_os = "macos") {
            return Ok(());
        }
        let program = program.to_str().ok_or(said::SIGNATURE)?;
        let cwd = std::env::temp_dir();
        let run = super::plan::child::Run {
            args: &codesign_args(vendor, program),
            env: &[],
            extra: &[],
            remove: &[],
            cwd: &cwd,
            bound: CHECK_BOUND,
            most: 64 * 1024,
            keep_stderr: false,
        };
        match run.run(Path::new("/usr/bin/codesign")).await {
            Ok(ran) if ran.success => Ok(()),
            _ => Err(said::SIGNATURE),
        }
    }

    async fn version(&self, vendor: &Vendor, program: &Path) -> Option<String> {
        let cwd = std::env::temp_dir();
        let run = super::plan::child::Run {
            args: &["--version"],
            env: &[],
            extra: vendor.no_self_update,
            remove: &[],
            cwd: &cwd,
            bound: CHECK_BOUND,
            most: 4 * 1024,
            keep_stderr: false,
        };
        let ran = run.run(program).await.ok().filter(|ran| ran.success)?;
        super::updates::version_in(&String::from_utf8_lossy(&ran.stdout))
    }
}

// -- the copies on disk --------------------------------------------------------

/// Where `vendor`'s copies live: one folder per version.
pub(crate) fn vendor_dir(root: &Path, vendor: &Vendor) -> PathBuf {
    crate::paths::managed_agents_dir(root).join(vendor.id)
}

/// The program of the copy of `version`.
fn program_in(root: &Path, vendor: &Vendor, version: &str) -> PathBuf {
    vendor_dir(root, vendor).join(version).join(vendor.command)
}

/// Every copy on disk, newest first: a folder named by a plain version with
/// its program in it. A scratch folder, or anything else, is none.
pub(crate) fn installed(root: &Path, vendor: &Vendor) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(vendor_dir(root, vendor))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let version = entry.file_name().to_str()?.to_string();
            let program = entry.path().join(vendor.command);
            let file = std::fs::symlink_metadata(&program).ok()?.is_file();
            (plain_version(&version) && file).then_some((version, program))
        })
        .collect();
    found.sort_by(|(a, _), (b, _)| {
        if super::updates::newer(a, b) {
            std::cmp::Ordering::Less
        } else if super::updates::newer(b, a) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    found
}

/// The copy a session starts on: the newest, at the floor or above.
pub(crate) fn newest(root: &Path, vendor: &Vendor) -> Option<(String, PathBuf)> {
    installed(root, vendor)
        .into_iter()
        .next()
        .filter(|(version, _)| !super::updates::newer(vendor.floor, version))
}

/// Whether `program` is one of Hotline's own copies, of any vendor.
pub(crate) fn is_managed(root: &Path, program: &Path) -> bool {
    program.starts_with(crate::paths::managed_agents_dir(root))
}

// -- what runs on a copy -------------------------------------------------------

/// The copies sessions are running on now, by program, and how many each.
static HELD: Mutex<Vec<(PathBuf, usize)>> = Mutex::new(Vec::new());

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A session running on a copy: the copy is not removed while one is held.
#[derive(Debug)]
pub(crate) struct Hold(PathBuf);

impl Drop for Hold {
    fn drop(&mut self) {
        let mut held = lock(&HELD);
        if let Some(at) = held.iter().position(|(path, _)| *path == self.0) {
            held[at].1 -= 1;
            if held[at].1 == 0 {
                held.remove(at);
            }
        }
    }
}

/// Holds `program` while a session runs on it, when it is one of Hotline's
/// own copies under `root`.
pub(crate) fn hold(root: &Path, program: &Path) -> Option<Hold> {
    if !is_managed(root, program) {
        return None;
    }
    let mut held = lock(&HELD);
    match held.iter_mut().find(|(path, _)| path == program) {
        Some((_, count)) => *count += 1,
        None => held.push((program.to_path_buf(), 1)),
    }
    Some(Hold(program.to_path_buf()))
}

fn in_use(folder: &Path) -> bool {
    lock(&HELD).iter().any(|(path, _)| path.starts_with(folder))
}

/// Removes every copy but the newest that nothing runs on, and any scratch
/// an interrupted install left. Best effort.
pub(crate) fn prune(root: &Path, vendor: &Vendor) {
    let keep = installed(root, vendor)
        .into_iter()
        .next()
        .map(|(version, _)| vendor_dir(root, vendor).join(version));
    let Ok(entries) = std::fs::read_dir(vendor_dir(root, vendor)) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // A scratch folder is an install under way, or one cut off; only
        // the lock below knows which, so it goes only with the next install.
        if name.starts_with(SCRATCH) || name == LATEST || Some(&path) == keep.as_ref() {
            continue;
        }
        if path.is_dir() && !in_use(&path) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

// -- what the vendor publishes now --------------------------------------------

/// The version the last check found published, kept beside the copies.
const LATEST: &str = "latest.json";

/// The version the last check found, when it was a plain one.
pub(crate) fn latest_seen(root: &Path, vendor: &Vendor) -> Option<String> {
    let bytes = std::fs::read(vendor_dir(root, vendor).join(LATEST)).ok()?;
    let version: String = serde_json::from_slice(&bytes).ok()?;
    plain_version(&version).then_some(version)
}

/// Reads the vendor's manifest for this machine, and keeps the version it
/// names for the Updates screen. Only for a vendor Hotline has installed a
/// copy of: Hotline updates what it installed and asks about nothing else.
/// Fetches no program.
pub(crate) async fn check(root: &Path, reach: &dyn Reach) {
    for vendor in VENDORS {
        if installed(root, vendor).is_empty() {
            continue;
        }
        prune(root, vendor);
        let Some(platform) = platform(vendor) else {
            continue;
        };
        let Ok(manifest) = fetch_manifest(vendor, platform, reach).await else {
            continue;
        };
        if let Ok(bytes) = serde_json::to_vec(&manifest.version) {
            let path = vendor_dir(root, vendor).join(LATEST);
            let partial = path.with_extension(format!("{}.partial", uuid::Uuid::new_v4()));
            if std::fs::write(&partial, bytes)
                .and_then(|()| std::fs::rename(&partial, &path))
                .is_err()
            {
                let _ = std::fs::remove_file(&partial);
            }
        }
    }
}

async fn fetch_manifest(
    vendor: &Vendor,
    platform: &Platform,
    reach: &dyn Reach,
) -> Result<Manifest, &'static str> {
    let body = reach
        .get(
            &manifest_url(vendor, platform),
            MANIFEST_MOST,
            None,
            &AtomicU64::new(0),
        )
        .await
        .map_err(|_| said::NO_MANIFEST)?;
    read_manifest(&body)
}

// -- an install ----------------------------------------------------------------

/// Installs the version the vendor publishes now for `platform`, when it is
/// newer than every copy here, and answers the version installed. The
/// order of its checks is the module's.
pub(crate) async fn install(
    root: &Path,
    vendor: &'static Vendor,
    platform: &Platform,
    reach: &dyn Reach,
    received: &AtomicU64,
) -> Result<String, &'static str> {
    let manifest = fetch_manifest(vendor, platform, reach).await?;
    if super::updates::newer(vendor.floor, &manifest.version) {
        return Err(said::BELOW_FLOOR);
    }
    if let Some((have, _)) = installed(root, vendor).into_iter().next() {
        if super::updates::newer(&have, &manifest.version) {
            return Err(said::DOWNGRADE);
        }
        if have == manifest.version {
            return Ok(have);
        }
    }
    if !archive_url_fits(vendor, platform, &manifest.version, &manifest.url) {
        return Err(said::BAD_ADDRESS);
    }

    let folder = vendor_dir(root, vendor);
    std::fs::create_dir_all(&folder).map_err(|_| said::DISK)?;
    // One set-up runs at a time ([`Setups`]), so any scratch here is one a
    // desk stopped mid-install left behind.
    for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(SCRATCH) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    let scratch = tempfile::Builder::new()
        .prefix(SCRATCH)
        .tempdir_in(&folder)
        .map_err(|_| said::DISK)?;
    let download = scratch.path().join("download");
    reach
        .get(&manifest.url, ARCHIVE_MOST, Some(&download), received)
        .await?;
    let digest = {
        let path = download.clone();
        tokio::task::spawn_blocking(move || sha512_of(&path))
            .await
            .map_err(|_| said::HASH)??
    };
    if !digest.eq_ignore_ascii_case(&manifest.sha512) {
        return Err(said::HASH);
    }

    let unpacked = scratch.path().join("unpacked");
    {
        let (from, into) = (download.clone(), unpacked.clone());
        tokio::task::spawn_blocking(move || {
            let file = std::fs::File::open(&from).map_err(|_| said::UNPACK)?;
            std::fs::create_dir_all(&into).map_err(|_| said::DISK)?;
            super::install::untar(flate2::read::GzDecoder::new(file), &into, UNPACKED_MOST)
                .map_err(|_| said::UNPACK)
        })
        .await
        .map_err(|_| said::UNPACK)??;
    }
    let entry = unpacked.join(vendor.entry);
    if !std::fs::symlink_metadata(&entry).is_ok_and(|meta| meta.is_file()) {
        return Err(said::UNPACK);
    }
    let ready = scratch.path().join("ready");
    std::fs::create_dir_all(&ready).map_err(|_| said::DISK)?;
    let program = ready.join(vendor.command);
    std::fs::rename(&entry, &program).map_err(|_| said::DISK)?;
    let _ = std::fs::remove_file(&download);
    super::install::executable(&program).map_err(|_| said::DISK)?;

    // Nothing of it has run yet. Its signature first, then its word.
    reach.signed(vendor, &program).await?;
    if reach.version(vendor, &program).await.as_deref() != Some(manifest.version.as_str()) {
        return Err(said::VERSION);
    }

    let target = folder.join(&manifest.version);
    if let Err(_error) = std::fs::rename(&ready, &target)
        && !program_in(root, vendor, &manifest.version).is_file()
    {
        return Err(said::DISK);
    }
    drop(scratch);
    prune(root, vendor);
    if let Ok(bytes) = serde_json::to_vec(&manifest.version) {
        let _ = std::fs::write(folder.join(LATEST), bytes);
    }
    Ok(manifest.version)
}

fn sha512_of(path: &Path) -> Result<String, &'static str> {
    let mut file = std::fs::File::open(path).map_err(|_| said::HASH)?;
    let mut hasher = Sha512::new();
    std::io::copy(&mut file, &mut hasher).map_err(|_| said::HASH)?;
    Ok(hex::encode(hasher.finalize()))
}

// -- the owner's setups ----------------------------------------------------------

/// One vendor's setup, while one runs or after one failed.
#[derive(Clone)]
enum Job {
    Running(Arc<AtomicU64>),
    Failed(&'static str),
}

/// The setups the owner asked for, one at a time per vendor.
pub(crate) struct Setups {
    reach: Mutex<Arc<dyn Reach>>,
    jobs: Mutex<HashMap<&'static str, Job>>,
}

impl Default for Setups {
    fn default() -> Self {
        Self::new(Arc::new(System))
    }
}

impl Setups {
    pub(crate) fn new(reach: Arc<dyn Reach>) -> Self {
        Self {
            reach: Mutex::new(reach),
            jobs: Mutex::default(),
        }
    }

    /// Sets up on a scripted machine from now on.
    #[cfg(test)]
    #[cfg_attr(
        not(unix),
        allow(dead_code, reason = "used only by tests that run on unix")
    )]
    pub(crate) fn use_reach(&self, reach: Arc<dyn Reach>) {
        *lock(&self.reach) = reach;
    }

    /// Where `backend_id`'s setup stands.
    pub(crate) fn status(&self, root: &Path, backend_id: &str) -> Result<HarnessSetup, String> {
        let vendor = vendor_of(backend_id).ok_or(said::NOT_OFFERED)?;
        let job = lock(&self.jobs).get(vendor.id).cloned();
        let newest = newest(root, vendor);
        let latest = latest_seen(root, vendor).filter(|latest| {
            newest
                .as_ref()
                .is_some_and(|(have, _)| super::updates::newer(latest, have))
        });
        let own = super::registry::own_agy().is_some() && vendor.id == AGY.id;
        let (state, received, error) = match job {
            Some(Job::Running(received)) => (
                HarnessSetupState::Installing,
                Some(received.load(Ordering::Relaxed)),
                None,
            ),
            Some(Job::Failed(reason)) => (HarnessSetupState::Failed, None, Some(reason)),
            None if own => (HarnessSetupState::Own, None, None),
            None if newest.is_some() => (HarnessSetupState::Installed, None, None),
            None if platform(vendor).is_none() => (
                HarnessSetupState::Unavailable,
                None,
                Some(said::NOT_OFFERED),
            ),
            None => (HarnessSetupState::Missing, None, None),
        };
        Ok(HarnessSetup {
            backend_id: backend_id.to_string(),
            state,
            version: newest.map(|(version, _)| version),
            latest,
            received_bytes: received,
            error: error.map(str::to_string),
        })
    }

    /// Starts setting up `backend_id`'s CLI: the newest the vendor publishes,
    /// when it is newer than the copy here. Answers at once with the setup
    /// under way; [`Setups::status`] follows it. Refused while one runs, and
    /// where the person's own copy is new enough, which is always preferred.
    pub(crate) fn start(
        self: &Arc<Self>,
        root: &Path,
        backend_id: &str,
    ) -> Result<HarnessSetup, String> {
        let job = self.claim(backend_id)?;
        let setups = self.clone();
        let data = root.to_path_buf();
        tokio::spawn(async move {
            // Its outcome is kept for `status`.
            let _ = setups.finish(&data, job).await;
        });
        self.status(root, backend_id)
    }

    /// Sets `backend_id`'s CLI up now, as [`Setups::start`] does, and answers
    /// when done: the Updates screen's Update for Hotline's own copy, which
    /// waits as every update there does. The version in place after it.
    pub(crate) async fn run(&self, root: &Path, backend_id: &str) -> Result<String, String> {
        let job = self.claim(backend_id)?;
        self.finish(root, job).await.map_err(str::to_string)
    }

    /// Marks `backend_id`'s set-up running, or says why it may not run.
    fn claim(&self, backend_id: &str) -> Result<Claimed, String> {
        let vendor = vendor_of(backend_id).ok_or(said::NOT_OFFERED)?;
        let platform = platform(vendor).ok_or(said::NOT_OFFERED)?;
        if vendor.id == AGY.id && super::registry::own_agy().is_some() {
            return Err(said::OWN.to_string());
        }
        let received = Arc::new(AtomicU64::new(0));
        let mut jobs = lock(&self.jobs);
        if matches!(jobs.get(vendor.id), Some(Job::Running(_))) {
            return Err(said::BUSY.to_string());
        }
        jobs.insert(vendor.id, Job::Running(received.clone()));
        Ok(Claimed {
            vendor,
            platform,
            received,
        })
    }

    async fn finish(&self, root: &Path, job: Claimed) -> Result<String, &'static str> {
        let reach = lock(&self.reach).clone();
        // A request dropped mid-download (the window closed, the answer
        // given up on) leaves no setup marked running for good.
        let mut settling = Settling {
            jobs: &self.jobs,
            vendor: job.vendor.id,
            received: job.received.clone(),
            settled: false,
        };
        let done = install(
            root,
            job.vendor,
            job.platform,
            reach.as_ref(),
            &job.received,
        )
        .await;
        settling.settled = true;
        let mut jobs = lock(&self.jobs);
        match &done {
            Ok(_) => jobs.remove(job.vendor.id),
            Err(reason) => jobs.insert(job.vendor.id, Job::Failed(reason)),
        };
        done
    }
}

/// A set-up under way, which takes its own running mark away when it is
/// dropped before it settles; a later set-up's mark is left alone.
struct Settling<'a> {
    jobs: &'a Mutex<HashMap<&'static str, Job>>,
    vendor: &'static str,
    received: Arc<AtomicU64>,
    settled: bool,
}

impl Drop for Settling<'_> {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        let mut jobs = lock(self.jobs);
        if matches!(jobs.get(self.vendor), Some(Job::Running(received)) if Arc::ptr_eq(received, &self.received))
        {
            jobs.remove(self.vendor);
        }
    }
}

/// A set-up marked running.
struct Claimed {
    vendor: &'static Vendor,
    platform: &'static Platform,
    received: Arc<AtomicU64>,
}

/// What a session started on one of Hotline's own copies that is behind is
/// told on its tape: the newer version, which the Updates screen sets up.
pub(crate) fn behind_notice(root: &Path, backend_id: &str, program: &Path) -> Option<String> {
    let latest = behind(root, backend_id, program)?;
    let vendor = vendor_of(backend_id)?;
    Some(format!("{} {latest} is available", vendor.command))
}

/// The newer version the last daily check found, when `program` is one of
/// Hotline's own copies and older than it: what a session started on it is
/// told.
pub(crate) fn behind(root: &Path, backend_id: &str, program: &Path) -> Option<String> {
    let vendor = vendor_of(backend_id)?;
    if !program.starts_with(vendor_dir(root, vendor)) {
        return None;
    }
    let version = program.parent()?.file_name()?.to_str()?;
    latest_seen(root, vendor).filter(|latest| super::updates::newer(latest, version))
}

#[cfg(test)]
pub(crate) mod tests;
