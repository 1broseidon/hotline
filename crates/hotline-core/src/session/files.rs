//! A teammate hands the person a file (BRO-98).
//!
//! `send_file` takes the file from where the teammate has it — its
//! workspace, its computer, or its computer's screen — keeps the desk's own
//! copy of it ([`crate::sent`]), and puts it in the conversation as the
//! teammate's message, with the caption as the message's words. A phone
//! hears it the way it hears any reply.
//!
//! Whatever thread sends it, the file is posted to the chat through its one
//! door ([`Room::post`]), stamped with where it came from: a work thread, a
//! pair, a job, or the call the DM's turn was said on, which keeps a line
//! naming it. A job's file is its turn's one post, stamped with the job, and
//! counts against the turn's `post_to_chat` gate like a note would.

use super::post::{AGAIN, Turn};
use super::{Post, Room, lock, new_id, now_ms};
use crate::computer::{self, Ready};
use crate::contract::{
    Ability, Attachment, AttachmentKind, NoticeLevel, Persona, ThreadId, ThreadKind,
    TranscriptEvent,
};
use crate::driver::CapabilityLease;
use crate::images::DECODERS;
use crate::sent::{self, Prepared};
use crate::tools::Workspace;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// The most a caption may say. More than this is a message of its own.
pub(crate) const MAX_CAPTION_CHARS: usize = 2000;

/// A picture `generate_image` posted: its SHA-256, and when.
pub(super) type Drawn = ([u8; 32], i64);

/// How long a picture `generate_image` posted counts as just posted. Asked
/// for again after that, it is sent again.
const REPEAT_MS: i64 = 10 * 60 * 1000;

/// Where the file to send is.
pub(crate) enum Source {
    /// A path in the teammate's workspace, or anywhere under machine reach.
    Workspace(String),
    GeneratedImage(String),
    /// Returned by a locally approved, isolated simulator. No public
    /// send_file argument constructs this variant.
    DeskPreview {
        jpeg: Vec<u8>,
        turn: String,
    },
    /// A path on its computer.
    Computer(String),
    /// Its computer's screen now, or one window of it, or one region.
    Screen {
        window: Option<String>,
        region: Option<[i64; 4]>,
    },
    /// The page in its desk browser now (`session/browser.rs`).
    Browser,
}

/// Where a teammate's computer is sent from: its container on this desk, or
/// the desk that controls its Space computer.
enum Sending {
    Here(Ready),
    Space(std::sync::Arc<crate::remote::Remote>),
}

/// A file as it came off its source.
pub(super) struct Taken {
    pub(super) name: String,
    pub(super) bytes: Vec<u8>,
    pub(super) origin: String,
}

impl Room {
    /// Sends the person a file from `source`, from a turn on `thread`, and
    /// answers what the teammate is told: what was sent, or why nothing was.
    pub(crate) async fn send_file(
        &self,
        persona_id: &str,
        source: Source,
        caption: &str,
        capability: Option<CapabilityLease>,
        thread: &ThreadId,
    ) -> Result<String, String> {
        if let Some(instruction) = self.attach_to_answer(thread) {
            return Err(instruction);
        }
        let persona = self.reaching_from(persona_id, thread)?;
        let caption = caption.trim();
        if caption.chars().count() > MAX_CAPTION_CHARS {
            return Err(format!(
                "A caption is at most {MAX_CAPTION_CHARS} characters; say the rest in your reply."
            ));
        }
        self.may_send(thread)?;
        let generated = matches!(&source, Source::GeneratedImage(_));
        let workspace = matches!(&source, Source::Workspace(_));
        let mut original_turn = None;
        let taken = match source {
            Source::DeskPreview { jpeg, turn } => {
                original_turn = Some(turn);
                Taken {
                    name: "preview.jpg".to_owned(),
                    bytes: jpeg,
                    origin: "a shared project’s iPhone simulator".to_owned(),
                }
            }
            Source::GeneratedImage(path) => {
                from_workspace(&persona, self.log.root(), &path, capability.clone(), false).await?
            }
            Source::Workspace(path) => {
                from_workspace(&persona, self.log.root(), &path, capability.clone(), false).await?
            }
            Source::Computer(path) => {
                let from = self.computer_to_send_from(&persona, thread).await?;
                let path = computer::files::on_computer(&path);
                let name = file_name(&path);
                let too_large = |size| sent::too_large(&name, size);
                let bytes = match from {
                    Sending::Here(ready) => {
                        computer::files::download(&ready, &path, sent::MAX_BYTES, too_large).await
                    }
                    Sending::Space(desk) => {
                        desk.space_download(&persona.id, &path, sent::MAX_BYTES, too_large)
                            .await
                    }
                }?;
                Taken {
                    name,
                    bytes,
                    origin: format!("{path} on the computer"),
                }
            }
            Source::Browser => Taken {
                name: "browser.png".to_string(),
                bytes: self.browser_screenshot(persona_id).await?,
                origin: "its desk browser".to_string(),
            },
            Source::Screen { window, region } => {
                let bytes = match self.computer_to_send_from(&persona, thread).await? {
                    Sending::Here(ready) => {
                        computer::files::screenshot(&ready, window.as_deref(), region).await
                    }
                    Sending::Space(desk) => {
                        desk.space_screenshot(&persona.id, window.as_deref(), region)
                            .await
                    }
                }?;
                Taken {
                    name: "screenshot.png".to_string(),
                    bytes,
                    origin: screen_origin(window.as_deref(), region),
                }
            }
        };
        let digest: [u8; 32] = Sha256::digest(&taken.bytes).into();
        // Models like to send the picture they just made, which
        // `generate_image` has already put in the conversation.
        if workspace && self.just_drew(persona_id, &digest) {
            return Ok(format!(
                "{} is already in the conversation: generate_image posted it. Nothing was sent again; say anything about it in your reply.",
                taken.name
            ));
        }
        let file = prepare(taken.name, taken.bytes, generated).await?;
        if let Some(capability) = &capability {
            capability.check()?;
        }
        // A call publishes one batch when its work finishes, so a model's
        // explicit sends cannot turn a six-file result into six chat posts.
        if thread.kind == ThreadKind::Call && !generated {
            let mut posting = lock(&self.posting);
            if let Some(turn) = posting.get_mut(thread) {
                let answer = format!(
                    "{} is ready and will be posted to the chat when this work finishes.",
                    file.name
                );
                turn.files.push(super::call_files::CallFile {
                    file,
                    origin: taken.origin,
                    created: None,
                    caption: caption.to_string(),
                });
                turn.file_sent = true;
                return Ok(answer);
            }
        }
        let id = new_id();
        let root = self.log.root();
        let path = sent::store(root, persona_id, &id, &file)
            .map_err(|error| format!("The desk could not keep the file: {error}"))?;
        let attachment = Attachment {
            created: None,
            kind: file.kind,
            name: file.name.clone(),
            path: path.display().to_string(),
            mime_type: Some(file.mime_type.clone()),
            size: Some(file.bytes.len() as i64),
            width: file.dimensions.map(|(width, _)| width),
            height: file.dimensions.map(|(_, height)| height),
            origin: Some(taken.origin),
        };
        if let Some(capability) = &capability
            && let Err(refused) = capability.check()
        {
            sent::discard(root, persona_id, &id);
            return Err(refused);
        }
        if let Some(original) = original_turn
            && self
                .desk_turn(persona_id)
                .ok()
                .is_none_or(|(turn, stop)| turn != original || stop.is_cancelled())
        {
            sent::discard(root, persona_id, &id);
            return Err(crate::hands::DENIED.to_owned());
        }
        if let Err(refused) = self.post_file(persona_id, thread, id.clone(), caption, attachment) {
            sent::discard(root, persona_id, &id);
            return Err(refused);
        }
        if generated {
            let mut drawn = lock(&self.drawn);
            let recent = drawn.entry(persona_id.to_string()).or_default();
            recent.retain(|(_, at)| now_ms() - at < REPEAT_MS);
            recent.push((digest, now_ms()));
        }
        Ok(sent_sentence(&file))
    }

    /// Whether `generate_image` posted this picture for this teammate lately.
    fn just_drew(&self, persona_id: &str, digest: &[u8; 32]) -> bool {
        lock(&self.drawn).get(persona_id).is_some_and(|recent| {
            recent
                .iter()
                .any(|(drawn, at)| drawn == digest && now_ms() - at < REPEAT_MS)
        })
    }

    pub(super) fn attach_to_answer(&self, thread: &ThreadId) -> Option<String> {
        self.result_item(thread).map(|item| {
            format!(
                "Attach the file to your answer with `send`, using `files` and `reply_to: {item}`."
            )
        })
    }

    /// Refuses a file before it is fetched, or an image before it is drawn,
    /// when the job's turn sending it from `thread`, or the main
    /// conversation's quiet turn, has had its one post.
    pub(super) fn may_send(&self, thread: &ThreadId) -> Result<(), String> {
        if matches!(thread.kind, ThreadKind::Job | ThreadKind::Dm) && self.has_posted(thread) {
            return Err(AGAIN.to_string());
        }
        Ok(())
    }

    /// Posts the file's message to the chat from where it was sent, and says
    /// whether it landed: the teammate is about to be told the person has
    /// the file. The DM's own is its reply; a job's, and a quiet turn's of
    /// the DM, takes the turn's one post; and any thread but the DM keeps a
    /// line naming it.
    fn post_file(
        &self,
        persona_id: &str,
        thread: &ThreadId,
        id: String,
        caption: &str,
        attachment: Attachment,
    ) -> Result<(), String> {
        let name = attachment.name.clone();
        let from = self.sent_from(persona_id, thread);
        let mut post = Post {
            id,
            text: caption.to_string(),
            attachments: Some(vec![attachment]),
            scheduled: None,
            sources: Vec::new(),
            said: None,
        };
        let taken = (from.kind == ThreadKind::Job
            || (from.kind == ThreadKind::Dm && self.is_quiet(&from)))
            && match self.take_post(&from, |_| Ok(()))? {
                Turn::Taken(scheduled) => {
                    post.scheduled = scheduled;
                    true
                }
                Turn::Closed | Turn::Loud => false,
            };
        if from.kind == ThreadKind::Dm {
            let posted = self.post(persona_id, &from, post);
            if posted.is_err() && taken {
                self.give_post_back(&from);
            }
            return posted;
        }
        if let Err(error) = self.post(persona_id, &from, post) {
            if taken {
                self.give_post_back(&from);
            }
            return Err(error);
        }
        let line = TranscriptEvent::Notice {
            id: new_id(),
            ts: now_ms(),
            level: NoticeLevel::Info,
            text: format!("Sent {name} to the chat."),
        };
        self.threads().write(&from, persona_id, &line);
        Ok(())
    }

    /// The thread a file sent from `thread` came from: the DM's turn said on
    /// a call is the call's, as its replies are.
    pub(super) fn sent_from(&self, persona_id: &str, thread: &ThreadId) -> ThreadId {
        if thread.kind != ThreadKind::Dm {
            return thread.clone();
        }
        let session = lock(&self.sessions).get(persona_id).cloned();
        session
            .and_then(|session| lock(&session.voice_origin).clone())
            .filter(|origin| origin.direct)
            .map_or_else(|| thread.clone(), |origin| ThreadId::call(&origin.call_id))
    }

    /// The computer `persona`, as it reaches on `thread`, sends from: none
    /// for a job made without the computer. A Space computer is reached
    /// through the desk that controls it, wherever it runs, and says for
    /// itself why it cannot be when it cannot.
    async fn computer_to_send_from(
        &self,
        persona: &Persona,
        thread: &ThreadId,
    ) -> Result<Sending, String> {
        if thread.kind == ThreadKind::Job
            && !persona
                .computer
                .as_ref()
                .is_some_and(|computer| computer.enabled)
        {
            return Err(
                "This job was started without the computer, so it sends nothing from it."
                    .to_string(),
            );
        }
        if persona
            .computer
            .as_ref()
            .is_some_and(|computer| computer.workload.is_some())
        {
            return self.controller().map(Sending::Space);
        }
        self.computers.running(&persona.id).await.map(Sending::Here).ok_or_else(|| {
            "Your computer is not running, so there is nothing on it to send. `computer_status` says where it is.".to_string()
        })
    }
}

impl Room {
    /// The teammate as a turn on `thread` reaches its files: its record with
    /// its received folder ([`Room::with_received`]), or on a job's thread
    /// the clone the job runs as, narrowed by what its home agent left out
    /// ([`super::agent::clone_of`]), so a job sends nothing from beyond its
    /// narrowing. A job whose record cannot be read is left every ability
    /// out, as a `without` a desk cannot read is.
    pub(super) fn reaching_from(
        &self,
        persona_id: &str,
        thread: &ThreadId,
    ) -> Result<Persona, String> {
        let persona = self.with_received(self.persona(persona_id)?);
        if thread.kind != ThreadKind::Job {
            return Ok(persona);
        }
        let without = crate::room::all_jobs(&self.log)
            .into_iter()
            .find(|job| job.id == thread.key && job.persona_id == persona_id)
            .map_or_else(
                || vec![Ability::Computer, Ability::Folders, Ability::McpServers],
                |job| job.without.unwrap_or_default(),
            );
        Ok(super::agent::clone_of(
            persona,
            &self.info(persona_id),
            &without,
        ))
    }
}

/// A file from the teammate's workspace, found as its read tools find one.
pub(super) async fn from_workspace(
    persona: &Persona,
    root: &Path,
    requested: &str,
    capability: Option<CapabilityLease>,
    recorded: bool,
) -> Result<Taken, String> {
    let workspace = Workspace::open_with_capability(
        PathBuf::from(&persona.cwd),
        persona.reach.unwrap_or_default(),
        crate::paths::tool_output_dir(root, &persona.id),
        persona.folders.as_deref().unwrap_or_default(),
        crate::session::bound_identity(persona),
        capability,
    )
    .map_err(|error| error.to_string())?;
    let requested = requested.to_string();
    tokio::task::spawn_blocking(move || {
        let (file, size, path) = if recorded {
            workspace.open_recorded_to_send(Path::new(&requested))
        } else {
            workspace.open_to_send(&requested)
        }
        .map_err(|error| error.to_string())?;
        let name = file_name(&requested);
        if size > sent::MAX_BYTES {
            return Err(sent::too_large(&name, Some(size)));
        }
        let mut bytes = Vec::with_capacity(size as usize);
        file.take(sent::MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("{requested} could not be read: {error}"))?;
        if bytes.len() as u64 > sent::MAX_BYTES {
            return Err(sent::too_large(&name, None));
        }
        let origin = match path.strip_prefix(workspace.display_root()) {
            Ok(inside) => format!("{} in the workspace", inside.display()),
            Err(_) => hotline_support::plain_path::plain(&path)
                .display()
                .to_string(),
        };
        Ok(Taken {
            name,
            bytes,
            origin,
        })
    })
    .await
    .map_err(|_| "The file could not be read.".to_string())?
}

/// Makes the file what it will be kept as, off the async workers: an image
/// is decoded and encoded again.
pub(super) async fn prepare(
    name: String,
    bytes: Vec<u8>,
    generated: bool,
) -> Result<Prepared, String> {
    let permit = DECODERS
        .acquire()
        .await
        .map_err(|_| "The file could not be prepared.".to_string())?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if generated {
            sent::generated::prepare(&name, bytes)
        } else {
            sent::prepare(&name, bytes)
        }
    })
    .await
    .map_err(|_| "The file could not be prepared.".to_string())?
}

fn file_name(path: &str) -> String {
    Path::new(path.trim())
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Which part of the screen a screenshot shows. A region is what `capture`
/// takes when it is given both.
fn screen_origin(window: Option<&str>, region: Option<[i64; 4]>) -> String {
    match (window, region) {
        (_, Some([x, y, width, height])) => {
            format!("{width} × {height} of the computer's screen at {x}, {y}")
        }
        (Some(window), None) => format!("the window {window:?} on the computer's screen"),
        (None, None) => "the computer's screen".to_string(),
    }
}

/// What the teammate is told once the person has the file.
fn sent_sentence(file: &Prepared) -> String {
    let size = sent::size_text(file.bytes.len() as u64);
    match (file.kind, file.dimensions, file.unfit) {
        (AttachmentKind::Image, Some((width, height)), _) => {
            format!("Sent {} ({width} × {height}, {size}).", file.name)
        }
        (_, _, Some(unfit)) => format!(
            "Sent {} ({size}) as a file rather than a picture: {}.",
            file.name,
            unfit.plainly()
        ),
        _ => format!("Sent {} ({size}).", file.name),
    }
}
