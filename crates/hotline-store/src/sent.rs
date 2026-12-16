//! Files teammates send the person (BRO-98): what each one is taken to be,
//! where the desk keeps its copy, and reading it back a part at a time.
//!
//! The desk keeps its own copy of every file sent, because the conversation
//! outlives where the file came from: a workspace file is edited, a computer
//! is replaced, a screen moves on. The copy is written once, before the
//! message that names it, under `files/<teammate>/<message id>/<name>` in the
//! data directory, and nothing changes it afterwards.
//!
//! An image goes through the same policy as one the person attaches
//! ([`hotline_support::images`]) and is kept as the JPEG that makes. Generated pictures
//! keep their own format and alpha through [`generated`]. Anything else is
//! kept byte for byte, up to [`MAX_BYTES`]. No type is refused: the person
//! opens a file by choice, and the desk never opens one on its own.
//!
//! User images have separate, byte-for-byte readback copies under each
//! message's `user/<attachment index>`. Their original paths remain on the
//! tape, but readback never reopens them: later edits are not earlier pictures.
//!
//! A computer capture is kept the same way, byte for byte, by the id of the
//! line that shows it ([`capture`]).

use crate::log::{Attached, Log, StreamId};
use base64::{Engine, prelude::BASE64_STANDARD};
use hotline_contract::{Attachment, AttachmentKind, FileChunk};
use hotline_support::images::{self, Unfit};
use hotline_support::paths;
use serde_json::Value;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub mod capture;
pub mod generated;
pub mod office;

/// The most a file may weigh, whatever it is.
pub const MAX_BYTES: u64 = 25 * 1024 * 1024;

/// The most one `file.read` answers. Its base64 is well inside the largest
/// frame a phone's socket is sent.
pub const CHUNK_BYTES: u64 = 512 * 1024;

/// The longest name a sent file keeps.
const MAX_NAME_CHARS: usize = 120;

/// A file as it will be kept and shown.
pub struct Prepared {
    pub name: String,
    pub mime_type: String,
    pub kind: AttachmentKind,
    pub bytes: Vec<u8>,
    pub dimensions: Option<(u32, u32)>,
    /// Why an image is being sent as a plain file instead of a picture.
    pub unfit: Option<Unfit>,
}

/// Takes a file for what its bytes say it is. `name` is what it was called
/// where it came from. Decoding an image is slow, so this is for a blocking
/// thread.
pub fn prepare(name: &str, bytes: Vec<u8>) -> Result<Prepared, String> {
    let name = clean_name(name);
    let unfit = if images::readable(&bytes) {
        match images::normalize(&bytes) {
            Ok(jpeg) => {
                return Ok(Prepared {
                    name: as_jpeg(&name),
                    mime_type: "image/jpeg".to_string(),
                    kind: AttachmentKind::Image,
                    dimensions: images::dimensions(&jpeg),
                    bytes: jpeg,
                    unfit: None,
                });
            }
            // An image the policy cannot make into a picture still reaches
            // the person, as the file it is.
            Err(unfit) => Some(unfit),
        }
    } else {
        None
    };
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_large(&name, Some(bytes.len() as u64)));
    }
    let mime_type =
        mime_type(&name, &mut io::Cursor::new(&bytes)).map_err(|error| error.to_string())?;
    let name = match mime_type.as_str() {
        "application/pdf" => as_pdf(&name),
        _ => name,
    };
    Ok(Prepared {
        mime_type,
        name,
        kind: AttachmentKind::File,
        bytes,
        dimensions: None,
        unfit,
    })
}

/// The refusal for a file over the cap, which says what the cap is. `size`
/// is `None` when the file was cut off before its end was known.
pub fn too_large(name: &str, size: Option<u64>) -> String {
    let cap = size_text(MAX_BYTES);
    match size {
        // Just over the cap reads as the cap itself, which would say
        // nothing about why.
        Some(size) if size >= MAX_BYTES + 1024 * 1024 / 10 => format!(
            "{name} is {}; a file can be at most {cap}.",
            size_text(size)
        ),
        _ => format!("{name} is larger than the {cap} a file can be."),
    }
}

/// How much of a file's start says whether it is text: as much as Git reads
/// to tell a binary file.
const TEXT_HEAD_BYTES: u64 = 8 * 1024;

/// What a file is, from its bytes where they say, and otherwise from its
/// name. A PDF is one only by its bytes, and a Word, Excel or PowerPoint
/// file only by its name and its entries together ([`office`]), since the
/// desk offers to open them in the system's app. Text is told by its bytes
/// too, since the window's viewer opens text and a file it can neither draw
/// nor hand over has no Open: a start that is UTF-8 without a NUL is text
/// whatever its name guesses (a `.ts` file is not a video), and a start that
/// is not is never called text.
pub fn mime_type(name: &str, file: &mut (impl Read + Seek)) -> io::Result<String> {
    let mut head = Vec::new();
    file.seek(SeekFrom::Start(0))?;
    file.by_ref().take(TEXT_HEAD_BYTES).read_to_end(&mut head)?;
    if head.starts_with(b"%PDF-") {
        return Ok("application/pdf".to_string());
    }
    if let Ok(format) = image::guess_format(&head)
        && images::readable(&head)
    {
        return Ok(format.to_mime_type().to_string());
    }
    if let Some(office) = office::office_type(name, file) {
        return Ok(office.to_string());
    }
    let guessed = mime_guess::from_path(name).first_raw();
    // Named a PDF or an Office file without being one: it is anything else,
    // or the desk would offer to open it as one.
    if guessed
        .is_some_and(|guessed| guessed == "application/pdf" || office::is_office_type(guessed))
    {
        return Ok("application/octet-stream".to_string());
    }
    Ok(match (is_text(&head), guessed) {
        (true, Some(guessed)) if guessed.starts_with("text/") => guessed.to_string(),
        (true, _) => "text/plain".to_string(),
        (false, Some(guessed)) if !guessed.starts_with("text/") => guessed.to_string(),
        (false, _) => "application/octet-stream".to_string(),
    })
}

/// Whether the file read from here is text by the rule [`mime_type`] types
/// text with: its first [`TEXT_HEAD_BYTES`] are UTF-8 without a NUL. The
/// shell asks it before it hands a web page to the browser.
pub fn starts_as_text(file: &mut impl Read) -> io::Result<bool> {
    let mut head = Vec::new();
    file.take(TEXT_HEAD_BYTES).read_to_end(&mut head)?;
    Ok(is_text(&head))
}

/// Whether a file's start reads as text: UTF-8, with no NUL in it. A
/// character cut off by the end of the start still counts.
fn is_text(head: &[u8]) -> bool {
    !head.contains(&0)
        && match std::str::from_utf8(head) {
            Ok(_) => true,
            Err(error) => error.error_len().is_none(),
        }
}

/// A size in the words a person reads it in.
pub fn size_text(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * 1024;
    if bytes < KB {
        format!("{bytes} bytes")
    } else if bytes < MB {
        format!("{} KB", bytes.div_ceil(KB))
    } else if bytes.is_multiple_of(MB) {
        format!("{} MB", bytes / MB)
    } else {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    }
}

/// A name the desk can keep and a person can read: the last part of a path,
/// without the characters a filesystem refuses, never empty and never long.
fn clean_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(character, '<' | '>' | ':' | '"' | '|' | '?' | '*')
            {
                '_'
            } else {
                character
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']);
    let cleaned = if cleaned.is_empty() { "file" } else { cleaned };
    let stem = cleaned.split('.').next().unwrap_or_default();
    let reserved = matches!(
        stem.to_ascii_lowercase().as_str(),
        "con" | "prn" | "aux" | "nul"
    ) || (stem.len() == 4
        && stem
            .get(..3)
            .is_some_and(|prefix| ["com", "lpt"].contains(&prefix.to_ascii_lowercase().as_str()))
        && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    let cleaned = if reserved {
        format!("_{cleaned}")
    } else {
        cleaned.to_string()
    };
    shortened(&cleaned)
}

/// A long name cut in its stem, so the extension that says what it is stays.
fn shortened(name: &str) -> String {
    if name.chars().count() <= MAX_NAME_CHARS {
        return name.to_string();
    }
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 && name[dot..].chars().count() <= 16 => name.split_at(dot),
        _ => (name, ""),
    };
    let keep = MAX_NAME_CHARS - extension.chars().count();
    format!("{}{extension}", stem.chars().take(keep).collect::<String>())
}

/// Whether a file name ends in one of these extensions, in any case.
fn has_extension(name: &str, extensions: &[&str]) -> bool {
    Path::new(name).extension().is_some_and(|extension| {
        extensions
            .iter()
            .any(|wanted| extension.eq_ignore_ascii_case(wanted))
    })
}

/// The name an image is kept under once it is a JPEG.
/// A PDF's name ends in `.pdf`, whatever it was called. The system picks
/// the program that opens a file by its name, and the desk offers to open a
/// PDF, so a PDF called anything else would be opened as that.
fn as_pdf(name: &str) -> String {
    if has_extension(name, &["pdf"]) {
        return name.to_string();
    }
    shortened(&format!("{name}.pdf"))
}

fn as_jpeg(name: &str) -> String {
    if has_extension(name, &["jpg", "jpeg"]) {
        return name.to_string();
    }
    let stem = match name.rfind('.') {
        Some(0) => "image",
        Some(dot) => &name[..dot],
        None => name,
    };
    shortened(&format!("{stem}.jpg"))
}

/// Keeps the desk's copy of the file one message carries, and says where.
pub fn store(
    root: &Path,
    persona_id: &str,
    event_id: &str,
    file: &Prepared,
) -> io::Result<PathBuf> {
    let dir = paths::sent_file_dir(root, persona_id, event_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a message id"))?;
    fs::create_dir_all(&dir)?;
    let path = dir.join(&file.name);
    let written = File::create_new(&path).and_then(|mut out| {
        out.write_all(&file.bytes)?;
        out.sync_all()
    });
    if let Err(error) = written {
        let _ = fs::remove_dir_all(&dir);
        return Err(error);
    }
    Ok(path)
}

/// Each position has its own directory, so equal basenames cannot collide.
pub fn store_indexed(
    root: &Path,
    persona_id: &str,
    event_id: &str,
    index: usize,
    file: &Prepared,
) -> io::Result<PathBuf> {
    let dir = paths::sent_file_dir(root, persona_id, event_id)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a message id"))?
        .join("attachments")
        .join(index.to_string());
    fs::create_dir_all(&dir)?;
    let path = dir.join(&file.name);
    let mut out = File::create_new(&path)?;
    out.write_all(&file.bytes)?;
    out.sync_all()?;
    Ok(path)
}

/// Forgets the copy of a file whose message never reached the tape.
pub fn discard(root: &Path, persona_id: &str, event_id: &str) {
    if let Some(dir) = paths::sent_file_dir(root, persona_id, event_id) {
        let _ = fs::remove_dir_all(dir);
    }
}

/// The one file a message's directory holds.
fn kept(root: &Path, persona_id: &str, event_id: &str) -> Option<PathBuf> {
    let dir = paths::sent_file_dir(root, persona_id, event_id)?;
    only_file(&dir)
}

fn only_file(dir: &Path) -> Option<PathBuf> {
    let mut files = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()));
    let only = files.next()?;
    files.next().is_none().then(|| only.path())
}

/// The readback copy of a user image. Its original array position is part
/// of the address; neither the attachment name nor its source path is one.
fn user_image_path(root: &Path, persona_id: &str, event_id: &str, index: u32) -> Option<PathBuf> {
    Some(
        paths::sent_file_dir(root, persona_id, event_id)?
            .join("user")
            .join(index.to_string()),
    )
}

/// Best-effort readback copies do not change whether a prompt is delivered.
/// An unavailable, oversized or unrecognized source remains an attachment for
/// the agent, but is never later reopened on behalf of a phone.
pub fn retain_user_images(
    root: &Path,
    persona_id: &str,
    event_id: &str,
    attachments: &[Attachment],
) {
    for (index, attachment) in attachments.iter().enumerate() {
        if attachment.kind != AttachmentKind::Image {
            continue;
        }
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        if let Err(error) = retain_user_image(root, persona_id, event_id, index, attachment) {
            eprintln!("Could not retain user image {event_id}/{index}: {error}");
        }
    }
}

fn retain_user_image(
    root: &Path,
    persona_id: &str,
    event_id: &str,
    index: u32,
    attachment: &Attachment,
) -> io::Result<()> {
    let invalid =
        || io::Error::other("The image is unavailable, changed, unsupported or over 25 MiB.");
    // Check before opening so a named pipe is not an unbounded wait. The
    // authenticated desk chooses this source; the phone supplies upload IDs.
    let metadata = fs::metadata(&attachment.path)?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err(invalid());
    }
    let mut source = File::open(&attachment.path)?;
    let before = source.metadata()?;
    if !before.is_file()
        || before.len() > MAX_BYTES
        || before.len() != metadata.len()
        || before.modified()? != metadata.modified()?
    {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    (&mut source).take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    let after = source.metadata()?;
    if bytes.len() as u64 != before.len()
        || after.len() != before.len()
        || after.modified()? != before.modified()?
        || !images::readable(&bytes)
    {
        return Err(invalid());
    }
    let path = user_image_path(root, persona_id, event_id, index).ok_or_else(invalid)?;
    let dir = path
        .parent()
        .expect("an image's path is joined under its message's directory");
    fs::create_dir_all(dir)?;
    // Publish only complete copies, and never replace one already published.
    let mut copy = tempfile::NamedTempFile::new_in(dir)?;
    copy.write_all(&bytes)?;
    copy.as_file().sync_all()?;
    copy.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

/// Read authority is a message and an attachment position, never a source
/// path. Old user events lack a send-time copy and fail closed: even matching
/// size or MIME cannot prove their source has not since been replaced.
pub fn read_message(
    log: &Log,
    persona_id: &str,
    event_id: &str,
    index: u32,
    offset: i64,
) -> Result<FileChunk, String> {
    let source = message_source(log, persona_id, event_id, index)?;
    let mut chunk = read_path(&source.path, offset, source.image_only)?;
    if let Some(name) = source.name {
        chunk.name = name;
    }
    Ok(chunk)
}

/// A message's file at most `edge` px on its longer side, as a JPEG the
/// desk keeps: what a phone draws in the conversation. Only a picture has
/// one.
pub async fn read_message_thumb(
    log: &Log,
    persona_id: &str,
    event_id: &str,
    index: u32,
    offset: i64,
    edge: u32,
) -> Result<FileChunk, String> {
    let source = message_source(log, persona_id, event_id, index)?;
    let mut head = Vec::with_capacity(32);
    File::open(&source.path)
        .and_then(|file| file.take(32).read_to_end(&mut head))
        .map_err(|_| "That message has no file.".to_string())?;
    if !images::readable(&head) {
        return Err("That file is not a picture.".to_string());
    }
    let copy = hotline_support::thumbs::copy_of(
        log.root(),
        &source.path,
        edge,
        hotline_support::thumbs::Kind::Photo,
    )
    .await?;
    let mut chunk = read_path(&copy, offset, true)?;
    let name = source.name.unwrap_or_else(|| chunk.name.clone());
    let stem = Path::new(&name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("picture");
    chunk.name = format!("{stem}.jpg");
    Ok(chunk)
}

/// Where a message's file is kept, what it is called, and whether it may
/// only be a picture. Indexed copies coexist with older single-file messages.
struct Source {
    path: std::path::PathBuf,
    name: Option<String>,
    image_only: bool,
}

fn message_source(
    log: &Log,
    persona_id: &str,
    event_id: &str,
    index: u32,
) -> Result<Source, String> {
    let missing = || "That message has no file.".to_string();
    paths::sent_file_dir(log.root(), persona_id, event_id).ok_or_else(missing)?;
    // The message's latest line alone, read as strictly as a whole load
    // (an unreadable tape is an error), but from the log's cache while the
    // tape is as the log left it: a phone asks this for every chunk of
    // every picture it draws, and a long tape is megabytes to parse.
    let line = log
        .attached(&StreamId::Tape(persona_id.to_string()), event_id)
        .map_err(|_| "That conversation could not be read.".to_string())?;
    if let Attached::User(attachments) = &line {
        let attachment = attachments
            .as_array()
            .and_then(|attachments| attachments.get(index as usize))
            .ok_or_else(|| "That attachment index is outside the message.".to_string())?;
        if attachment["kind"] != "image" {
            return Err("That attachment is not an image.".to_string());
        }
        let name = attachment["name"].as_str().unwrap_or("image");
        if attachment["size"]
            .as_u64()
            .is_some_and(|size| size > MAX_BYTES)
        {
            return Err(too_large(name, attachment["size"].as_u64()));
        }
        let path = user_image_path(log.root(), persona_id, event_id, index).ok_or_else(missing)?;
        return Ok(Source {
            path,
            name: Some(name.to_string()),
            image_only: true,
        });
    }
    if let Attached::Agent(attachments) = &line {
        let attachment = attachments
            .as_array()
            .and_then(|files| files.get(index as usize))
            .ok_or_else(missing)?;
        let dir = paths::sent_file_dir(log.root(), persona_id, event_id)
            .ok_or_else(missing)?
            .join("attachments")
            .join(index.to_string());
        if dir.exists() {
            return Ok(Source {
                path: only_file(&dir).ok_or_else(missing)?,
                name: attachment["name"].as_str().map(str::to_string),
                image_only: false,
            });
        }
    }
    if index != 0 {
        return Err("A teammate's file has only attachment index zero.".to_string());
    }
    let path = kept(log.root(), persona_id, event_id).ok_or_else(missing)?;
    Ok(Source {
        path,
        name: None,
        image_only: false,
    })
}

/// The existing teammate readback remains independent of the tape's age.
/// Only tests read a file this way, some of them in `hotline-core`, which
/// builds this crate without `cfg(test)`.
pub fn read(
    root: &Path,
    persona_id: &str,
    event_id: &str,
    offset: i64,
) -> Result<FileChunk, String> {
    let path =
        kept(root, persona_id, event_id).ok_or_else(|| "That message has no file.".to_string())?;
    read_path(&path, offset, false)
}

pub fn read_path(path: &Path, offset: i64, image_only: bool) -> Result<FileChunk, String> {
    let missing = || {
        if image_only {
            "That image has no retained copy. Send it again to make it available.".to_string()
        } else {
            "That message has no file.".to_string()
        }
    };
    // A copy is a regular file, not a link out of its message directory.
    if !fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file()) {
        return Err(missing());
    }
    let mut file = File::open(path).map_err(|_| missing())?;
    let size = file.metadata().map_err(|_| missing())?.len();
    if size > MAX_BYTES {
        return Err(too_large("The file", Some(size)));
    }
    let start = u64::try_from(offset)
        .ok()
        .filter(|start| *start <= size)
        .ok_or_else(|| format!("The file is {size} bytes; {offset} is not a place in it."))?;
    let mut head = Vec::with_capacity(32);
    (&mut file)
        .take(32)
        .read_to_end(&mut head)
        .map_err(|error| error.to_string())?;
    if image_only && !images::readable(&head) {
        return Err("The retained attachment is not a supported image.".to_string());
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mime_type = mime_type(&name, &mut file).map_err(|error| error.to_string())?;
    file.seek(SeekFrom::Start(start))
        .map_err(|error| error.to_string())?;
    let mut data = Vec::new();
    file.take(CHUNK_BYTES.min(size - start))
        .read_to_end(&mut data)
        .map_err(|error| error.to_string())?;
    if data.len() as u64 != CHUNK_BYTES.min(size - start) {
        return Err("The kept file changed while it was being read.".to_string());
    }
    let end = start + data.len() as u64;
    Ok(FileChunk {
        mime_type,
        name,
        size: size as i64,
        offset: start as i64,
        data: BASE64_STANDARD.encode(&data),
        next: (end < size).then_some(end as i64),
    })
}

/// A message as text, with the name of each file it carries, for whatever
/// reads a conversation as words: the model's memory of it, a chapter's
/// note, the search index. A file sent without a caption is a message with
/// no words, and its name is all there is to go on.
pub fn message_text(event: &Value) -> String {
    let text = event
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let files: Vec<String> = file_names(event)
        .map(|name| format!("[file: {name}]"))
        .collect();
    match (text.trim().is_empty(), files.is_empty()) {
        (_, true) => text.to_string(),
        (true, false) => files.join("\n"),
        (false, false) => format!("{text}\n{}", files.join("\n")),
    }
}

/// The names of the files a message carries.
pub fn file_names(event: &Value) -> impl Iterator<Item = &str> {
    event
        .get("attachments")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|attachment| attachment.get("name").and_then(Value::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn a_picture_is_made_into_the_policys_jpeg_and_named_for_it() {
        let file = prepare("shots/after.png", png(3000, 1500)).unwrap();
        assert_eq!(file.kind, AttachmentKind::Image);
        assert_eq!(file.name, "after.jpg");
        assert_eq!(file.mime_type, "image/jpeg");
        assert_eq!(file.dimensions, Some((2000, 1000)));
        assert!(file.bytes.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert!(file.unfit.is_none());
    }

    #[test]
    fn anything_else_is_kept_as_it_is_and_told_by_its_bytes_before_its_name() {
        let pdf = prepare("report", b"%PDF-1.7\n...".to_vec()).unwrap();
        assert_eq!(
            (pdf.kind, pdf.mime_type.as_str(), pdf.name.as_str()),
            (AttachmentKind::File, "application/pdf", "report.pdf")
        );
        assert_eq!(pdf.bytes, b"%PDF-1.7\n...");

        // The system opens a file by its name, so a PDF is always named one:
        // a script that starts like a PDF is never opened as a script.
        let script = prepare("run.bat", b"%PDF-1.7\r\ncalc.exe\r\n".to_vec()).unwrap();
        assert_eq!(script.name, "run.bat.pdf");
        assert_eq!(
            prepare("Q3.PDF", b"%PDF-1.7".to_vec()).unwrap().name,
            "Q3.PDF"
        );

        let csv = prepare("/tmp/out/data.csv", b"a,b\n1,2\n".to_vec()).unwrap();
        assert_eq!(
            (csv.name.as_str(), csv.mime_type.as_str()),
            ("data.csv", "text/csv")
        );

        // Named a PDF, but not one: the desk would offer to open it as one.
        let fake = prepare("invoice.pdf", b"MZ\x90\x00".to_vec()).unwrap();
        assert_eq!(fake.mime_type, "application/octet-stream");

        let unknown = prepare("blob", vec![0, 1, 2]).unwrap();
        assert_eq!(unknown.mime_type, "application/octet-stream");
    }

    #[test]
    fn text_is_told_by_its_bytes_and_so_is_an_office_file() {
        let kind = |name: &str, bytes: &[u8]| prepare(name, bytes.to_vec()).unwrap().mime_type;
        // Text whatever the name guesses, and its own text type where it has one.
        assert_eq!(kind("app.ts", b"export const a = 1;\n"), "text/plain");
        assert_eq!(kind("data.json", b"{\"a\": 1}\n"), "text/plain");
        assert_eq!(kind("notes", "caf\u{e9}\n".as_bytes()), "text/plain");
        assert_eq!(kind("table.tsv", b"a\tb\n"), "text/tab-separated-values");
        // A character cut by the end of the start read still counts as text.
        let mut long = vec![b'a'; TEXT_HEAD_BYTES as usize - 1];
        long.extend("\u{e9}".as_bytes());
        assert_eq!(kind("long.txt", &long), "text/plain");
        // Bytes that are not text are never called text, whatever the name.
        assert_eq!(kind("log.txt", b"\x00\x01\x02"), "application/octet-stream");
        assert_eq!(kind("latin.txt", b"caf\xe9\n"), "application/octet-stream");
        assert_eq!(kind("pack.zip", b"PK\x03\x04\x00\x00"), "application/zip");
        // The shell asks the same rule before it hands a page to the browser.
        assert!(starts_as_text(&mut &long[..]).unwrap());
        assert!(!starts_as_text(&mut &b"<p>\x00</p>"[..]).unwrap());
        assert!(!starts_as_text(&mut &b"caf\xe9 au lait"[..]).unwrap());

        // An Office file by its name and its entries together.
        let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for entry in ["[Content_Types].xml", "word/document.xml"] {
            writer
                .start_file(entry, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"<x/>").unwrap();
        }
        let docx = writer.finish().unwrap().into_inner();
        let word = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
        assert_eq!(kind("brief.docx", &docx), word);
        // A docx that is not one is anything else, and a macro kind is never one.
        assert_eq!(kind("brief.docx", b"not a zip"), "application/octet-stream");
        assert!(!office::is_office_type(&kind("brief.docm", &docx)));

        // Read back, a part says the same.
        let root = tempfile::tempdir().unwrap();
        let event = "3c0d9a7e-51b2-4f60-8e1c-7a2b9d4e6f10";
        let path = store(
            root.path(),
            "ada",
            event,
            &prepare("brief.docx", docx).unwrap(),
        )
        .unwrap();
        assert!(path.ends_with("brief.docx"));
        assert_eq!(read(root.path(), "ada", event, 0).unwrap().mime_type, word);
    }

    #[test]
    fn a_picture_the_policy_cannot_make_is_sent_as_the_file_it_is() {
        let mut broken = png(4, 4);
        broken.truncate(40);
        let file = prepare("broken.png", broken.clone()).unwrap();
        assert_eq!(file.kind, AttachmentKind::File);
        assert_eq!(file.name, "broken.png");
        assert_eq!(file.mime_type, "image/png");
        assert_eq!(file.bytes, broken);
        assert!(file.unfit.is_some());
    }

    #[test]
    fn a_file_over_the_cap_is_refused_in_a_sentence_that_says_the_cap() {
        let refused = prepare("dump.bin", vec![7; MAX_BYTES as usize + 1])
            .err()
            .unwrap();
        assert_eq!(refused, "dump.bin is larger than the 25 MB a file can be.");
        assert!(prepare("edge.bin", vec![7; MAX_BYTES as usize]).is_ok());
        assert_eq!(
            too_large("film.mov", Some(40 * 1024 * 1024 + 300 * 1024)),
            "film.mov is 40.3 MB; a file can be at most 25 MB."
        );
        assert_eq!(
            too_large("big.iso", None),
            "big.iso is larger than the 25 MB a file can be."
        );
    }

    #[test]
    fn names_are_what_a_filesystem_keeps_and_a_person_reads() {
        assert_eq!(clean_name("a/b\\c:d?.txt"), "c_d_.txt");
        assert_eq!(clean_name(""), "file");
        assert_eq!(clean_name(".."), "file");
        assert_eq!(clean_name("notes. "), "notes");
        assert_eq!(clean_name(".env"), ".env");
        assert_eq!(clean_name("CON.txt"), "_CON.txt");
        assert_eq!(clean_name("com1"), "_com1");
        assert_eq!(clean_name("compose.yaml"), "compose.yaml");
        let long = format!("{}.pdf", "x".repeat(300));
        let kept = clean_name(&long);
        assert_eq!(kept.chars().count(), MAX_NAME_CHARS);
        assert!(kept.ends_with("x.pdf"));
        assert_eq!(as_jpeg("photo.PNG"), "photo.jpg");
        assert_eq!(as_jpeg("photo.jpeg"), "photo.jpeg");
        assert_eq!(as_jpeg("screenshot"), "screenshot.jpg");
        assert_eq!(as_jpeg(".png"), "image.jpg");
    }

    #[test]
    fn sizes_read_as_a_person_says_them() {
        assert_eq!(size_text(12), "12 bytes");
        assert_eq!(size_text(1536), "2 KB");
        assert_eq!(size_text(25 * 1024 * 1024), "25 MB");
        assert_eq!(size_text(3 * 1024 * 1024 / 2), "1.5 MB");
    }

    #[test]
    fn a_kept_file_reads_back_a_part_at_a_time_and_only_by_its_message() {
        let root = tempfile::tempdir().unwrap();
        let event = "9f2b7c1e-0d4a-4e8b-9c55-2f1d3a6b7e80";
        let bytes: Vec<u8> = (0..CHUNK_BYTES + 100)
            .map(|at| b' ' + (at % 95) as u8)
            .collect();
        let file = prepare("log.txt", bytes.clone()).unwrap();
        let path = store(root.path(), "ada", event, &file).unwrap();
        assert!(path.ends_with(format!("files/ada/{event}/log.txt")));

        let first = read(root.path(), "ada", event, 0).unwrap();
        assert_eq!(
            (first.name.as_str(), first.mime_type.as_str()),
            ("log.txt", "text/plain")
        );
        assert_eq!((first.size, first.offset), (bytes.len() as i64, 0));
        assert_eq!(first.next, Some(CHUNK_BYTES as i64));
        let second = read(root.path(), "ada", event, first.next.unwrap()).unwrap();
        assert_eq!(second.next, None);
        let mut whole = BASE64_STANDARD.decode(&first.data).unwrap();
        whole.extend(BASE64_STANDARD.decode(&second.data).unwrap());
        assert_eq!(whole, bytes);

        // The end of the file is a place in it, and past the end is not.
        let end = read(root.path(), "ada", event, bytes.len() as i64).unwrap();
        assert_eq!((end.data.as_str(), end.next), ("", None));
        assert!(read(root.path(), "ada", event, bytes.len() as i64 + 1).is_err());
        assert!(read(root.path(), "ada", event, -1).is_err());

        // Another teammate's message, a made-up one, and a path for an id.
        assert!(read(root.path(), "bob", event, 0).is_err());
        assert!(
            read(
                root.path(),
                "ada",
                "9f2b7c1e-0000-4e8b-9c55-2f1d3a6b7e80",
                0
            )
            .is_err()
        );
        assert!(read(root.path(), "ada", "../ada", 0).is_err());
        assert!(read(root.path(), "ada", "", 0).is_err());

        // A second file beside it makes the directory no one message's.
        fs::write(path.with_file_name("other.txt"), "x").unwrap();
        assert!(read(root.path(), "ada", event, 0).is_err());
    }

    #[test]
    fn user_image_copies_keep_their_bytes_and_cannot_be_replaced() {
        let root = tempfile::tempdir().unwrap();
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("picture");
        for (index, format) in [
            image::ImageFormat::Png,
            image::ImageFormat::Jpeg,
            image::ImageFormat::Gif,
            image::ImageFormat::WebP,
        ]
        .into_iter()
        .enumerate()
        {
            let mut encoded = io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(2, 2)
                .write_to(&mut encoded, format)
                .unwrap();
            let bytes = encoded.into_inner();
            fs::write(&path, &bytes).unwrap();
            let attachment: Attachment = serde_json::from_value(json!({
                "kind":"image", "name":"picture", "path":path,
            }))
            .unwrap();
            let event = format!("image-{index}");
            retain_user_image(root.path(), "ada", &event, 0, &attachment).unwrap();
            // Even a second capture of the same address cannot overwrite it.
            fs::write(&path, png(3, 3)).unwrap();
            assert!(retain_user_image(root.path(), "ada", &event, 0, &attachment).is_err());
            let kept = user_image_path(root.path(), "ada", &event, 0).unwrap();
            let chunk = read_path(&kept, 0, true).unwrap();
            assert_eq!(chunk.mime_type, format.to_mime_type());
            assert_eq!(BASE64_STANDARD.decode(chunk.data).unwrap(), bytes);
        }
        // The cap is inclusive, and is measured from the opened file, not
        // an optional or stale size supplied with the attachment.
        fs::write(&path, png(2, 2)).unwrap();
        let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(MAX_BYTES).unwrap();
        let attachment: Attachment = serde_json::from_value(json!({
            "kind":"image", "name":"picture", "path":path, "size":1,
        }))
        .unwrap();
        retain_user_image(root.path(), "ada", "at-cap", 0, &attachment).unwrap();
        let chunk = read_path(
            &user_image_path(root.path(), "ada", "at-cap", 0).unwrap(),
            0,
            true,
        )
        .unwrap();
        assert_eq!(chunk.size, MAX_BYTES as i64);
        assert_eq!(chunk.next, Some(CHUNK_BYTES as i64));
        file.set_len(MAX_BYTES + 1).unwrap();
        assert!(retain_user_image(root.path(), "ada", "over-cap", 0, &attachment).is_err());
        assert!(
            !user_image_path(root.path(), "ada", "over-cap", 0)
                .unwrap()
                .exists()
        );
    }

    #[test]
    fn a_message_reads_as_its_words_and_the_names_of_its_files() {
        let caption =
            json!({"kind": "agent", "text": "Here it is", "attachments": [{"name": "a.pdf"}]});
        assert_eq!(message_text(&caption), "Here it is\n[file: a.pdf]");
        let bare = json!({"kind": "agent", "text": "", "attachments": [{"name": "a.pdf"}]});
        assert_eq!(message_text(&bare), "[file: a.pdf]");
        let words = json!({"kind": "user", "text": "hello"});
        assert_eq!(message_text(&words), "hello");
    }

    /// A desk whose tape for ada holds a long conversation and one picture
    /// the person sent, with its readback copy kept. `budget` 0 is a tape
    /// over the fold budget (answered from its activity); a large one keeps
    /// the fold.
    fn picture_desk(budget: usize) -> (tempfile::TempDir, Log, &'static str, Vec<u8>) {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path()).with_fold_budget(budget);
        let tape = StreamId::Tape("ada".into());
        let event = "7d1c2a9e-1b3f-4c5d-8e6f-0a1b2c3d4e5f";
        let source = root.path().join("picture.png");
        let bytes = png(600, 400);
        fs::write(&source, &bytes).unwrap();
        let attachment =
            json!({"kind":"image", "name":"picture.png", "path":source, "size":bytes.len()});
        for n in 0..300 {
            log.append(
                &tape,
                &json!({"kind":"tool", "id":format!("t{n}"), "ts":n, "status":"completed"}),
            )
            .unwrap();
        }
        log.append(
            &tape,
            &json!({"kind":"user", "id":event, "ts":400, "text":"", "attachments":[attachment]}),
        )
        .unwrap();
        retain_user_image(
            root.path(),
            "ada",
            event,
            0,
            &serde_json::from_value(attachment).unwrap(),
        )
        .unwrap();
        for n in 0..300 {
            log.append(
                &tape,
                &json!({"kind":"agent", "id":format!("a{n}"), "ts":500 + n, "text":"ok"}),
            )
            .unwrap();
        }
        (root, log, event, bytes)
    }

    fn whole(log: &Log, event: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut offset = 0;
        loop {
            let chunk = read_message(log, "ada", event, 0, offset).unwrap();
            bytes.extend(BASE64_STANDARD.decode(&chunk.data).unwrap());
            match chunk.next {
                Some(next) => offset = next,
                None => return bytes,
            }
        }
    }

    /// A phone draws a picture a chunk at a time, each chunk asking for the
    /// message again. With the tape as the log keeps it, no chunk reads the
    /// tape whole, while the teammate writes to it or not, and the bytes are
    /// the picture's.
    #[test]
    fn a_picture_read_in_chunks_reads_no_tape_whole_while_the_tape_is_kept_up() {
        for budget in [0, 64 * 1024 * 1024] {
            let (_root, log, event, bytes) = picture_desk(budget);
            let tape = StreamId::Tape("ada".into());
            log.chapter_activity(&tape);
            log.take_parse_counts();
            let writer = {
                let (log, tape) = (log.clone(), tape.clone());
                std::thread::spawn(move || {
                    for n in 0..200 {
                        log.append(
                            &tape,
                            &json!({"kind":"tool", "id":format!("live{n}"), "ts":n}),
                        )
                        .unwrap();
                    }
                })
            };
            for offset in [0, 100, 1000, 4000] {
                let chunk = read_message(&log, "ada", event, 0, offset).unwrap();
                assert_eq!(
                    BASE64_STANDARD.decode(&chunk.data).unwrap(),
                    bytes[offset as usize..]
                );
            }
            writer.join().unwrap();
            assert_eq!(whole(&log, event), bytes);
            assert_eq!(log.take_parse_counts().get(&tape), None, "budget {budget}");
        }
    }

    /// Every case a picture is refused in, with the tape's cache warm and
    /// with it over the fold budget: an id nobody wrote, another teammate's
    /// message, an attachment past the message's or not a picture, the
    /// message rewritten without its file, hidden as another kind of line,
    /// its copy gone or replaced by a link, the tape changed behind the
    /// log's back, and a tape that cannot be read.
    #[test]
    fn a_picture_is_refused_in_every_case_it_was_refused_in() {
        for budget in [0, 64 * 1024 * 1024] {
            let (root, log, event, _) = picture_desk(budget);
            let tape = StreamId::Tape("ada".into());
            let file = root.path().join("transcripts/ada/1.jsonl");
            log.chapter_activity(&tape);
            assert!(read_message(&log, "ada", event, 0, 0).is_ok());

            assert!(
                read_message(&log, "ada", "7d1c2a9e-0000-4c5d-8e6f-0a1b2c3d4e5f", 0, 0).is_err()
            );
            assert!(
                read_message(&log, "bob", event, 0, 0).is_err(),
                "another teammate's"
            );
            assert!(
                read_message(&log, "ada", event, 1, 0).is_err(),
                "past its attachments"
            );
            assert!(
                read_message(&log, "ada", "a3", 0, 0).is_err(),
                "a message with no file"
            );

            // Rewritten through the log: a file that is not a picture, then no
            // file at all, then hidden as another kind of line.
            let rewrite = |line: Value| log.append(&tape, &line).unwrap();
            rewrite(json!({"kind":"user", "id":event, "ts":400, "text":"",
                "attachments":[{"kind":"file", "name":"picture.png", "path":"/x"}]}));
            assert!(
                read_message(&log, "ada", event, 0, 0).is_err(),
                "not a picture"
            );
            rewrite(json!({"kind":"user", "id":event, "ts":400, "text":"gone"}));
            assert!(
                read_message(&log, "ada", event, 0, 0).is_err(),
                "no longer carries it"
            );
            rewrite(json!({"kind":"notice", "id":event, "ts":400, "text":"hidden"}));
            assert!(read_message(&log, "ada", event, 0, 0).is_err(), "hidden");
            rewrite(json!({"kind":"user", "id":event, "ts":400, "text":"",
                "attachments":[{"kind":"image", "name":"picture.png", "path":"/x"}]}));
            assert!(read_message(&log, "ada", event, 0, 0).is_ok(), "back again");

            // Changed behind the log's back: never answered from the cache.
            let mut text = fs::read_to_string(&file).unwrap();
            text.push_str(
                &json!({"kind":"user", "id":event, "ts":400, "text":"edited"}).to_string(),
            );
            text.push('\n');
            fs::write(&file, &text).unwrap();
            log.take_parse_counts();
            assert!(
                read_message(&log, "ada", event, 0, 0).is_err(),
                "edited behind the log"
            );
            assert_eq!(log.take_parse_counts().get(&tape), Some(&1));
            log.append(
                &tape,
                &json!({"kind":"user", "id":event, "ts":400, "text":"",
                "attachments":[{"kind":"image", "name":"picture.png", "path":"/x"}]}),
            )
            .unwrap();
            assert!(read_message(&log, "ada", event, 0, 0).is_ok());

            // The copy gone, or a link in its place.
            let copy = user_image_path(root.path(), "ada", event, 0).unwrap();
            let kept = fs::read(&copy).unwrap();
            fs::remove_file(&copy).unwrap();
            assert!(read_message(&log, "ada", event, 0, 0).is_err(), "no copy");
            #[cfg(unix)]
            {
                let elsewhere = root.path().join("elsewhere.png");
                fs::write(&elsewhere, &kept).unwrap();
                std::os::unix::fs::symlink(&elsewhere, &copy).unwrap();
                assert!(
                    read_message(&log, "ada", event, 0, 0).is_err(),
                    "a link out"
                );
                fs::remove_file(&copy).unwrap();
            }
            fs::write(&copy, &kept).unwrap();
            assert!(read_message(&log, "ada", event, 0, 0).is_ok());

            // A tape that cannot be read is an error, never a cached answer.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
                if fs::File::open(&file).is_err() {
                    let refused = read_message(&log, "ada", event, 0, 0).unwrap_err();
                    assert_eq!(refused, "That conversation could not be read.");
                }
                fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
                assert!(read_message(&log, "ada", event, 0, 0).is_ok());
            }
        }
    }
}
