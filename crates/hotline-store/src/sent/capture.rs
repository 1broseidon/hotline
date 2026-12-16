//! A computer capture kept as a file beside its line (`computer_frame`).
//!
//! A capture is a whole screen, half a megabyte to two as a PNG, and a busy
//! teammate takes dozens of them. Carried in their lines, they grew one tape
//! past the 32 MB a frame between desks may carry, and it never arrived. So
//! the desk keeps each capture byte for byte where it keeps a file a
//! teammate sent, under `files/<teammate>/<line id>/`, and the line carries a
//! JPEG the size of the row that draws it. The capture itself is read when it
//! is opened, with `file.read`, by the teammate and the line's id, as a sent
//! file is: the same seats, the same id check, the same 512 KiB parts.

use super::{MAX_BYTES, Prepared, store};
use base64::{Engine, prelude::BASE64_STANDARD};
use hotline_contract::{AttachmentKind, WholeCapture};
use hotline_support::images;
use std::path::Path;

/// The longer edge of the picture a line carries. The window draws a
/// capture's row 110 px wide; this is that at three pixels to one, so the
/// row is sharp on any screen without the capture.
pub const THUMB_EDGE: u32 = 330;
/// The thumbnail's JPEG quality: a screen of text at this size reads the
/// same at 70 as at 90, at about half the bytes.
const THUMB_QUALITY: u8 = 70;

/// What a line carries once its capture is kept: the thumbnail as a data
/// URL, and what the kept file is.
pub struct Kept {
    pub thumbnail: String,
    pub whole: WholeCapture,
}

/// Keeps the capture `data_url` holds as the file of the line `frame_id` on
/// `persona_id`'s conversation, and makes the line's thumbnail. Decoding and
/// encoding a screen is tens of milliseconds, so this is for a blocking
/// thread.
///
/// Any failure (a capture that is not a picture this desk reads, one over
/// the size a file may be, a line id that names no folder, a disk that will
/// not take it) keeps nothing, and the caller writes the line with the whole
/// capture, as before: a capture is never lost for want of a file.
pub fn keep(root: &Path, persona_id: &str, frame_id: &str, data_url: &str) -> Result<Kept, String> {
    let bytes = bytes_of(data_url).ok_or("The capture is not a base64 data URL.")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The capture is larger than a kept file may be.".to_string());
    }
    let format = image::guess_format(&bytes)
        .ok()
        .filter(|_| images::readable(&bytes))
        .ok_or("The capture is not a picture this desk reads.")?;
    let (width, height) =
        images::dimensions(&bytes).ok_or("The capture's size could not be read.")?;
    let thumbnail = images::shrink(&bytes, THUMB_EDGE, THUMB_QUALITY)
        .map_err(|unfit| format!("No thumbnail was made of the capture: {}.", unfit.plainly()))?;
    let extension = format.extensions_str().first().copied().unwrap_or("img");
    let file = Prepared {
        name: format!("capture.{extension}"),
        mime_type: format.to_mime_type().to_string(),
        kind: AttachmentKind::Image,
        dimensions: Some((width, height)),
        unfit: None,
        bytes,
    };
    store(root, persona_id, frame_id, &file).map_err(|error| error.to_string())?;
    Ok(Kept {
        thumbnail: format!(
            "data:image/jpeg;base64,{}",
            BASE64_STANDARD.encode(thumbnail)
        ),
        whole: WholeCapture {
            mime_type: file.mime_type,
            size: file.bytes.len() as i64,
            width,
            height,
        },
    })
}

/// The bytes of a `data:<type>;base64,` URL, or none for anything else.
fn bytes_of(data_url: &str) -> Option<Vec<u8>> {
    let (header, encoded) = data_url.strip_prefix("data:")?.split_once(',')?;
    if !header.ends_with(";base64") {
        return None;
    }
    BASE64_STANDARD.decode(encoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sent;
    use std::io::Cursor;

    /// A screen 1568 by 882, as a computer's capture tool returns one: rows
    /// of dark marks on a light page, which is what most of a screen is.
    fn screen() -> Vec<u8> {
        let page = image::RgbImage::from_fn(1568, 882, |x, y| {
            let mark = (y % 18 < 11) && (x / 7 + y / 18) % 5 != 0 && (x * 31 + y * 17) % 13 < 7;
            if y < 40 {
                image::Rgb([36, 39, 46])
            } else if mark {
                image::Rgb([30, 30, 34])
            } else {
                image::Rgb([246, 246, 243])
            }
        });
        let mut png = Cursor::new(Vec::new());
        page.write_to(&mut png, image::ImageFormat::Png).unwrap();
        png.into_inner()
    }

    fn data_url(bytes: &[u8]) -> String {
        format!("data:image/png;base64,{}", BASE64_STANDARD.encode(bytes))
    }

    /// The whole of a kept file, read back a part at a time as `file.read`
    /// reads it.
    fn read_whole(root: &Path, persona_id: &str, frame_id: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut offset = 0;
        loop {
            let chunk = sent::read(root, persona_id, frame_id, offset).unwrap();
            bytes.extend(BASE64_STANDARD.decode(&chunk.data).unwrap());
            match chunk.next {
                Some(next) => offset = next,
                None => return bytes,
            }
        }
    }

    #[test]
    fn a_capture_is_kept_byte_for_byte_and_its_line_carries_a_small_jpeg() {
        let root = tempfile::tempdir().unwrap();
        let capture = screen();
        let frame = "0b6f1c2e-3d4a-4f5b-8c6d-7e8f9a0b1c2d";
        let kept = keep(root.path(), "ada", frame, &data_url(&capture)).unwrap();

        assert_eq!(
            kept.whole,
            WholeCapture {
                mime_type: "image/png".into(),
                size: capture.len() as i64,
                width: 1568,
                height: 882,
            }
        );
        let jpeg = BASE64_STANDARD
            .decode(
                kept.thumbnail
                    .strip_prefix("data:image/jpeg;base64,")
                    .unwrap(),
            )
            .unwrap();
        let drawn = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((drawn.width(), drawn.height()), (330, 186));
        assert!(
            jpeg.len() < 32 * 1024,
            "a thumbnail of {} bytes for a capture of {}",
            jpeg.len(),
            capture.len()
        );

        let file = paths_of(root.path(), "ada", frame);
        assert_eq!(file.file_name().unwrap(), "capture.png");
        assert_eq!(read_whole(root.path(), "ada", frame), capture);
        let chunk = sent::read(root.path(), "ada", frame, 0).unwrap();
        assert_eq!(chunk.mime_type, "image/png");
        assert_eq!(chunk.size, capture.len() as i64);
    }

    fn paths_of(root: &Path, persona_id: &str, frame_id: &str) -> std::path::PathBuf {
        let dir = hotline_support::paths::sent_file_dir(root, persona_id, frame_id).unwrap();
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(files.len(), 1, "{files:?}");
        files.remove(0)
    }

    /// Whatever cannot be kept leaves nothing on disk and says why, so the
    /// line is written with its whole capture as it always was.
    #[test]
    fn a_capture_that_cannot_be_kept_leaves_nothing_behind() {
        let root = tempfile::tempdir().unwrap();
        let frame = "0b6f1c2e-3d4a-4f5b-8c6d-7e8f9a0b1c2d";
        let files = root.path().join("files");
        for unreadable in [
            "data:image/png;base64,AAAA",
            "data:image/png;base64,not base64",
            "data:image/png,%89PNG",
            "https://example.com/screen.png",
            "",
        ] {
            assert!(
                keep(root.path(), "ada", frame, unreadable).is_err(),
                "{unreadable}"
            );
        }
        // Text dressed as a picture is not one.
        let text = format!("data:image/png;base64,{}", BASE64_STANDARD.encode("hello"));
        assert!(keep(root.path(), "ada", frame, &text).is_err());
        assert!(!files.exists(), "nothing was written for any of them");

        // A line id that names no folder of its own is never one.
        let capture = data_url(&screen());
        for id in ["../ada", "a/b", "..", "", &"a".repeat(65)] {
            assert!(keep(root.path(), "ada", id, &capture).is_err(), "{id}");
        }
        assert!(!files.exists());

        // A disk that will not take the file.
        std::fs::write(&files, b"in the way").unwrap();
        assert!(keep(root.path(), "ada", frame, &capture).is_err());
        assert_eq!(std::fs::read(&files).unwrap(), b"in the way");
    }
}
