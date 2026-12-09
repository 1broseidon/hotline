//! A debug build's aid for comparing a call's two copies of the model's
//! speech by ear and by numbers (task-592): with `HOTLINE_VOICE_DUMP` naming
//! a directory, each GPT-Live call writes what the track decoded and what
//! the sideband sent there, each a 24 kHz mono PCM16 WAV. It saves the
//! teammate's speech, so it is compiled out of release builds
//! (`#[cfg(debug_assertions)]` on this module and every use of it), and on
//! unix a directory it makes is the owner's alone (0700) and so is each file
//! (0600).

use super::RATE;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The environment variable naming the directory.
const DUMP_VAR: &str = "HOTLINE_VOICE_DUMP";

/// A call's speech written out as it comes.
pub(super) struct Dump {
    pub(super) track: Wav,
    pub(super) sideband: Wav,
}

impl Dump {
    /// The call's dump when [`DUMP_VAR`] is set; `None` otherwise, or when
    /// the files cannot be made, which the log says.
    pub(super) fn from_env(session: &str) -> Option<Self> {
        let dir = std::env::var_os(DUMP_VAR).filter(|dir| !dir.is_empty())?;
        match Self::create(Path::new(&dir), session) {
            Ok(dump) => {
                eprintln!(
                    "[voice] GPT-Live writing the call's track and sideband speech to {} (debug build only)",
                    dump.track.path.display()
                );
                Some(dump)
            }
            Err(error) => {
                eprintln!("[voice] GPT-Live could not write the call's speech: {error}");
                None
            }
        }
    }

    pub(super) fn create(dir: &Path, session: &str) -> std::io::Result<Self> {
        let mut folder = std::fs::DirBuilder::new();
        folder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.create(dir)?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let short: String = session
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(8)
            .collect();
        let path = |which: &str| dir.join(format!("gpt-live-{stamp}-{short}-{which}.wav"));
        Ok(Self {
            track: Wav::create(path("track"))?,
            sideband: Wav::create(path("sideband"))?,
        })
    }
}

/// A WAV written as it comes, its lengths set when it closes.
pub(super) struct Wav {
    pub(super) path: PathBuf,
    file: std::io::BufWriter<std::fs::File>,
    bytes: u32,
}

impl Wav {
    fn create(path: PathBuf) -> std::io::Result<Self> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = std::io::BufWriter::new(options.open(&path)?);
        file.write_all(&crate::speech::wav::pcm16_wav(&[], RATE))?;
        Ok(Self {
            path,
            file,
            bytes: 0,
        })
    }

    pub(super) fn write(&mut self, pcm: &[u8]) {
        let room = (u32::MAX - 36 - self.bytes) as usize;
        let pcm = &pcm[..pcm.len().min(room)];
        if self.file.write_all(pcm).is_ok() {
            self.bytes += pcm.len() as u32;
        }
    }
}

impl Drop for Wav {
    fn drop(&mut self) {
        let bytes = self.bytes;
        let _ = self.file.flush();
        let file = self.file.get_mut();
        let _ = file
            .seek(SeekFrom::Start(4))
            .and_then(|_| file.write_all(&(36 + bytes).to_le_bytes()))
            .and_then(|()| file.seek(SeekFrom::Start(40)))
            .and_then(|_| file.write_all(&bytes.to_le_bytes()));
    }
}
