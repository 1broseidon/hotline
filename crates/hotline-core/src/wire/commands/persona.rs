//! A teammate on the room stream: made, changed, pinned, made lead and
//! removed.

use super::{append, now};
use crate::computer::Taken;
use crate::contract::SkillPolicy;
use crate::contract::{
    FolderGrant, McpPolicy, Persona, PersonaComputer, PersonaDraft, PolicyMode, Reach, SessionInfo,
};
use crate::driver::HOTLINE_BACKEND_ID;
use crate::driver::acp::registry::canonical;
use crate::log::{Log, StreamId};
use crate::session::avatar::face;
use crate::session::consent;
use crate::wire::RoomHandle;
use crate::{paths, room};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

/// A drafted field that is present and not blank, trimmed.
fn given(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// The backend a draft takes when it names none: the room's chosen default,
/// or Hotline Agent itself.
fn default_backend_id(log: &Log) -> String {
    room::settings(log)
        .get("defaultBackendId")
        .and_then(Value::as_str)
        .unwrap_or(HOTLINE_BACKEND_ID)
        .to_string()
}

/// A teammate as the previous edition's `createPersona` made one: a fresh uuid,
/// the room's default backend, a workspace under the data directory, and
/// every capability its policy can give.
pub(super) fn create_persona(log: &Log, draft: PersonaDraft) -> Result<Value, String> {
    build_persona(log, Uuid::new_v4().to_string(), draft)
}

/// The write behind both `persona.create` and `mobile.persona_create`: the
/// id is the caller's, a fresh uuid for the desk and a phone's own
/// `requestId` for a mobile create, so a retried create finds the teammate
/// already made instead of a second one.
fn build_persona(log: &Log, id: String, draft: PersonaDraft) -> Result<Value, String> {
    let persona = drafted_persona(log, id, draft)?;
    add_persona(log, &persona)?;
    Ok(persona.served())
}

/// The teammate a draft makes, with the room's defaults filled in, before
/// it is written. The lead's `add_teammate` shows the person this on its card,
/// so what they approve is what [`add_persona`] later writes.
pub(crate) fn drafted_persona(
    log: &Log,
    id: String,
    draft: PersonaDraft,
) -> Result<Persona, String> {
    let stamped = now();
    let backend_id =
        canonical(&given(draft.backend_id).unwrap_or_else(|| default_backend_id(log))).to_string();
    // A Hotline Agent draft that leaves the model blank takes the room's
    // standing choice, so the teammate starts on what Settings named
    // rather than whichever model happens to lead the catalogue.
    let model_id = given(draft.model_id).or_else(|| {
        if backend_id != HOTLINE_BACKEND_ID {
            return None;
        }
        crate::models::preferred_model(&room::settings(log))
    });
    let (cwd, cwd_identity) = kept_cwd(given(draft.cwd).unwrap_or_else(|| {
        paths::default_workspace(log.root(), &id)
            .to_string_lossy()
            .into_owned()
    }))?;
    let folders = checked_folders(draft.folders, &cwd, log.root())?;
    let face_seed = draft
        .face_seed
        .map(|seed| face::checked_seed(&seed).map(str::to_string))
        .transpose()?;
    // A teammate drawn from a face seed answers in the bubble that face
    // wears, which is written down only where its id would give another.
    let bubble = face_seed.as_deref().and_then(|seed| {
        let worn = face::own_bubble(seed).name;
        (worn != face::own_bubble(&id).name).then(|| worn.to_string())
    });
    if draft
        .computer
        .as_ref()
        .is_some_and(|c| c.workload.is_some())
    {
        return Err("Choose a Space computer after adding the teammate.".into());
    }
    let persona = Persona {
        cwd_identity,
        node: None,
        id,
        name: given(Some(draft.name)).unwrap_or_else(|| "Untitled".to_string()),
        goal: given(draft.goal).unwrap_or_default(),
        avatar: None,
        team: given(draft.team),
        bubble,
        face_seed,
        backend_id,
        cwd,
        // The workspace is the wall unless the draft asked for the machine,
        // and an absent reach is the workspace, so only the wider one is
        // written down.
        reach: draft.reach.filter(|reach| *reach == Reach::Machine),
        folders,
        model_id,
        mode_id: None,
        effort_id: given(draft.effort_id),
        config_choices: std::collections::BTreeMap::new(),
        effort_by_model: std::collections::BTreeMap::new(),
        harness_override: None,
        hop_notice: None,
        mcp_policy: McpPolicy {
            mode: PolicyMode::None,
            server_ids: Vec::new(),
        },
        skill_policy: SkillPolicy::default(),
        background_work: draft.background_work.unwrap_or(false),
        web_search_policy: None,
        computer: draft.computer,
        secrets: None,
        secret_grants: None,
        voice: None,
        session_checkpoints: Vec::new(),
        last_session_id: None,
        created_at: stamped,
        updated_at: stamped,
        archived_at: None,
    };
    Ok(persona)
}

/// Writes a drafted teammate onto the room stream.
pub(crate) fn add_persona(log: &Log, persona: &Persona) -> Result<(), String> {
    let _tag = crate::remote::tags::admit_teammate(log.root())?;
    room::append_persona(log, persona)?;
    // The desk's first teammate is its lead.
    room::settle_lead(log)?;
    Ok(())
}

/// All a phone may say about a teammate it creates. The type has no room for
/// reach, cwd, computer or background work, so those cannot arrive here.
pub(super) struct MobileDraft {
    pub(super) name: String,
    pub(super) goal: Option<String>,
    pub(super) backend_id: Option<String>,
    pub(super) model_id: Option<String>,
    pub(super) effort_id: Option<String>,
}

/// `mobile.persona_create`: the phone's own narrow create. `requestId`
/// becomes the id, so a lost acknowledgement's retry finds the teammate
/// already made rather than making a second one. Everything the phone
/// cannot express — reach, cwd, computer, background work — is left at
/// [`build_persona`]'s safest default by never being named in the draft.
pub(super) async fn mobile_persona_create(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    request_id: &str,
    asked: MobileDraft,
) -> Result<Value, String> {
    let MobileDraft {
        name,
        goal,
        backend_id,
        model_id,
        effort_id,
    } = asked;
    let id = Uuid::parse_str(request_id)
        .map_err(|_| "requestId must be a uuid.".to_string())?
        .to_string();
    if let Some(existing) = room::roster(log)
        .into_iter()
        .find(|persona| persona.id == id)
    {
        return Ok(existing.served());
    }
    // The id is a teammate's record's for good: a create must not write
    // over one that is archived.
    if let Some(archived) = room::archived(log)
        .into_iter()
        .find(|persona| persona.id == id)
    {
        return Err(room::archived_words(&archived.name));
    }
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err("A teammate needs a name.".to_string());
    }
    let backend_id =
        canonical(&given(backend_id).unwrap_or_else(|| default_backend_id(log))).to_string();
    match room.backend(&backend_id).await {
        None => return Err(format!("There is no harness {backend_id} on this desk.")),
        Some(backend) if backend.unavailable.is_some() => {
            return Err(format!(
                "{} is not ready: {}",
                backend.name,
                backend.unavailable.unwrap_or_default()
            ));
        }
        Some(_) => {}
    }
    let draft = PersonaDraft {
        name,
        goal,
        team: None,
        backend_id: Some(backend_id),
        cwd: None,
        reach: None,
        folders: None,
        model_id,
        effort_id,
        computer: None,
        background_work: None,
        face_seed: None,
    };
    build_persona(log, id, draft)
}

/// `mobile.persona_update`'s whole patch: only `name` and `goal` can be in
/// it, because the command has nowhere to carry anything else. A name is
/// trimmed and must not be blank; a goal is trimmed and may be, which
/// clears it.
pub(super) fn mobile_persona_patch(
    name: Option<String>,
    goal: Option<String>,
) -> Result<Value, String> {
    let mut patch = Map::new();
    if let Some(name) = name {
        let name = name.trim();
        if name.is_empty() {
            return Err("A teammate needs a name.".to_string());
        }
        patch.insert("name".into(), Value::from(name));
    }
    if let Some(goal) = goal {
        patch.insert("goal".into(), Value::from(goal.trim()));
    }
    if patch.is_empty() {
        return Err("Nothing to change: name a new name or goal.".to_string());
    }
    Ok(Value::Object(patch))
}

/// `mobile.persona_access`: the owner phone's access controls. Reach is
/// Hotline Agent's and a mode a harness's, so each is refused for the other
/// kind of teammate rather than stored where nothing reads it.
pub(super) async fn mobile_persona_access(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    id: &str,
    reach: Option<Reach>,
    mode_id: Option<String>,
    background_work: Option<bool>,
) -> Result<Value, String> {
    let persona = living(log, id)?;
    let hotline = persona.backend_id == HOTLINE_BACKEND_ID;
    if reach.is_none() && mode_id.is_none() && background_work.is_none() {
        return Err("Nothing to change: name a reach, a mode or background work.".to_string());
    }
    if reach.is_some() && !hotline {
        return Err(
            "Only a Hotline Agent teammate has a reach; a harness's access is its mode."
                .to_string(),
        );
    }
    if mode_id.is_some() && hotline {
        return Err("A Hotline Agent teammate has no mode; its access is its reach.".to_string());
    }
    // The mode first: it switches on the session running now, and the
    // restart background work asks for comes back in it. After that
    // restart, the mode would meet a session already revoked.
    if let Some(mode_id) = mode_id {
        set_mode(log, room, id, &mode_id).await?;
    }
    let mut patch = Map::new();
    if let Some(reach) = reach {
        patch.insert("reach".into(), json!(reach));
    }
    if let Some(background_work) = background_work {
        patch.insert("backgroundWork".into(), json!(background_work));
    }
    if !patch.is_empty() {
        apply_persona_update(log, room, id, &Value::Object(patch)).await?;
    }
    living(log, id).map(|persona| persona.served())
}

/// Merge only the owner's resource controls while holding the same gate as
/// desktop patches, so a concurrent image/mount/secret edit cannot be lost.
pub(super) async fn mobile_persona_computer(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    id: &str,
    enabled: Option<bool>,
    memory: Option<String>,
    cpus: Option<Option<f64>>,
) -> Result<Value, String> {
    if enabled.is_none() && memory.is_none() && cpus.is_none() {
        return Err("Nothing to change: name enabled, memory or CPUs.".into());
    }
    let held = room.policy_update_lock().lock_owned().await;
    let persona = living(log, id)?;
    // Enabling, disabling and clearing a CPU limit do not need a probe.
    if memory.is_some() || cpus.flatten().is_some() {
        let capacity = room.computer_capacity().await;
        if let Some(Some(cpus)) = cpus {
            validate_computer_cpus(cpus, capacity.cpus)?;
        }
        if let Some(memory) = &memory {
            validate_computer_memory(memory, capacity.memory_bytes)?;
        }
    }
    let mut computer = persona.computer.unwrap_or(PersonaComputer {
        workload: None,
        enabled: false,
        image: None,
        memory: None,
        cpus: None,
        pids: None,
        mounts: None,
    });
    if computer.workload.is_some() && (memory.is_some() || cpus.is_some() || enabled != Some(false))
    {
        return Err(
            "Choose where this computer runs in the teammate’s settings, under Computer.".into(),
        );
    }
    if let Some(enabled) = enabled {
        computer.enabled = enabled;
    }
    if let Some(memory) = memory {
        computer.memory = Some(memory);
    }
    if let Some(cpus) = cpus {
        computer.cpus = cpus;
    }
    apply_persona_update_locked(log, room, id, &json!({ "computer": computer }), held).await
}

fn validate_computer_cpus(cpus: f64, capacity: u32) -> Result<(), String> {
    if !cpus.is_finite() || cpus <= 0.0 || cpus > f64::from(capacity) || (cpus * 2.0).fract() != 0.0
    {
        return Err(format!(
            "CPUs must be positive half-core increments, at most {capacity}."
        ));
    }
    Ok(())
}

/// Whole m/M (MiB) and g/G (GiB) runtime spellings only. In particular,
/// decimal/fractional values are not rounded into an unintended grant.
fn validate_computer_memory(memory: &str, capacity: u64) -> Result<(), String> {
    const STEP: u64 = 512 * 1024 * 1024;
    let invalid = || {
        "Memory must be whole MiB or GiB (such as 4608m or 4g), at least 512 MiB and in 512 MiB increments.".to_string()
    };
    let (digits, scale) = match memory.as_bytes().last() {
        Some(b'm' | b'M') => (&memory[..memory.len() - 1], 1024_u64 * 1024),
        Some(b'g' | b'G') => (&memory[..memory.len() - 1], 1024_u64 * 1024 * 1024),
        _ => return Err(invalid()),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    let bytes = digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(scale))
        .ok_or_else(invalid)?;
    if bytes < STEP || !bytes.is_multiple_of(STEP) {
        return Err(invalid());
    }
    if bytes > capacity {
        return Err(format!(
            "Memory exceeds this computer's capacity of {} MiB.",
            capacity / (1024 * 1024)
        ));
    }
    Ok(())
}

/// What a pick of Always approve is refused with when Grok Build's
/// `requirements.toml` bars it.
pub(crate) const ALWAYS_APPROVE_BARRED: &str = "Blocked by Grok Build settings";

/// What a `persona.update` that names a mode is refused with.
pub(crate) const USE_MODE_PICKER: &str = "Use the mode picker";

/// Switches a harness teammate's mode and keeps it, so the teammate comes
/// back in it after a restart. A resting teammate's choice is kept unchecked
/// and put on its next session when the harness offers it then; the answer
/// is what the teammate offers, the choice current.
pub(super) async fn set_mode(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    persona_id: &str,
    mode_id: &str,
) -> Result<SessionInfo, String> {
    living(log, persona_id)?;
    if mode_id.trim().is_empty() {
        return Err("A mode needs an id.".to_string());
    }
    let offered = room.info(persona_id);
    let resting = offered.modes.is_empty();
    let backend_id = living(log, persona_id)?.backend_id;
    // Grok Build's Always approve, where its settings bar it, is refused
    // before anything is kept.
    if mode_id == crate::driver::acp::modes::RUN_EVERYTHING
        && backend_id == crate::driver::acp::grok_build::GROK_BUILD
        && crate::driver::acp::grok_settings::barred_here(log.root()).is_some()
    {
        return Err(ALWAYS_APPROVE_BARRED.to_string());
    }
    // A mode the agent is launched in (Grok Build's Always approve): a live
    // teammate moving into it or out of it starts its session again, in it,
    // and so does one started in it picking any other mode, whatever its
    // session reports meanwhile, so the process never keeps the flag while
    // the picker shows another mode.
    let relaunch = !resting
        && crate::driver::acp::modes::relaunch_for(
            &backend_id,
            room.launched_mode(persona_id).as_deref(),
            offered.current_mode_id.as_deref(),
            mode_id,
        );
    if relaunch {
        if !offered.modes.iter().any(|mode| mode.id == mode_id) {
            return Err(format!("{mode_id} is not a mode this teammate offers."));
        }
        {
            let gate = room.policy_update_lock();
            let _held = gate.lock().await;
            update_persona(log, room, persona_id, &json!({ "modeId": mode_id }))?;
            crate::session::switch::mode_chosen(log.root(), persona_id, &backend_id, mode_id);
        }
        room.reattach(persona_id).await?;
        return Ok(room.info(persona_id));
    }
    let info = if resting {
        offered
    } else {
        if !offered.modes.iter().any(|mode| mode.id == mode_id) {
            return Err(format!("{mode_id} is not a mode this teammate offers."));
        }
        room.set_mode(persona_id, mode_id).await?
    };
    let gate = room.policy_update_lock();
    let _held = gate.lock().await;
    if living(log, persona_id)?.mode_id.as_deref() != Some(mode_id) {
        update_persona(log, room, persona_id, &json!({ "modeId": mode_id }))?;
    }
    // The person's own pick, kept apart from the record's mode, which other
    // writers set too: only this one is put back when a switch goes back.
    crate::session::switch::mode_chosen(log.root(), persona_id, &backend_id, mode_id);
    if resting {
        return Ok(crate::wire::roster::offered_info(log, room, persona_id));
    }
    Ok(info)
}

/// `persona.update` and `mobile.persona_update` both land here, under the
/// policy gate, restarting a live session when the patch asks for it. The
/// answer is the change saved: what it took away is already revoked and the
/// record is written, and the restart goes on after it (see
/// [`apply_persona_update_locked`]).
pub(super) async fn apply_persona_update(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    id: &str,
    patch: &Value,
) -> Result<Value, String> {
    // A mode is the picker's alone (`session.set_mode`): it is checked
    // against what the agent offers and its settings, starts the agent again
    // for a launch mode, and is marked as the person's own pick. A patch
    // would skip all of that.
    if patch.get("modeId").is_some() {
        return Err(USE_MODE_PICKER.to_string());
    }
    let held = room.policy_update_lock().lock_owned().await;
    if let Some(next) = patch.get("computer")
        && (next.get("workload").is_some()
            || living(log, id)?
                .computer
                .is_some_and(|c| c.workload.is_some()))
    {
        return Err(
            "Choose where this computer runs in the teammate’s settings, under Computer.".into(),
        );
    }
    apply_persona_update_locked(log, room, id, patch, held).await
}

/// The caller hands over its held `policy_update_lock` guard. The read, merge
/// and write run under it (the invalidate and the durable append), and then
/// it is dropped before the computer's stop, the reattach or the computer
/// rebuild, which take the teammate's container lock and its start gate. The
/// one lock order is `start_gate -> policy_update_lock`, so those effects run
/// with the policy lock let go: a chapter close takes the two in that order
/// and would deadlock against this otherwise.
///
/// The answer does not wait for the restart. By the time the guard drops,
/// the old session's handles, its threads and its peers' grants are revoked
/// (`update_persona` invalidates before it appends) and the record is
/// durable. A change that took something from the teammate's computer
/// ([`computer_taken`]) then stops its container before it is answered
/// ([`RoomHandle::computer_taken_away`]), so what the change took away is no
/// longer in a running container when the person is told it is saved. The
/// ordering against everything that could bring the container back up:
///
/// - The stop is queued on the container's lock after the append, and every
///   start reads the record under that lock (`Computer::ensure_current`). A
///   start, a job, a thread or a cookie import that read the teammate before
///   the change either got the lock first, and what it brought up is stopped
///   here after it, or gets it after, and reads the record this change wrote.
/// - The restart is placed only once the stop is queued, so its own start
///   comes after the stop and makes the computer from the new record (or
///   none, turned off). `Room::reattach_open` also takes the policy lock,
///   which waits out an append still being written.
/// - A turn in flight was revoked by the invalidate before the append; the
///   computer's gate refuses its lease, and nothing on the gate starts a
///   container.
///
/// The stop waits a short while at most (`Room::computer_taken_away`); one
/// still going then keeps its place and goes on, and the change is answered
/// as saved. One that failed is the answer's error and is said on the
/// conversation, and so is any later failure; while it stays failed, a
/// change to the teammate's computer, folders or secrets answers that error. Bringing the teammate back up — a computer turned on is made
/// and started in it, a harness answers its handshake — is the room's own
/// work after the answer ([`RoomHandle::reattach_soon`]), told on the
/// teammate's session as any start is, a failure included. A phone gives up
/// on an answer after twenty seconds, and a computer coming up takes longer
/// than that.
pub(super) async fn apply_persona_update_locked(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    id: &str,
    patch: &Value,
    held: tokio::sync::OwnedMutexGuard<()>,
) -> Result<Value, String> {
    let Updated {
        record,
        reattaches,
        taken,
    } = update_persona(log, room, id, patch)?;
    drop(held);
    let touches_computer = ["computer", "folders", "secrets", "secretGrants"]
        .iter()
        .any(|key| patch.get(key).is_some());
    let stopped = match taken {
        Some(taken) => room.computer_taken_away(id, taken == Taken::Remove).await,
        None => Ok(()),
    }
    // A stop an earlier change asked for that failed, and that nothing has
    // done since, is still this change's to say: a second "off" that finds
    // nothing new to take must not answer as though the container were down.
    .and_then(|()| {
        if touches_computer {
            room.computer_still_up(id)
        } else {
            Ok(())
        }
    });
    if reattaches {
        room.reattach_soon(id).await?;
    } else if patch.get("computer").is_some()
        || patch.get("secrets").is_some()
        || patch.get("secretGrants").is_some()
    {
        room.computer_settings_changed(id).await;
    }
    stopped?;
    Ok(record)
}

/// What a saved change of a teammate leaves to do after its write.
pub(super) struct Updated {
    /// The record as written, and what the person is told of it
    /// ([`crate::contract::PersonaSaved`]).
    pub(super) record: Value,
    /// A live session restarts for it ([`persona_update_reattaches`]).
    pub(super) reattaches: bool,
    /// It took something from the teammate's computer ([`computer_taken`]).
    pub(super) taken: Option<Taken>,
}

/// What a change does to the teammate's container, if it took something
/// from a computer that was on: the computer turned off; a granted folder
/// or a declared mount taken away or made read-only; the workspace moved; a
/// secret granted to the computer ungranted, kept off it or made protected
/// after being readable; or the teammate coming to run as the person, which
/// holds back the protected keys it was handed. What a change only adds
/// needs nothing: the next start or handing over brings it.
///
/// A folder is recorded by the container, and the next start makes a
/// container recorded with others again, so a stop is enough. The workspace
/// and the declared mounts are recorded nowhere, so the container is
/// removed: on Docker and Podman its named volumes (home, store, scratch)
/// stay, and Apple `container` keeps nothing but its rw layer, the same as
/// a folder change's remake. Secrets are held in the container's memory and
/// in the environment of the jobs it started, and a stop ends both; the
/// next start hands it the set granted then.
pub(crate) fn computer_taken(previous: &Persona, updated: &Persona) -> Option<Taken> {
    let on = |persona: &Persona| {
        persona
            .computer
            .as_ref()
            .is_some_and(|computer| computer.enabled)
    };
    if !on(previous) {
        return None;
    }
    if !on(updated) {
        return Some(Taken::Stop);
    }
    let mounts = |persona: &Persona| {
        persona
            .computer
            .as_ref()
            .and_then(|computer| computer.mounts.clone())
            .unwrap_or_default()
    };
    let (had, has) = (mounts(previous), mounts(updated));
    let mount_taken = had.iter().any(|old| {
        !has.iter().any(|new| {
            new.host.trim() == old.host.trim()
                && new.path.trim() == old.path.trim()
                && (old.readonly || !new.readonly)
        })
    });
    if previous.cwd != updated.cwd || mount_taken {
        return Some(Taken::Remove);
    }
    let folder_taken = previous.folders.iter().flatten().any(|old| {
        !updated
            .folders
            .iter()
            .flatten()
            .any(|new| new.path == old.path && (new.writable || !old.writable))
    });
    let on_computer = |persona: &Persona| -> Vec<crate::contract::SecretGrant> {
        persona
            .grants()
            .into_iter()
            .filter(|grant| grant.reaches(crate::contract::GrantPlace::Computer))
            .collect()
    };
    let (handed, handing) = (on_computer(previous), on_computer(updated));
    let secret_taken = handed.iter().any(|old| {
        !handing
            .iter()
            .any(|new| new.name == old.name && (new.readable || !old.readable))
    });
    let held_back = !crate::session::grants::runs_as_the_person(previous)
        && crate::session::grants::runs_as_the_person(updated)
        && handed.iter().any(|grant| !grant.readable);
    (folder_taken || secret_taken || held_back).then_some(Taken::Stop)
}

/// The patch over the record, and the whole record written again: a stream
/// folds by id, so a line carrying only what changed would leave the fold
/// holding only what changed.
pub(super) fn update_persona(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    id: &str,
    patch: &Value,
) -> Result<Updated, String> {
    let previous = living(log, id)?;
    if patch.get("avatar").is_some_and(|avatar| !avatar.is_null()) {
        return Err("A picture can only be cleared here, with `avatar: null`.".into());
    }
    if let Some(bubble) = patch.get("bubble").filter(|bubble| !bubble.is_null())
        && !bubble
            .as_str()
            .is_some_and(|name| name == "grey" || hotline_contract::BUBBLES.contains(&name))
    {
        return Err(format!(
            "A bubble is its face's own (null), grey or one of {}.",
            hotline_contract::BUBBLES.join(", ")
        ));
    }
    let mut changes = patch
        .as_object()
        .ok_or("A patch is an object of fields to change.")?
        .clone();
    // Who may hand a teammate work unasked is the person's answer on a
    // card, taken back with `collaboration.revoke`, never a list a client
    // writes.
    if changes.contains_key("allowedSenders") {
        return Err("Who may hand a teammate work is no longer set here: the person allows it on its card, and revokes it under Permissions › Collaboration.".into());
    }
    // Which directory the workspace is, is the desk's to read when the
    // person sets it, never a client's to say; and what a face is seeded
    // from is the draft's, checked once when the teammate is made.
    changes.remove("cwdIdentity");
    changes.remove("faceSeed");
    // A client from before secrets were the teammate's own ticks them on
    // the computer; that tick is the teammate's grant.
    if let Some(names) = changes
        .get_mut("computer")
        .and_then(Value::as_object_mut)
        .and_then(|computer| computer.remove("secrets"))
    {
        changes.entry("secrets").or_insert(names);
    }
    let mut record = json!(previous);
    let fields = record
        .as_object_mut()
        .expect("a teammate serializes as an object");
    for (key, value) in &changes {
        fields.insert(key.clone(), value.clone());
    }
    fields.insert("id".into(), Value::from(id));
    fields.insert("updatedAt".into(), Value::from(now()));

    let mut updated: Persona = serde_json::from_value(record)
        .map_err(|error| format!("That patch does not leave a teammate behind: {error}."))?;
    if updated
        .computer
        .as_ref()
        .is_some_and(|c| c.workload.is_some() && c.enabled)
        && ((updated.folders != previous.folders
            && updated.folders.as_ref().is_some_and(|v| !v.is_empty()))
            || (updated.secret_grants != previous.secret_grants
                && updated
                    .secret_grants
                    .as_ref()
                    .is_some_and(|v| !v.is_empty()))
            || (updated.secrets != previous.secrets
                && updated.secrets.as_ref().is_some_and(|v| !v.is_empty())))
    {
        return Err("Turn off the Space computer before sharing folders or credentials.".into());
    }
    if patch.get("cwd").is_some() {
        (updated.cwd, updated.cwd_identity) = kept_cwd(std::mem::take(&mut updated.cwd))?;
    }
    // Grants and the names they cover are written together: a client
    // that sends grants has the names follow; one from before grants had
    // options sends names, and each new one gets today's grant.
    if changes.contains_key("secretGrants") || changes.contains_key("secrets") {
        let stored = room.secrets_list().unwrap_or_default();
        if changes.contains_key("secretGrants") {
            let grants = updated.secret_grants.take().unwrap_or_default();
            crate::session::grants::apply(&mut updated, grants, &stored)?;
        } else {
            updated.secret_grants = crate::session::grants::settled(&updated, &stored);
        }
    }
    // Checked here, before anything is revoked or written, so a refused
    // folder leaves the teammate exactly as it was.
    if patch.get("folders").is_some() {
        updated.folders = checked_folders(updated.folders.take(), &updated.cwd, log.root())?;
    }
    // What the computer had taken away restarts a live session too, so its
    // handles end before the write, the same as for a folder taken away, and
    // the restart is handed the computer made from the new record.
    let taken = computer_taken(&previous, &updated);
    let reattaches = persona_update_reattaches(patch, &previous, &updated) || taken.is_some();
    if reattaches {
        room.invalidate(id)?;
    }
    // Reaching more on the footing the person said Always on keeps that
    // consent, and the person, making this change, is told who hands the
    // teammate work unasked (`session/consent.rs`). A new agent or Whole
    // machine is a new footing, which suspends it until it asks once.
    let told = consent::told(
        &log.load(&StreamId::Room),
        &previous,
        &updated,
        &super::settings::server_ids(log),
    );
    room::append_persona(log, &updated)?;
    if updated.avatar.is_none() {
        crate::session::avatar::remove_except(log.root(), id, None);
    }
    Ok(Updated {
        record: json!(crate::contract::PersonaSaved {
            persona: updated,
            allowed_senders: crate::contract::NoSenders,
            told,
        }),
        reattaches,
        taken,
    })
}

/// Whether this update restarts a live session. The computer's own
/// settings do not, short of turning it on or off: its limits, mounts and
/// image take effect when the container is next made, and the teammate's
/// secrets are handed to it where it runs. A turn in flight is not cut short
/// for them, unless they take something from the computer
/// ([`computer_taken`], which `update_persona` adds to this).
fn persona_update_reattaches(patch: &Value, previous: &Persona, updated: &Persona) -> bool {
    let enabled = |persona: &Persona| {
        persona
            .computer
            .as_ref()
            .is_some_and(|computer| computer.enabled)
    };
    let mut rest = patch.clone();
    if let Some(fields) = rest.as_object_mut() {
        fields.remove("computer");
    }
    persona_patch_reattaches(&rest) || enabled(previous) != enabled(updated)
}

/// A patch of these fields rebuilds the driver, so a live session has to
/// restart for the new tools to take effect. `name`, `team`, `avatar`,
/// `modelId`, `modeId` and `effortId` do not: model, mode and effort already
/// switch live. `folders` does because every handle holds the folders it was
/// opened with: the restart revokes those handles, and the computer is made
/// again with the new set when the session starts it.
fn persona_patch_reattaches(patch: &Value) -> bool {
    const KEYS: [&str; 10] = [
        "cwd",
        "reach",
        "folders",
        "goal",
        "mcpPolicy",
        "skillPolicy",
        "computer",
        "backendId",
        "harnessOverride",
        "backgroundWork",
    ];
    patch
        .as_object()
        .is_some_and(|fields| KEYS.iter().any(|key| fields.contains_key(*key)))
}

/// The most extra folders one teammate has. A list longer than this is not
/// a few repositories beside the work; it is a wish for whole-machine reach.
const MAX_FOLDERS: usize = 16;

/// A teammate's extra folders, each checked and spelled as the directory it
/// is, or the first reason one cannot be granted. Empty is none. A folder is
/// refused when it is not an absolute path to an existing directory, when it
/// is `/`, the home directory or holds it, Hotline's data directory or holds
/// it or is inside it — another teammate's workspace there included, whose
/// `.hotline-home` is that teammate's own — or when it is this teammate's
/// workspace or inside it. Two folders may not nest; the
/// same folder named twice is one grant, which may be changed if either said
/// so.
fn checked_folders(
    grants: Option<Vec<FolderGrant>>,
    cwd: &str,
    data: &Path,
) -> Result<Option<Vec<FolderGrant>>, String> {
    let Some(grants) = grants.filter(|grants| !grants.is_empty()) else {
        return Ok(None);
    };
    let resolved = |path: &Path| dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| resolved(Path::new(&home)));
    let data = resolved(data);
    // A teammate's workspace is made when its session first starts, so a
    // new one may not be on disk yet; its spelling is then what it will be.
    let workspace = resolved(Path::new(&expand_home(cwd)));
    let mut checked: Vec<FolderGrant> = Vec::new();
    for grant in grants {
        let asked = grant.path.trim();
        let expanded = PathBuf::from(expand_home(asked));
        if !expanded.is_absolute() {
            return Err(format!("{asked} is not an absolute path to a folder."));
        }
        let path = dunce::canonicalize(&expanded)
            .ok()
            .filter(|path| path.is_dir())
            .ok_or_else(|| format!("{asked} is not a folder on this machine."))?;
        let Some(spelled) = path.to_str().map(str::to_string) else {
            return Err(format!("{asked} is not a path Hotline can spell."));
        };
        if path.parent().is_none() {
            return Err(format!(
                "{asked} is the whole disk; Whole machine is the switch for that."
            ));
        }
        if home.as_ref().is_some_and(|home| home.starts_with(&path)) {
            return Err(format!(
                "{asked} is the home folder or holds it; choose a folder inside it."
            ));
        }
        if data.starts_with(&path) {
            return Err(format!(
                "{asked} holds Hotline's own data; choose a folder that does not."
            ));
        }
        if path.starts_with(&data) {
            return Err(format!(
                "{asked} is inside Hotline's own data, where each teammate's workspace is its own; choose a folder outside it."
            ));
        }
        if path.starts_with(&workspace) {
            return Err(format!(
                "{asked} is this teammate's own workspace or inside it, which it already has."
            ));
        }
        if let Some(same) = checked.iter_mut().find(|folder| folder.path == spelled) {
            same.writable |= grant.writable;
            continue;
        }
        if let Some(other) = checked.iter().find(|folder| {
            let other = Path::new(&folder.path);
            other.starts_with(&path) || path.starts_with(other)
        }) {
            return Err(format!(
                "{asked} and {} overlap; grant one of them.",
                other.path
            ));
        }
        checked.push(FolderGrant {
            identity: crate::tools::path_identity(&path),
            path: spelled,
            writable: grant.writable,
        });
    }
    if checked.len() > MAX_FOLDERS {
        return Err(format!(
            "A teammate can have up to {MAX_FOLDERS} extra folders."
        ));
    }
    Ok(Some(checked))
}

/// A working directory as it is kept, with which directory it is now
/// (`cwdIdentity`), read when the person chooses it: as given, unless the
/// folder it names is itself a link, which is resolved now. Under workspace
/// reach every holder of the workspace later refuses a root that is a link
/// or another directory than this one (H-64). Folders above it are left as
/// spelled, links or not (`/tmp`, a linked projects folder); a folder not
/// made yet is kept as given with no identity, and its first start adopts
/// the one it makes.
fn kept_cwd(cwd: String) -> Result<(String, Option<String>), String> {
    let linked = std::fs::symlink_metadata(&cwd).is_ok_and(|found| found.file_type().is_symlink());
    let cwd = if linked {
        let resolved = dunce::canonicalize(&cwd)
            .ok()
            .filter(|path| path.is_dir())
            .ok_or_else(|| format!("{cwd} is a link to no folder; choose the folder itself."))?;
        resolved
            .to_str()
            .map(str::to_string)
            .ok_or_else(|| format!("{cwd} leads to a path Hotline can't spell."))?
    } else {
        cwd
    };
    let identity = crate::tools::path_identity(Path::new(&cwd));
    Ok((cwd, identity))
}

/// `~` and `~/…` as the home directory, as a person types a folder.
fn expand_home(path: &str) -> String {
    if (path == "~" || path.starts_with("~/"))
        && let Some(home) = std::env::var_os("HOME")
    {
        return format!("{}{}", home.to_string_lossy(), &path[1..]);
    }
    path.to_string()
}

/// The tombstone is the same kind and id again, so the fold finds it instead
/// of the teammate and a mirror has a line to ship rather than an absence to
/// notice. Answers whether the teammate had its computer on, whose
/// container the caller removes once the policy lock is let go.
pub(super) fn delete_persona(
    log: &Log,
    room: &Arc<dyn RoomHandle>,
    id: &str,
) -> Result<bool, String> {
    // An archived teammate is removed from where it is, with no restore
    // first: the record it kept is the one that says what to clean up.
    let had_computer = kept_teammate(log, id)?
        .computer
        .is_some_and(|computer| computer.enabled);
    room.invalidate(id)?;
    append(
        log,
        &json!({ "kind": "persona", "id": id, "deleted": true }),
    )?;
    // The roster already ignores a pin or a place of a teammate who is
    // gone; settling the stored lists keeps them honest and frees the slot.
    for (setting, settled) in [
        ("pinnedTeammates", room::pinned_teammates(log)),
        (room::TEAM_ORDER, room::team_order(log)),
    ] {
        let stored = room::settings(log).remove(setting);
        if stored.unwrap_or_else(|| json!([])) != json!(settled) {
            write_ids(log, setting, &settled)?;
        }
    }
    // A lead who has gone is no lead, and the one teammate left, if one is,
    // leads.
    room::settle_lead(log)?;
    crate::session::ledger::forget(id);
    room.forget(id);
    Ok(had_computer)
}

/// Pins `id` at `slot`, or unpins it. The list is the setting's whole value,
/// so the answer is the list as it now stands.
pub(super) fn pin_persona(log: &Log, id: &str, slot: Option<u8>) -> Result<Value, String> {
    living(log, id)?;
    let mut pins = room::pinned_teammates(log);
    let was_pinned = pins.iter().any(|pin| pin == id);
    pins.retain(|pin| pin != id);
    if let Some(slot) = slot {
        if !was_pinned && pins.len() >= room::MAX_PINS {
            return Err(room::too_many_pins());
        }
        pins.insert(usize::from(slot).min(pins.len()), id.to_string());
    }
    write_ids(log, "pinnedTeammates", &pins)?;
    Ok(json!(pins))
}

/// Puts the desk's teammates in the order `ids` names. The list is the
/// setting's whole value, settled against who is on the team, so a window
/// that had not yet heard of a removal still arranges the rest; the answer
/// is the order as it now stands.
pub(super) fn arrange_personas(log: &Log, ids: &[String]) -> Result<Value, String> {
    let order = room::settled_order(Some(&json!(ids)), &room::roster(log));
    write_ids(log, room::TEAM_ORDER, &order)?;
    Ok(json!(order))
}

/// Makes `id` the desk's lead, which moves the role from whoever had it,
/// or clears the lead when no teammate is named. The answer is the lead as
/// it now stands.
pub(super) fn lead_persona(log: &Log, id: Option<&str>) -> Result<Value, String> {
    if let Some(id) = id {
        living(log, id)?;
        room::write_lead(log, Some(id))?;
        return Ok(json!(id));
    }
    // `settle_lead` would make the one teammate lead again at the next
    // start, so a cleared lead there would not stay cleared.
    if room::roster(log).len() == 1 {
        return Err("A desk with one teammate has it as its lead.".to_string());
    }
    room::write_lead(log, None)?;
    Ok(Value::Null)
}

/// A setting that is a list of teammate ids; an empty list is no setting.
fn write_ids(log: &Log, setting: &str, ids: &[String]) -> Result<(), String> {
    let event = if ids.is_empty() {
        json!({ "kind": "setting", "id": setting, "deleted": true })
    } else {
        json!({ "kind": "setting", "id": setting, "value": ids })
    };
    append(log, &event)
}

/// A teammate on the team. An archived one is refused by name, since the
/// person can restore it.
pub(in crate::wire) fn living(log: &Log, id: &str) -> Result<Persona, String> {
    let found = kept_teammate(log, id)?;
    if found.archived_at.is_some() {
        return Err(room::archived_words(&found.name));
    }
    Ok(found)
}

/// A teammate the room keeps a record of, on the team or archived.
pub(in crate::wire) fn kept_teammate(log: &Log, id: &str) -> Result<Persona, String> {
    room::roster(log)
        .into_iter()
        .chain(room::archived(log))
        .find(|persona| persona.id == id)
        .ok_or_else(|| format!("There is no teammate {id}."))
}
