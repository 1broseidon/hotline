//! Where Hotline keeps its state, spelled exactly the way the Bun main spells it.
//!
//! Every path here names a file the main process already reads and writes.
//! Byte-for-byte agreement on names is what lets a method move to Rust while
//! the files stay where they are.

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The data directory: `HOTLINE_DATA_DIR`, or the platform's application
/// support directory.
pub fn data_root() -> PathBuf {
    if let Ok(dir) = env::var("HOTLINE_DATA_DIR")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir);
    }
    let home = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        home.join("Library")
            .join("Application Support")
            .join("Hotline")
    } else if cfg!(target_os = "windows") {
        env::var_os("APPDATA")
            .map_or_else(|| home.join("AppData").join("Roaming"), PathBuf::from)
            .join("Hotline")
    } else {
        env::var_os("XDG_DATA_HOME")
            .map_or_else(|| home.join(".local").join("share"), PathBuf::from)
            .join("hotline")
    }
}

fn percent(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("%{byte:02X}")).collect()
}

/// A logical id as one portable filesystem component.
///
/// `%` is escaped first, making the encoding reversible without a prefix and
/// leaving the UUID-only names already on disk unchanged. The set is Windows'
/// forbidden filename set plus control bytes, trailing dots or spaces, and
/// device names; applying it on every OS makes moved data keep its names.
pub fn encode_file_component(value: &str) -> String {
    assert!(!value.is_empty(), "an empty value cannot name a file");
    let reserved = is_reserved_device_name(value);
    let mut encoded = String::new();
    for character in value.chars() {
        let forbidden = matches!(
            character,
            '%' | '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '\u{0}'
                ..='\u{1f}' | '\u{7f}'
        );
        if forbidden {
            encoded.push_str(&percent(character.to_string().as_bytes()));
        } else {
            encoded.push(character);
        }
    }
    let trimmed_len = encoded.trim_end_matches([' ', '.']).len();
    if trimmed_len < encoded.len() {
        let tail = percent(&encoded.as_bytes()[trimmed_len..]);
        encoded.truncate(trimmed_len);
        encoded.push_str(&tail);
    }
    if reserved {
        let first = encoded.chars().next().unwrap_or_default();
        encoded = format!("%{:02X}{}", first as u32, &encoded[first.len_utf8()..]);
    }
    encoded
}

fn is_reserved_device_name(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let name = lower.split('.').next().unwrap_or("");
    let stem_is_whole =
        lower.len() == name.len() || lower.as_bytes().get(name.len()) == Some(&b'.');
    stem_is_whole
        && (matches!(name, "con" | "prn" | "aux" | "nul")
            || (name.len() == 4
                && (name.starts_with("com") || name.starts_with("lpt"))
                && name.as_bytes()[3].is_ascii_digit()
                && name.as_bytes()[3] != b'0'))
}

/// New managed names use the portable component. A path-safe raw predecessor
/// still wins when it already exists, so files written before this encoding
/// continue in place rather than splitting their history. Only a name that
/// is one plain part of a path may be a predecessor: `.` and `..` (with no
/// suffix, the folder itself or the one above it, which always exist) and,
/// on Windows, a name with a `:` never are.
fn managed_path(directory: &Path, logical: &str, suffix: &str) -> PathBuf {
    let encoded = directory.join(format!("{}{suffix}", encode_file_component(logical)));
    if encoded == directory.join(format!("{logical}{suffix}")) {
        return encoded;
    }
    let plain = !logical.is_empty()
        && logical != "."
        && logical != ".."
        && !logical.contains(['/', '\\'])
        && !(cfg!(windows) && logical.contains(':'));
    if plain {
        let legacy = directory.join(format!("{logical}{suffix}"));
        if legacy.exists() && !encoded.exists() {
            return legacy;
        }
    }
    encoded
}

/// The room's own stream: the roster, the settings, and everything else the
/// room remembers. One file and no epochs — only a tape is shipped by segment,
/// so only a tape needs them. It replaces the previous edition's `store.sqlite`
/// and `settings.json`.
pub fn room_path(root: &Path) -> PathBuf {
    root.join("room.jsonl")
}

/// The search index: FTS5 over every teammate's messages and chapters.
///
/// Not a source of truth. The main builds it from the transcripts and rebuilds
/// it whenever the two disagree, which is what makes it safe to delete.
pub fn index_path(root: &Path) -> PathBuf {
    root.join("index.sqlite")
}

/// The ACP registry's published catalogue, as last fetched. A cache and
/// nothing more: deleting it costs one fetch, and an empty one still leaves
/// the agents Hotline was taught by hand.
pub fn acp_registry_path(root: &Path) -> PathBuf {
    root.join("cache").join("acp-registry.json")
}

/// The ACP launch commands that have answered on this machine, which is how a
/// start knows whether `npx` or `uvx` may still be downloading the package. A
/// cache: deleting it gives each agent's next start the longer bound once.
pub fn acp_started_path(root: &Path) -> PathBuf {
    root.join("cache").join("acp-started.json")
}

/// What the desk keeps of one teammate about Grok Build, one empty file per
/// teammate and fact, so each is set and taken with one create or one
/// remove, which two starts racing cannot both win: `told-approves` (told
/// once that its CLI approves everything by its own settings), `from-cursor`
/// (moved over from Cursor, which picks the legacy Cursor CLI over the
/// legacy Grok CLI for it) and `untold-move` (moved over, its first Grok
/// Build session not yet opened). The file is named by the teammate's id in
/// hex, since a linked desk's ids hold a `/`.
pub fn grok_build_mark(root: &Path, fact: &str, persona_id: &str) -> PathBuf {
    let name: String = persona_id
        .bytes()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    root.join("grok-build").join(fact).join(name)
}

/// The models each ACP agent last reported on this machine, and when, so the
/// picker can list them before a teammate runs on the agent. A cache.
pub fn acp_models_path(root: &Path) -> PathBuf {
    root.join("cache").join("acp-models.json")
}

/// Where each version of the Codex ACP adapter keeps the Codex it ships
/// with, by the adapter's npm package: the `package.json` of that Codex, as
/// the adapter itself resolves it in npx's cache. A cache: deleting it costs
/// one `npx` run per adapter version, after which its next start may run
/// the Codex installed on the desk instead.
pub fn codex_bundled_path(root: &Path) -> PathBuf {
    root.join("cache").join("codex-bundled.json")
}

/// What models.dev said of the wired providers' models, gathered over every
/// fetch this desk made, and when it last fetched. A cache: deleting it
/// leaves the snapshot the build carries until the next fetch.
pub fn models_dev_path(root: &Path) -> PathBuf {
    root.join("cache").join("models-dev.json")
}

/// When the desk last listed its connections' models again as it started,
/// so it does that at most twice a day whether or not models.dev answers.
/// A cache: deleting it costs one listing at the next start.
pub fn listings_at_path(root: &Path) -> PathBuf {
    root.join("cache").join("listings-at.json")
}

/// What briefing each reopenable ACP session was last given, one small file
/// per backend and session, so a session reopened on a new process is not
/// told it twice. A cache: deleting it costs one briefing per session.
pub fn acp_briefed_dir(root: &Path) -> PathBuf {
    root.join("cache").join("acp-briefed")
}

/// The latest plan usage reading of each harness login on this desk, by the
/// backend id the login is one per. A cache: each reading says when it was
/// taken, and a missing file is a desk that has read none yet.
pub fn plan_usage_path(root: &Path) -> PathBuf {
    root.join("cache").join("plan-usage.json")
}

/// The empty folder a harness's CLI is started in to read its login's plan,
/// one per agent. No session is opened there and nothing is written.
pub fn plan_read_dir(root: &Path, backend_id: &str) -> PathBuf {
    root.join("cache")
        .join("plan-read")
        .join(one_name(backend_id))
}

/// The empty folders the daily look at an agent's models opens its session
/// in, one per agent. Nothing is asked of the agent there.
pub fn acp_look_dir(root: &Path, backend_id: &str) -> PathBuf {
    root.join("cache")
        .join("acp-look")
        .join(one_name(backend_id))
}

/// The empty folder an adapter fetched through `npx` or `uvx` is started in,
/// one per teammate. `npx` takes its working folder as a project and reads
/// its `.npmrc` and `node_modules/`, so the teammate's own folder, which the
/// teammate can write, would choose what runs. One per teammate, so an
/// adapter that wrongly works in its own folder cannot mix two teammates.
pub fn acp_start_dir(root: &Path, persona_id: &str) -> PathBuf {
    root.join("cache")
        .join("acp-start")
        .join(one_name(persona_id))
}

/// The folder the desk runs its harness update checks and updates in
/// (`npm view`, `npm install -g`, a CLI's `--version`), so they do not run
/// wherever the desk was started: `npm` reads the `.npmrc` of the folder it
/// runs in. Nothing is kept there.
pub fn harness_updates_dir(root: &Path) -> PathBuf {
    root.join("cache").join("harness-updates")
}

/// Where a teammate's tools leave the whole of an output too long to hand
/// back, a folder per teammate, its id made one plain name.
pub fn tool_output_dir(root: &Path, persona_id: &str) -> PathBuf {
    root.join("tool-output").join(one_name(persona_id))
}

/// Any id or name from a record as one plain folder name: its encoding, or
/// `%` for an empty one, which no encoding makes. Ids this edition mints are
/// their own encoding.
pub fn one_name(value: &str) -> String {
    if value.is_empty() {
        "%".to_string()
    } else {
        encode_file_component(value)
    }
}

/// Where the desktop app writes what it would otherwise print: `[startup]`
/// lines, a failed agent's reason, a panic. `hotline.log` and the one before
/// it, `hotline.log.1`.
pub fn logs_dir(root: &Path) -> PathBuf {
    root.join("logs")
}

/// Every finished round of a Hotline Agent turn, one JSON line each, with the
/// tokens it used: what a turn's summed record cannot say. Held to a cap,
/// with one previous file as `rounds.jsonl.1`, and never backed up.
pub fn rounds_log(root: &Path) -> PathBuf {
    logs_dir(root).join("rounds.jsonl")
}

/// Agents the ACP registry ships as prebuilt archives, unpacked one folder per
/// agent and archive. Safe to delete: the next start downloads it again.
pub fn acp_agents_dir(root: &Path) -> PathBuf {
    root.join("acp-agents")
}

/// The speech models a provider offered when last asked, for the "Use for"
/// pickers. A cache and nothing more: it holds model names and voices, never
/// a key, and deleting it costs one fetch.
pub fn speech_models_path(root: &Path, provider_id: &str) -> PathBuf {
    root.join("cache")
        .join(format!("speech-models-{provider_id}.json"))
}

/// The skills gateway: the operator's folder of skills, one directory each,
/// granted per teammate. Made on first use; empty until a skill is added.
pub fn skills_path(root: &Path) -> PathBuf {
    root.join("skills")
}

/// The standard folder of a person's own skills, `~/.agents/skills`: the
/// Agent Skills convention, which other agents on the machine read too.
/// None on a machine without a home.
pub fn default_skills_home() -> Option<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join(".agents").join("skills"))
}

/// Resolve `name` against an explicit `PATH` value. `extras` is the
/// packaged-Mac directories; tests that hand in a fake PATH turn them off
/// so a real runtime on this machine cannot leak into the probe.
pub fn resolve_command_in(name: &str, path: Option<&OsStr>, extras: bool) -> Option<PathBuf> {
    if name.contains(['/', '\\']) {
        let path = PathBuf::from(name);
        return path.is_file().then_some(path);
    }
    let mut dirs: Vec<PathBuf> = path
        .map(|path| env::split_paths(path).collect())
        .unwrap_or_default();
    if extras {
        for extra in extra_bin_dirs() {
            if !dirs.contains(&extra) {
                dirs.push(extra);
            }
        }
    }
    let extensions: Vec<String> = if cfg!(windows) {
        env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .map(str::to_string)
            .collect()
    } else {
        vec![String::new()]
    };
    dirs.into_iter()
        .flat_map(|directory| {
            extensions
                .iter()
                .map(move |extension| directory.join(format!("{name}{extension}")))
        })
        .find(|candidate| candidate.is_file())
}

fn extra_bin_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
    ];
    if let Some(home) = env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local").join("bin"));
    }
    dirs
}

pub fn workspaces_dir(root: &Path) -> PathBuf {
    root.join("workspaces")
}

/// Where a teammate works when nobody named a directory for it.
pub fn default_workspace(root: &Path, persona_id: &str) -> PathBuf {
    managed_path(&workspaces_dir(root), persona_id, "")
}

pub fn transcripts_dir(root: &Path) -> PathBuf {
    root.join("transcripts")
}

/// The legacy flat transcript, which readers keep consulting as the epoch-1 segment.
pub fn transcript_path(root: &Path, persona_id: &str) -> PathBuf {
    managed_path(&transcripts_dir(root), persona_id, ".jsonl")
}

/// Directory of a teammate's epoch segments, a sibling of the flat file.
pub fn transcript_segments_dir(root: &Path, persona_id: &str) -> PathBuf {
    managed_path(&transcripts_dir(root), persona_id, "")
}

pub fn transcript_segment_path(root: &Path, persona_id: &str, epoch: u64) -> PathBuf {
    transcript_segments_dir(root, persona_id).join(format!("{epoch}.jsonl"))
}

/// One conversation between two teammates: its tape and its metadata.
pub fn threads_dir(root: &Path) -> PathBuf {
    root.join("threads")
}

/// Undoes `encode_file_component`, one escaped byte at a time.
///
/// Byte at a time and not sequence at a time because that is what the main
/// does: it encodes a character as its UTF-8 bytes and decodes each `%XX` with
/// `String.fromCharCode`, so a multi-byte character does not survive the round
/// trip. The names this is asked about are thread keys, whose participants are
/// ids with no escapable character in them, and matching the main matters more
/// here than being right on a name neither of them can produce.
pub fn decode_file_component(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = String::new();
    let mut index = 0;
    while index < bytes.len() {
        let escape = bytes.get(index) == Some(&b'%')
            && bytes[index + 1..]
                .iter()
                .take(2)
                .filter(|byte| byte.is_ascii_hexdigit())
                .count()
                == 2;
        if escape {
            let hex = &value[index + 1..index + 3];
            decoded.push(char::from(u8::from_str_radix(hex, 16).unwrap_or(b'?')));
            index += 3;
        } else {
            let character = value[index..].chars().next().unwrap_or_default();
            decoded.push(character);
            index += character.len_utf8();
        }
    }
    decoded
}

/// A desk id as desks give them out: a UUID, or anything as plain.
pub fn valid_desk_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// A teammate id as a room mints them.
pub fn valid_persona_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A linked teammate's id here: its desk's id, a slash, its own id there.
pub fn qualified(desk_id: &str, persona_id: &str) -> String {
    format!("{desk_id}/{persona_id}")
}

/// The desk and the teammate a node-qualified id names, when it is one.
pub fn split(id: &str) -> Option<(&str, &str)> {
    let (desk, persona) = id.split_once('/')?;
    (valid_desk_id(desk) && valid_persona_id(persona)).then_some((desk, persona))
}

/// Whether this id names a teammate on another desk.
pub fn is_linked(id: &str) -> bool {
    split(id).is_some()
}

/// A participant id that can stand in a thread key. `~` separates the two, and
/// `.` would let a key climb out of the threads directory. A teammate on a
/// linked desk is the one id with a `/` in it (`deskId/personaId`): the file
/// name escapes it, so the key is still one file in the directory.
fn safe_thread_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(['~', '.']) && (!id.contains('/') || is_linked(id))
}

/// The key naming the conversation between two teammates, whoever asked.
///
/// Sorted by UTF-16 code unit rather than by byte, because the main sorts with
/// `Array.prototype.sort` and a key the two processes spelled differently would
/// be two files for one conversation.
pub fn thread_key(a: &str, b: &str) -> Option<String> {
    if !safe_thread_id(a) || !safe_thread_id(b) {
        return None;
    }
    if a.encode_utf16().gt(b.encode_utf16()) {
        Some(format!("{b}~{a}"))
    } else {
        Some(format!("{a}~{b}"))
    }
}

/// Splits a key back into its two participants, refusing anything that does
/// not spell itself the same way again.
///
/// The first is the thread's `user` side and the second its `agent` side —
/// that is how the sidecar is written, here and in the previous edition — so
/// this is also what decides which way round a pair's messages are stored.
pub fn thread_participants(key: &str) -> Option<(&str, &str)> {
    let (a, b) = key.split_once('~')?;
    if b.contains('~') || thread_key(a, b).as_deref() != Some(key) {
        return None;
    }
    Some((a, b))
}

pub fn thread_path(root: &Path, key: &str) -> Option<PathBuf> {
    thread_participants(key)?;
    Some(managed_path(&threads_dir(root), key, ".jsonl"))
}

/// Where subagent runs keep their transcripts, one file per run.
pub fn runs_dir(root: &Path) -> PathBuf {
    root.join("runs")
}

/// The file one run's events are written to. A run id is minted by the room
/// as a UUID, so anything with a character a UUID never has names no file.
pub fn run_path(root: &Path, id: &str) -> Option<PathBuf> {
    let plausible = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-');
    plausible.then(|| runs_dir(root).join(format!("{id}.jsonl")))
}

/// Where side threads keep their transcripts, one file per thread.
pub fn sides_dir(root: &Path) -> PathBuf {
    root.join("sides")
}

/// The file one side thread's events are written to. A side id is minted by
/// the room as a UUID, so anything with a character a UUID never has names no
/// file.
pub fn side_path(root: &Path, id: &str) -> Option<PathBuf> {
    let plausible = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-');
    plausible.then(|| sides_dir(root).join(format!("{id}.jsonl")))
}

/// Where each teammate's asides are kept, one file per teammate.
pub fn asides_dir(root: &Path) -> PathBuf {
    root.join("asides")
}

/// The file the asides a teammate has been left are written to, named by
/// the teammate's id.
pub fn asides_path(root: &Path, persona_id: &str) -> Option<PathBuf> {
    valid_persona_id(persona_id).then(|| asides_dir(root).join(format!("{persona_id}.jsonl")))
}

/// Where each teammate's inbox is kept, one file per teammate.
pub fn inbox_dir(root: &Path) -> PathBuf {
    root.join("inbox")
}

/// The file the items sent to a teammate are written to, named by the
/// teammate's id. For a teammate on a linked desk (`deskId/personaId`) it is
/// what this desk keeps of the items its own teammates sent there, each with
/// where it stands on its way (`InboxItem::crossing`), named
/// `deskId@personaId`: `@` is in no id a room mints, so no teammate's own
/// inbox can share the file.
pub fn inbox_path(root: &Path, persona_id: &str) -> Option<PathBuf> {
    if let Some((desk, persona)) = split(persona_id) {
        return Some(inbox_dir(root).join(format!("{desk}@{persona}.jsonl")));
    }
    valid_persona_id(persona_id).then(|| inbox_dir(root).join(format!("{persona_id}.jsonl")))
}

/// Every teammate on a linked desk this desk keeps sent items for, by its
/// qualified id ([`inbox_path`]), in no particular order.
pub fn linked_inboxes(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(inbox_dir(root)) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let (desk, persona) = name.strip_suffix(".jsonl")?.split_once('@')?;
            let id = qualified(desk, persona);
            is_linked(&id).then_some(id)
        })
        .collect()
}

/// Every teammate of this desk that has an inbox here, by its id, deleted
/// ones included, in no particular order: what a linked desk is owed a
/// receipt for can be in the inbox of a teammate no longer on the roster.
pub fn local_inboxes(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(inbox_dir(root)) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let id = name.strip_suffix(".jsonl")?;
            valid_persona_id(id).then(|| id.to_string())
        })
        .collect()
}

/// Where each teammate's living open loops are kept, one file per teammate.
pub fn loops_dir(root: &Path) -> PathBuf {
    root.join("loops")
}

/// The file a teammate's open loops are written to, named by the teammate's id.
pub fn loops_path(root: &Path, persona_id: &str) -> Option<PathBuf> {
    valid_persona_id(persona_id).then(|| loops_dir(root).join(format!("{persona_id}.jsonl")))
}

/// Where jobs keep their threads, one file per job.
pub fn jobs_dir(root: &Path) -> PathBuf {
    root.join("jobs")
}

/// The file one job's thread is written to, named by the job's id. A job id
/// is minted by the room as a UUID, so anything with a character a UUID
/// never has names no file.
pub fn job_path(root: &Path, id: &str) -> Option<PathBuf> {
    let plausible = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-');
    plausible.then(|| jobs_dir(root).join(format!("{id}.jsonl")))
}

/// Where voice calls keep their transcripts, one file per call.
pub fn calls_dir(root: &Path) -> PathBuf {
    root.join("calls")
}

/// The file one call's events are written to. A call id is a UUID the client
/// minted, so anything with a character a UUID never has names no file.
pub fn call_path(root: &Path, id: &str) -> Option<PathBuf> {
    let plausible = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-');
    plausible.then(|| calls_dir(root).join(format!("{id}.jsonl")))
}

pub fn thread_meta_path(root: &Path, key: &str) -> Option<PathBuf> {
    thread_participants(key)?;
    Some(managed_path(&threads_dir(root), key, ".json"))
}

/// Files teammates have sent the person: the desk's own copies, a directory
/// per teammate and one per message inside it.
pub fn sent_files_dir(root: &Path) -> PathBuf {
    root.join("files")
}

/// The directory of the file one message carries, which keeps the name it
/// was sent under. A message id is minted by the room as a UUID, so anything
/// with a character a UUID never has names no directory.
pub fn sent_file_dir(root: &Path, persona_id: &str, event_id: &str) -> Option<PathBuf> {
    let plausible = !persona_id.is_empty()
        && !event_id.is_empty()
        && event_id.len() <= 64
        && event_id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-');
    plausible.then(|| managed_path(&sent_files_dir(root), persona_id, "").join(event_id))
}

/// The teammates' pictures: a directory per teammate, and inside it one PNG
/// per picture, named by the hash of its bytes.
pub fn avatars_dir(root: &Path) -> PathBuf {
    root.join("avatars")
}

/// The directory one teammate's pictures are kept in.
pub fn avatar_dir(root: &Path, persona_id: &str) -> PathBuf {
    managed_path(&avatars_dir(root), persona_id, "")
}

/// Where a picture is kept, or nothing when the hash is not the 64 lowercase
/// hex digits of one.
pub fn avatar_path(root: &Path, persona_id: &str, hash: &str) -> Option<PathBuf> {
    let genuine = hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    genuine.then(|| avatar_dir(root, persona_id).join(format!("{hash}.png")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A teammate's start folder is one plain name directly under
    /// `cache/acp-start`, whatever its id holds: no separator and no `..`
    /// can take it anywhere else in the desk's folder or out of it.
    #[test]
    fn a_start_folder_is_one_name_under_the_cache() {
        let root = Path::new("/desk");
        let under = root.join("cache").join("acp-start");
        for id in ["ada", "..", ".", "../ada", "a/b", "a\\b", "desk/lou", ""] {
            let folder = acp_start_dir(root, id);
            assert_eq!(folder.parent(), Some(under.as_path()), "{id}");
            let name = folder.file_name().unwrap().to_str().unwrap();
            assert!(name != "." && name != "..", "{id}: {name}");
            assert!(!name.contains(['/', '\\']), "{id}: {name}");
        }
        assert_ne!(acp_start_dir(root, "ada"), acp_start_dir(root, "lou"));
    }

    #[test]
    fn a_qualified_id_names_a_desk_and_a_teammate_and_nothing_else() {
        assert_eq!(
            split("2f1c0a9e-desk/lou_1"),
            Some(("2f1c0a9e-desk", "lou_1"))
        );
        assert_eq!(qualified("desk", "lou"), "desk/lou");
        for not in [
            "lou",
            "/lou",
            "desk/",
            "desk/lou/again",
            "de.sk/lou",
            "desk/l~ou",
            "../lou",
            "desk/..",
        ] {
            assert_eq!(split(not), None, "{not}");
        }
    }

    /// What this desk keeps of the items sent to a teammate on a linked desk
    /// is one file beside its own teammates' inboxes, under a name none of
    /// theirs can have, and it is found again by that teammate's id.
    #[test]
    fn a_linked_teammates_inbox_is_one_file_no_local_teammate_can_share() {
        let root = tempfile::tempdir().unwrap();
        let lou = inbox_path(root.path(), "grizzly-desk/lou").unwrap();
        assert_eq!(lou.parent(), Some(inbox_dir(root.path()).as_path()));
        assert_eq!(lou.file_name().unwrap(), "grizzly-desk@lou.jsonl");
        assert!(!valid_persona_id("grizzly-desk@lou"));
        for bad in [
            "grizzly/lou/x",
            "../lou",
            "gr.izzly/lou",
            "/lou",
            "lou@grizzly",
        ] {
            assert_eq!(inbox_path(root.path(), bad), None, "{bad}");
        }
        std::fs::create_dir_all(inbox_dir(root.path())).unwrap();
        for name in [
            "grizzly-desk@lou.jsonl",
            "ada.jsonl",
            "x@..jsonl",
            "a@b@c.jsonl",
        ] {
            std::fs::write(inbox_dir(root.path()).join(name), "").unwrap();
        }
        assert_eq!(linked_inboxes(root.path()), ["grizzly-desk/lou"]);
    }

    #[test]
    fn uuid_names_are_unchanged() {
        let id = "89bbac55-e7ac-4409-a709-115f33bb12f0";
        assert_eq!(encode_file_component(id), id);
    }

    #[test]
    fn a_thread_key_names_the_pair_the_same_way_whoever_asked() {
        assert_eq!(thread_key("bob", "ada").as_deref(), Some("ada~bob"));
        assert_eq!(thread_key("ada", "bob").as_deref(), Some("ada~bob"));
        // `~` separates, and `.` or a stray `/` would let a key climb out of
        // the threads directory, so an id holding one is not an id.
        for bad in ["", "a~b", "a/b/c", "/b", "a/", "a.b", "../b"] {
            assert_eq!(thread_key(bad, "ada"), None);
            assert_eq!(thread_key("ada", bad), None);
        }
        // A teammate on a linked desk is named by its desk, and its thread is
        // one escaped file beside the others.
        let key = thread_key("ada", "grizzly/lou").unwrap();
        assert_eq!(key, "ada~grizzly/lou");
        assert_eq!(thread_participants(&key), Some(("ada", "grizzly/lou")));
        let path = thread_path(Path::new("/data"), &key).unwrap();
        assert_eq!(
            path.parent(),
            Some(threads_dir(Path::new("/data")).as_path())
        );
    }

    #[test]
    fn a_path_is_refused_for_anything_that_does_not_spell_itself_again() {
        let root = Path::new("/data");
        assert!(thread_path(root, "ada~bob").is_some());
        assert!(thread_meta_path(root, "ada~bob").is_some());
        for bad in ["bob~ada", "ada~bob~cal", "ada", "..~ada", "~ada"] {
            assert!(thread_path(root, bad).is_none(), "{bad}");
            assert!(thread_meta_path(root, bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn decoding_undoes_an_encoded_name_one_escaped_byte_at_a_time() {
        assert_eq!(decode_file_component("a%2Fb%3Ac"), "a/b:c");
        assert_eq!(decode_file_component("100%25"), "100%");
        assert_eq!(decode_file_component("%43ON"), "CON");
        // Not an escape: a `%` with nothing legible after it stands as itself.
        assert_eq!(decode_file_component("50%~ada"), "50%~ada");
        assert_eq!(decode_file_component("%zz"), "%zz");
        assert_eq!(decode_file_component("%2"), "%2");
    }

    #[test]
    fn forbidden_characters_and_trailing_dots_are_escaped_like_the_main_does() {
        assert_eq!(encode_file_component("a/b:c"), "a%2Fb%3Ac");
        assert_eq!(encode_file_component("100%"), "100%25");
        assert_eq!(encode_file_component("name. "), "name%2E%20");
        assert_eq!(encode_file_component("CON"), "%43ON");
        assert_eq!(encode_file_component("com1.txt"), "%63om1.txt");
        assert_eq!(encode_file_component("console"), "console");
    }

    /// Shield's fifth pass, V2: a raw name that is already on disk is kept
    /// for a name made before the encoding, but `.` and `..` always are, so
    /// they never name the folder itself or the data root above it.
    #[test]
    fn dot_names_never_take_the_legacy_raw_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(workspaces_dir(root)).unwrap();
        std::fs::create_dir_all(avatars_dir(root)).unwrap();
        std::fs::create_dir_all(transcripts_dir(root)).unwrap();
        std::fs::create_dir_all(sent_files_dir(root)).unwrap();
        for id in [".", ".."] {
            let encoded = encode_file_component(id);
            assert_eq!(
                default_workspace(root, id),
                workspaces_dir(root).join(&encoded)
            );
            assert_eq!(avatar_dir(root, id), avatars_dir(root).join(&encoded));
            assert_eq!(
                transcript_segments_dir(root, id),
                transcripts_dir(root).join(&encoded)
            );
            if let Some(sent) = sent_file_dir(root, id, "e1") {
                assert_eq!(sent, sent_files_dir(root).join(&encoded).join("e1"));
            }
        }
        // A plain legacy name on disk still wins.
        std::fs::create_dir_all(workspaces_dir(root).join("100%")).unwrap();
        assert_eq!(
            default_workspace(root, "100%"),
            workspaces_dir(root).join("100%")
        );
    }
}
