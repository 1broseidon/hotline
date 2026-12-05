//! The archive itself: a gzipped tar of `hotline-backup.json` (what made it),
//! then each file under `data/`, then `manifest.json` (every file's size and
//! SHA-256). Writing streams each file once, hashing as it goes, which is
//! why the manifest comes last; reading checks the header before any data
//! and the manifest after it, and an archive is untrusted input throughout.

use super::{FILE_DIRS, ROOT_FILES, STREAM_DIRS};
use crate::contract::BackupSummary;
use flate2::Compression;
use flate2::bufread::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

pub(super) const FORMAT: &str = "hotline-backup";
/// The one layout this build reads and writes. A later layout gets a new
/// number, and this build refuses it rather than half-reading it.
pub(super) const FORMAT_VERSION: u32 = 1;
const HEADER: &str = "hotline-backup.json";
const MANIFEST: &str = "manifest.json";
const DATA: &str = "data/";

/// The header is a handful of fields.
const HEADER_MAX: u64 = 64 * 1024;
/// The manifest names every file with its size and hash, about 180 bytes for
/// a file deep in a workspace's `node_modules`: so a million files, past
/// what [`ENTRIES_MAX`] lets in. A desk with 139,000 workspace files writes
/// about 25 MiB. It is parsed straight from the archive, never held as bytes,
/// and checked off against what was read as it goes.
pub(super) const MANIFEST_MAX: u64 = 256 << 20;
/// The room stream is read whole, in memory, to count what the backup holds.
const ROOM_MAX: u64 = 64 << 20;
const ENTRIES_MAX: usize = 1_000_000;
/// Room on the disk beyond twice what an archive unpacks to: the unpacked
/// files and the backup made before restoring each take up to that much.
const SPARE: u64 = 64 << 20;
const PATH_MAX: usize = 1024;
const NAME_MAX: usize = 255;
/// Past the first `RATIO_FLOOR` bytes unpacked, an archive may unpack to no
/// more than `RATIO_MAX` times what has been read of it. Conversations
/// compress about tenfold; a file of zeros a thousandfold.
const RATIO_MAX: u64 = 200;
const RATIO_FLOOR: u64 = 64 << 20;

/// What made an archive, read before anything else in it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Header {
    pub format: String,
    pub format_version: u32,
    pub app_version: String,
    pub created_at: i64,
    pub desk_name: String,
    /// The data directory it was made from, so a teammate whose folder was
    /// under it is moved under the directory it is restored into.
    pub data_dir: String,
    /// What its files come to, unpacked: no more is unpacked, and a restore
    /// is refused before it starts when the disk cannot hold it twice.
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Manifest {
    pub entries: Vec<ManifestEntry>,
    /// What was in the room but not carried, and why: a link, a socket, a
    /// name another system could not hold.
    #[serde(default)]
    pub left_out: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ManifestEntry {
    /// Relative to the data directory, `/` between its parts.
    pub path: String,
    pub size: u64,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exec: bool,
}

/// One file to put in an archive: the path it has in the data directory,
/// the folder that path is read beneath now (the data directory, or the
/// private copy of the streams), and its size when it was listed, which is
/// the most of it that is carried.
pub(super) struct Source {
    pub path: String,
    pub base: PathBuf,
    pub exec: bool,
    pub size: u64,
}

/// What `write` wrote: its list of files, and the SHA-256 of the bytes it
/// wrote, which is what a desk records as its own (never what it reads back
/// from the path afterwards, which anything may have replaced meanwhile).
pub(super) struct Written {
    pub manifest: Manifest,
    pub digest: String,
}

/// Writes `sources` to `dest` through a file beside it, renamed into place
/// once whole and on disk, so `dest` is either the old file or the new one.
pub(super) fn write(
    dest: &Path,
    header: &Header,
    sources: &[Source],
    left_out: Vec<String>,
) -> Result<Written, String> {
    let parent = dest
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let partial = tempfile::Builder::new()
        .prefix(".hotline-backup-")
        .suffix(".partial")
        .tempfile_in(parent)
        .map_err(|error| format!("{} cannot be written: {error}", parent.display()))?;
    let written = write_to(partial.as_file(), header, sources, left_out)?;
    partial
        .as_file()
        .sync_all()
        .map_err(|error| format!("The backup could not be written to disk: {error}"))?;
    partial
        .persist(dest)
        .map_err(|error| format!("{} could not be written: {}", dest.display(), error.error))?;
    Ok(written)
}

fn write_to(
    out: &File,
    header: &Header,
    sources: &[Source],
    left_out: Vec<String>,
) -> Result<Written, String> {
    let failed = |error: io::Error| format!("The backup could not be written: {error}");
    let mut tar = tar::Builder::new(GzEncoder::new(
        io::BufWriter::new(Hashing {
            inner: out,
            hash: Sha256::new(),
            read: 0,
        }),
        Compression::default(),
    ));
    let at = u64::try_from(header.created_at / 1000).unwrap_or(0);
    let bytes = serde_json::to_vec_pretty(header).map_err(|error| error.to_string())?;
    append(&mut tar, HEADER, &bytes, at, false).map_err(failed)?;
    let mut entries = Vec::with_capacity(sources.len());
    let mut left_out = left_out;
    for source in sources {
        match append_file(&mut tar, source, at)? {
            Some(entry) => entries.push(entry),
            None => left_out.push(format!("{} (a link or a device, not a file)", source.path)),
        }
    }
    let manifest = Manifest { entries, left_out };
    let bytes = serde_json::to_vec(&manifest).map_err(|error| error.to_string())?;
    append(&mut tar, MANIFEST, &bytes, at, false).map_err(failed)?;
    let hashing = tar
        .into_inner()
        .and_then(GzEncoder::finish)
        .and_then(|buffered| {
            buffered
                .into_inner()
                .map_err(io::IntoInnerError::into_error)
        })
        .map_err(failed)?;
    Ok(Written {
        manifest,
        digest: hex::encode(hashing.hash.finalize()),
    })
}

fn header_for(size: u64, at: u64, exec: bool) -> tar::Header {
    let mut header = tar::Header::new_ustar();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_size(size);
    header.set_mode(if exec { 0o700 } else { 0o600 });
    header.set_mtime(at);
    header
}

fn append<W: Write>(
    tar: &mut tar::Builder<W>,
    name: &str,
    bytes: &[u8],
    at: u64,
    exec: bool,
) -> io::Result<()> {
    let mut header = header_for(bytes.len() as u64, at, exec);
    tar.append_data(&mut header, name, bytes)
}

/// One file, read once and never through a link: the walk listed a plain
/// file, but a teammate may have swapped it for a link since, so it is
/// opened without following one and is nothing when it is not a file now.
/// At most its listed size is carried; exactly that many bytes are written
/// and hashed, and a file that shrank meanwhile is an error rather than a
/// torn entry.
fn append_file<W: Write>(
    tar: &mut tar::Builder<W>,
    source: &Source,
    at: u64,
) -> Result<Option<ManifestEntry>, String> {
    let failed = |error: io::Error| format!("{} could not be read: {error}", source.path);
    let Some(file) = open_plain(&source.base, &source.path).map_err(failed)? else {
        return Ok(None);
    };
    let size = file.metadata().map_err(failed)?.len().min(source.size);
    let mut header = header_for(size, at, source.exec);
    let mut reading = Hashing {
        inner: file.take(size),
        hash: Sha256::new(),
        read: 0,
    };
    tar.append_data(&mut header, format!("{DATA}{}", source.path), &mut reading)
        .map_err(|error| format!("{} could not be backed up: {error}", source.path))?;
    if reading.read != size {
        return Err(format!(
            "{} changed while it was being backed up. Try again.",
            source.path
        ));
    }
    Ok(Some(ManifestEntry {
        path: source.path.clone(),
        size,
        sha256: hex::encode(reading.hash.finalize()),
        exec: source.exec,
    }))
}

/// The file at `rel` beneath `base` when it is a plain file now, opened one
/// name at a time without following a link at any of them: a teammate that
/// swaps its file, or a folder above it, for a link while a backup runs gets
/// nothing through it. Nothing when any step is a link, or the last is a
/// folder or a device.
#[cfg(unix)]
fn open_plain(base: &Path, rel: &str) -> io::Result<Option<File>> {
    let mut dir = File::open(base)?;
    let parts: Vec<&str> = rel.split('/').collect();
    let Some((last, folders)) = parts.split_last() else {
        return Ok(None);
    };
    for folder in folders {
        match open_at(&dir, folder, libc::O_DIRECTORY) {
            Ok(next) => dir = next,
            Err(error) if refused_link(&error) => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    let file = match open_at(&dir, last, libc::O_NONBLOCK) {
        Ok(file) => file,
        Err(error) if refused_link(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(file.metadata()?.is_file().then_some(file))
}

/// `name` in the folder `dir` is open, read only, never through a link.
#[cfg(unix)]
fn open_at(dir: &File, name: &str, flags: libc::c_int) -> io::Result<File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let name = std::ffi::CString::new(name).map_err(io::Error::other)?;
    // SAFETY: `dir` is an open folder and `name` a NUL-terminated string,
    // both alive for the call; the call reads them and returns a new
    // descriptor or -1.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | flags,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` was just returned by openat and nothing else owns it.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// A link where a folder or a file was: `O_NOFOLLOW` refuses one as the last
/// name (`ELOOP`) and as a folder on the way (`ENOTDIR`).
#[cfg(unix)]
fn refused_link(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR))
}

/// On Windows the file is opened as itself if it is a link, and is carried
/// only when the folder it resolves to is still beneath `base`.
#[cfg(not(unix))]
fn open_plain(base: &Path, rel: &str) -> io::Result<Option<File>> {
    let path = base.join(rel);
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0020_0000);
    let file = options.open(&path)?;
    let inside = match (dunce::canonicalize(&path), dunce::canonicalize(base)) {
        (Ok(path), Ok(base)) => path.starts_with(base),
        _ => false,
    };
    Ok((inside && file.metadata()?.is_file()).then_some(file))
}

struct Hashing<R> {
    inner: R,
    hash: Sha256,
    read: u64,
}

/// Bytes written are hashed on their way, as bytes read are.
impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hash.update(&buf[..n]);
        self.read += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hash.update(&buf[..n]);
        self.read += n as u64;
        Ok(n)
    }
}

/// What reading an archive found, every byte checked.
pub(super) struct Opened {
    pub header: Header,
    pub summary: BackupSummary,
    /// The room stream's bytes, as the archive has them.
    pub room: Option<Vec<u8>>,
}

/// Reads the archive at `path` whole and checks it, writing each file under
/// `into` when given (a directory this call may fill, and that the caller
/// throws away on an error), else only hashing it.
pub(super) fn read(path: &Path, into: Option<&Path>) -> Result<Opened, String> {
    let file =
        File::open(path).map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
    let counted = Counted {
        inner: file,
        read: 0,
        hash: Sha256::new(),
    };
    let decoder = GzDecoder::new(BufReader::new(counted));
    let mut archive = tar::Archive::new(Bounded {
        inner: decoder,
        out: 0,
    });
    let mut reading = Reading::default();
    let entries = archive
        .entries()
        .map_err(|error| not_a_backup(&error.to_string()))?;
    for entry in entries {
        let entry = entry.map_err(|error| not_a_backup(&error.to_string()))?;
        reading.entry(entry, into)?;
    }
    let (Some(header), Some(manifest)) = (reading.header.take(), reading.manifest.take()) else {
        return Err(not_a_backup("its header or its list of files is missing"));
    };
    reading.check(&manifest)?;
    if reading.room.is_none() {
        return Err(not_a_backup("it holds no room stream"));
    }

    // The rest of the stream, to its end: past the tar's end only the zeros
    // that pad it, then the gzip trailer, where a damaged archive shows, and
    // nothing after that.
    let mut decoder = archive.into_inner();
    let mut rest = [0u8; 64 * 1024];
    loop {
        let n = decoder
            .read(&mut rest)
            .map_err(|error| not_a_backup(&error.to_string()))?;
        if n == 0 {
            break;
        }
        if rest[..n].iter().any(|byte| *byte != 0) {
            return Err(not_a_backup("something follows its end"));
        }
    }
    let mut buffered = decoder.inner.into_inner();
    if !buffered
        .fill_buf()
        .map_err(|error| not_a_backup(&error.to_string()))?
        .is_empty()
    {
        return Err(not_a_backup("something follows its end"));
    }
    let digest = hex::encode(buffered.into_inner().hash.finalize());

    let summary = summarize(&header, &manifest.entries, reading.room.as_deref(), digest);
    Ok(Opened {
        header,
        summary,
        room: reading.room,
    })
}

fn not_a_backup(why: &str) -> String {
    format!("This is not a Hotline backup that can be restored: {why}.")
}

/// The file's bytes as read, counted and hashed, under the decompressor.
struct Counted {
    inner: File,
    read: u64,
    hash: Sha256,
}

impl Read for Counted {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read += n as u64;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}

/// The unpacked stream, refused once it outgrows what was read of the file
/// by more than any real backup does.
struct Bounded {
    inner: GzDecoder<BufReader<Counted>>,
    out: u64,
}

impl Read for Bounded {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.out += n as u64;
        let read = self.inner.get_ref().get_ref().read;
        if self.out > RATIO_FLOOR && self.out / read.max(1) > RATIO_MAX {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "it unpacks to far more than its size",
            ));
        }
        Ok(n)
    }
}

#[derive(Default)]
struct Reading {
    header: Option<Header>,
    manifest: Option<Manifest>,
    seen: usize,
    /// Each file's path, size and hash, as read.
    found: BTreeMap<String, (u64, [u8; 32])>,
    /// Each path folded to lower case, because a Mac's and a Windows disk
    /// hold `A` and `a` as one file.
    folded: HashSet<String>,
    room: Option<Vec<u8>>,
    /// What its files have come to so far, unpacked.
    unpacked: u64,
}

impl Reading {
    fn entry<R: Read>(
        &mut self,
        mut entry: tar::Entry<'_, R>,
        into: Option<&Path>,
    ) -> Result<(), String> {
        self.seen += 1;
        if self.seen > ENTRIES_MAX {
            return Err(not_a_backup("it holds too many files"));
        }
        if self.manifest.is_some() {
            return Err(not_a_backup("something follows its list of files"));
        }
        let kind = entry.header().entry_type();
        let name = String::from_utf8(entry.path_bytes().into_owned())
            .map_err(|_| not_a_backup("a name in it is not text"))?;
        if kind != tar::EntryType::Regular {
            return Err(not_a_backup(&format!(
                "{} is not a plain file",
                shown(&name)
            )));
        }
        let size = entry.size();
        if self.header.is_none() {
            if name != HEADER || size > HEADER_MAX {
                return Err(not_a_backup(
                    "it does not start with a Hotline backup's header",
                ));
            }
            let header: Header = serde_json::from_slice(&read_all(&mut entry, size)?)
                .map_err(|_| not_a_backup("its header cannot be read"))?;
            check_header(&header)?;
            if let Some(into) = into {
                check_room_for(into, header.size)?;
            }
            self.header = Some(header);
            return Ok(());
        }
        if name == MANIFEST {
            if size > MANIFEST_MAX {
                return Err(not_a_backup("its list of files is too long"));
            }
            self.manifest = Some(parse_manifest(&mut entry)?);
            return Ok(());
        }
        let path = name
            .strip_prefix(DATA)
            .ok_or_else(|| not_a_backup(&format!("{} is outside its data", shown(&name))))?;
        check_path(path).map_err(|why| not_a_backup(&format!("{}: {why}", shown(&name))))?;
        if !self.folded.insert(path.to_lowercase()) {
            return Err(not_a_backup(&format!("{} is in it twice", shown(&name))));
        }
        let mut hash = Sha256::new();
        let mut room = Vec::new();
        let is_room = path == "room.jsonl";
        if is_room && size > ROOM_MAX {
            return Err(not_a_backup("its room stream is too large"));
        }
        let said = self.header.as_ref().map_or(0, |header| header.size);
        self.unpacked = self.unpacked.saturating_add(size);
        if self.unpacked > said {
            return Err(not_a_backup("it unpacks to more than its header says"));
        }
        let mut sink = match into {
            Some(root) => Some(create_new(&root.join(path))?),
            None => None,
        };
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|error| not_a_backup(&error.to_string()))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            hash.update(&buf[..n]);
            if is_room {
                room.extend_from_slice(&buf[..n]);
            }
            if let Some(file) = sink.as_mut() {
                file.write_all(&buf[..n])
                    .map_err(|error| format!("The backup could not be unpacked: {error}"))?;
            }
        }
        if total != size {
            return Err(not_a_backup(&format!("{} is cut short", shown(&name))));
        }
        if let Some(file) = sink {
            if entry.header().mode().is_ok_and(|mode| mode & 0o100 != 0) {
                mark_executable(&file);
            }
            file.sync_all()
                .map_err(|error| format!("The backup could not be unpacked: {error}"))?;
        }
        if is_room {
            self.room = Some(room);
        }
        self.found
            .insert(path.to_string(), (size, hash.finalize().into()));
        Ok(())
    }

    /// Every file the manifest names is the one read, and nothing else was:
    /// each entry is checked off against what was read, so nothing is held
    /// twice.
    fn check(&mut self, manifest: &Manifest) -> Result<(), String> {
        let mut checked: HashSet<&str> = HashSet::with_capacity(manifest.entries.len());
        for entry in &manifest.entries {
            let mut listed = [0u8; 32];
            let readable = hex::decode_to_slice(&entry.sha256, &mut listed).is_ok();
            match self.found.remove(&entry.path) {
                Some((size, hash)) if readable && size == entry.size && hash == listed => {
                    checked.insert(&entry.path);
                }
                Some(_) => return Err(not_a_backup("a file in it is not the file it lists")),
                None if checked.contains(entry.path.as_str()) => {
                    return Err(not_a_backup(&format!(
                        "{} is listed twice",
                        shown(&entry.path)
                    )));
                }
                None => {
                    return Err(not_a_backup(&format!(
                        "{} is listed but missing",
                        shown(&entry.path)
                    )));
                }
            }
        }
        if let Some(path) = self.found.keys().next() {
            return Err(not_a_backup(&format!(
                "{} is in it but not listed",
                shown(path)
            )));
        }
        Ok(())
    }
}

/// The list of files, parsed as it is read.
pub(super) fn parse_manifest(reader: impl Read) -> Result<Manifest, String> {
    serde_json::from_reader(io::BufReader::new(reader.take(MANIFEST_MAX)))
        .map_err(|_| not_a_backup("its list of files cannot be read"))
}

fn shown(name: &str) -> String {
    let mut shown: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
    if shown.is_empty() {
        shown = "a file".into();
    }
    format!("\"{shown}\"")
}

fn read_all<R: Read>(entry: &mut tar::Entry<'_, R>, size: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
    entry
        .read_to_end(&mut bytes)
        .map_err(|error| not_a_backup(&error.to_string()))?;
    Ok(bytes)
}

/// Refuses, before anything is unpacked, a restore the disk under `into`
/// cannot hold twice: the unpacked files, and the backup of the desk made
/// before restoring. Where the free space cannot be read, nothing is refused.
fn check_room_for(into: &Path, size: u64) -> Result<(), String> {
    let Some(free) = free_bytes(into) else {
        return Ok(());
    };
    let needed = size.saturating_mul(2).saturating_add(SPARE);
    if free < needed {
        return Err(format!(
            "This backup unpacks to {} MB, and the disk holding Hotline's data has {} MB free; a restore needs about {} MB. Make room, then try again.",
            size >> 20,
            free >> 20,
            needed >> 20
        ));
    }
    Ok(())
}

#[cfg(unix)]
pub(super) fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: statvfs is a plain C struct of integers, for which all zeros is
    // a valid value.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is a NUL-terminated string that outlives the call, and
    // `stat` is a struct statvfs the call fills and nothing else holds.
    if unsafe { libc::statvfs(path.as_ptr(), &raw mut stat) } != 0 {
        return None;
    }
    #[allow(
        clippy::useless_conversion,
        reason = "the field widths differ by platform"
    )]
    Some(u64::from(stat.f_bavail).saturating_mul(u64::from(stat.f_frsize)))
}

/// The space this user may still write on the disk holding `path`, a folder,
/// quotas counted, as Windows reports it.
#[cfg(windows)]
pub(super) fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available = 0u64;
    // SAFETY: `wide` is a NUL-terminated UTF-16 path that outlives the call,
    // `available` is a local the call fills, and the totals it may skip are
    // passed as null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &raw mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

#[cfg(not(any(unix, windows)))]
pub(super) fn free_bytes(_path: &Path) -> Option<u64> {
    None
}

fn check_header(header: &Header) -> Result<(), String> {
    if header.format != FORMAT {
        return Err(not_a_backup("its header names another format"));
    }
    if header.format_version > FORMAT_VERSION {
        return Err(format!(
            "This backup was made in a newer layout ({}) than this Hotline reads ({FORMAT_VERSION}). Update Hotline, then restore it.",
            header.format_version
        ));
    }
    let ours = semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("the build's own version");
    let theirs = semver::Version::parse(&header.app_version)
        .map_err(|_| not_a_backup("its header names no version of Hotline"))?;
    if theirs > ours {
        return Err(format!(
            "This backup was made by Hotline {theirs}, which is newer than this one ({ours}). Update Hotline, then restore it."
        ));
    }
    Ok(())
}

/// A path inside the data directory that every disk holds as one file and
/// that cannot climb out of it: plain names joined by `/`, under one of the
/// directories a backup carries or one of its two files at the top.
pub(super) fn check_path(path: &str) -> Result<(), &'static str> {
    if path.is_empty() || path.len() > PATH_MAX {
        return Err("its name is empty or too long");
    }
    let parts: Vec<&str> = path.split('/').collect();
    for part in &parts {
        if part.is_empty() || *part == "." || *part == ".." {
            return Err("its name climbs out of its folder");
        }
        if part.len() > NAME_MAX {
            return Err("a part of its name is too long");
        }
        if part
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err("its name holds a character a disk refuses");
        }
        if part.ends_with('.') || part.ends_with(' ') {
            return Err("its name ends in a dot or a space");
        }
        if is_device_name(part) {
            return Err("its name is one Windows keeps for a device");
        }
    }
    match parts.as_slice() {
        [file] if ROOT_FILES.contains(file) => Ok(()),
        [dir, _, ..] if STREAM_DIRS.contains(dir) || FILE_DIRS.contains(dir) => Ok(()),
        _ => Err("it is not a part of a room a backup carries"),
    }
}

/// `CON`, `nul.txt` and the rest: names Windows opens as a device whatever
/// folder they are in.
fn is_device_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit())
}

/// A file made fresh under a directory this restore made: never one that
/// was there, and never through a link, since nothing here makes links.
fn create_new(path: &Path) -> Result<File, String> {
    let failed = |error: io::Error| format!("The backup could not be unpacked: {error}");
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(failed)?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            not_a_backup(&format!("{} is in it twice", path.display()))
        } else {
            failed(error)
        }
    })
}

#[cfg(unix)]
fn mark_executable(file: &File) {
    use std::os::unix::fs::PermissionsExt;
    let _ = file.set_permissions(fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn mark_executable(_file: &File) {}

/// What an archive holds, counted from its files and its room stream.
fn summarize(
    header: &Header,
    entries: &[ManifestEntry],
    room: Option<&[u8]>,
    digest: String,
) -> BackupSummary {
    let mut summary = BackupSummary {
        desk_name: header.desk_name.clone(),
        created_at: header.created_at,
        app_version: header.app_version.clone(),
        digest,
        ..BackupSummary::default()
    };
    let mut tapes = BTreeSet::new();
    let mut skills = BTreeSet::new();
    for entry in entries {
        summary.bytes = summary
            .bytes
            .saturating_add(i64::try_from(entry.size).unwrap_or(i64::MAX));
        let parts: Vec<&str> = entry.path.split('/').collect();
        match parts.as_slice() {
            ["transcripts", tape, ..] => {
                tapes.insert(tape.trim_end_matches(".jsonl"));
            }
            ["threads" | "sides" | "jobs" | "runs" | "calls", name]
                if Path::new(name)
                    .extension()
                    .is_some_and(|ext| ext == "jsonl") =>
            {
                summary.threads += 1;
            }
            ["skills", skill, ..] => {
                skills.insert(*skill);
            }
            ["files" | "received" | "files-between" | "workspaces", ..] => summary.files += 1,
            _ => {}
        }
    }
    summary.conversations = tapes.len() as i64;
    summary.skills = skills.len() as i64;
    let text = room.map(String::from_utf8_lossy).unwrap_or_default();
    for event in crate::log::fold(crate::log::parse_lines(&text)) {
        if event["deleted"] == true {
            continue;
        }
        match event["kind"].as_str() {
            Some("persona") => summary.teammates += 1,
            Some("schedule") if event.get("endedAt").is_none() => summary.schedules += 1,
            Some("inbound") => summary.inbound_sources += 1,
            Some("setting") if event["id"] == "mcpServers" => {
                let servers = crate::mcp::normalize_servers(&event["value"]);
                summary.tool_sources = servers.len() as i64;
                summary.programs = programs(&servers);
            }
            _ => {}
        }
    }
    summary
}

fn programs(servers: &[Value]) -> Vec<String> {
    let mut programs: Vec<String> = Vec::new();
    for server in servers {
        if let Some(command) = server["command"].as_str()
            && !programs.iter().any(|known| known == command)
        {
            programs.push(command.to_string());
        }
    }
    programs
}
