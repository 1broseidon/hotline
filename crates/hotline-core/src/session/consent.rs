//! Which teammate has more access than another, and the person's standing
//! consent, Always, to one handing another with more of it work.
//!
//! A teammate's access is the level its settings give it: its own folders,
//! or the whole machine (Hotline Agent's Whole machine switch, `reach`). A
//! teammate that runs on another agent sets its own access, which Hotline
//! cannot see. A request up in access asks the person, and so does one to a
//! teammate on another agent, unless the sender has the whole machine, which
//! nothing is above ([`asks_the_person`]); between equals, or down, the
//! receiver can do nothing the sender could not, so nothing asks.
//!
//! An Always is one record, the `collaboration_informed` room event for the
//! direction (`collaboration:<from>:<to>`), with the receiver's footings the
//! person said yes on ([`footing`]: the agent it runs on, and for Hotline
//! Agent whether Whole machine is on). It is in force while the receiver
//! stands on one of them ([`in_force`]), for a question and for work alike.
//! A receiver that moves elsewhere suspends it; moving back restores it,
//! silently; a new footing asks once, and the person's Always on that card
//! adds it ([`grant`]). Growing access on the same footing (a workspace, a
//! folder, a computer, a login, a tool server) keeps it, and the person,
//! who is making that change, is told who hands the teammate work unasked
//! ([`told`]). Only the person takes an Always away: Revoke ([`revoke`]),
//! deleting either teammate ([`forget`]), or unlinking the sender's desk.
//!
//! A record is rewritten from the line found, so a field a newer build
//! added stays. Records from before footings are settled once as the room
//! opens ([`upgrade`]).

use crate::contract::{AccessGrowth, AlwaysGrant, AlwaysTold, Persona, PolicyMode, Reach};
use crate::log::{Log, StreamId};
use serde_json::{Value, json};
use std::collections::HashSet;

const INFORMED: &str = "collaboration_informed";

/// Hotline Agent with Whole machine on, as a footing.
const HOTLINE_MACHINE: &str = "hotline+machine";

fn informed_id(caller: &str, target: &str) -> String {
    format!("collaboration:{caller}:{target}")
}

/// Where a receiver stands, which an Always is given for: the agent it runs
/// on, and for Hotline Agent whether Whole machine is on. Read through
/// [`whole_machine`], never the raw `reach`: a teammate on another agent may
/// carry a `reach: machine`, left from before it moved or set by "Whole
/// machine on other desks", which reaches only other desks and changes
/// nothing about where it stands here.
pub(crate) fn footing(persona: &Persona) -> String {
    if persona.backend_id != crate::driver::HOTLINE_BACKEND_ID {
        persona.backend_id.clone()
    } else if whole_machine(persona) {
        HOTLINE_MACHINE.to_string()
    } else {
        crate::driver::HOTLINE_BACKEND_ID.to_string()
    }
}

/// The direction's record as the room stream folds it: the latest line under
/// its id, so a tombstone counts the moment it is written.
fn record<'a>(room: &'a [Value], caller: &str, target: &str) -> Option<&'a Value> {
    let id = informed_id(caller, target);
    room.iter()
        .find(|event| event["kind"] == INFORMED && event["id"] == id.as_str())
}

fn live(event: &Value) -> bool {
    event["deleted"] != true
}

/// The footings a record covers. One from before footings covers none.
fn footings(event: &Value) -> Vec<&str> {
    event["footings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// Whether the person's Always lets `caller` hand `target` work, a question
/// or a job alike, with `target` standing on `footing` now. `room` is the
/// room stream's fold.
pub(crate) fn in_force(room: &[Value], caller: &str, target: &str, footing: &str) -> bool {
    record(room, caller, target)
        .is_some_and(|event| live(event) && footings(event).contains(&footing))
}

/// Records the person's Always on the card for one direction, on the
/// footing the card showed: added to those the record covers, or a new
/// record when there is none or it was taken away, which starts from that
/// footing alone. The caller holds the policy lock.
pub(crate) fn grant(log: &Log, caller: &str, target: &str, footing: &str) -> Result<(), String> {
    let room = log.load(&StreamId::Room);
    let mut event = match record(&room, caller, target) {
        Some(found) if live(found) => found.clone(),
        Some(found) => {
            let mut fresh = found.clone();
            if let Some(fields) = fresh.as_object_mut() {
                for gone in ["deleted", "widened", "footings"] {
                    fields.remove(gone);
                }
            }
            fresh
        }
        None => json!({"kind": INFORMED, "id": informed_id(caller, target),
            "from": caller, "to": target}),
    };
    let mut covered: Vec<Value> = event["footings"].as_array().cloned().unwrap_or_default();
    if covered.iter().any(|one| one == footing) {
        return Ok(());
    }
    covered.push(json!(footing));
    event["footings"] = Value::Array(covered);
    append(log, &event)
}

/// The record taken away, on every footing it covered, written from the
/// line found. False when there was nothing live to take.
fn tombstone(log: &Log, event: &Value) -> Result<bool, String> {
    if !live(event) {
        return Ok(false);
    }
    let mut gone = event.clone();
    if let Some(fields) = gone.as_object_mut() {
        fields.remove("footings");
    }
    gone["deleted"] = json!(true);
    append(log, &gone).map(|()| true)
}

fn append(log: &Log, event: &Value) -> Result<(), String> {
    log.append(&StreamId::Room, event)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// Whether the direction has a live Always, in force where the receiver
/// stands or suspended: what a Revoke would take away.
pub(crate) fn standing(room: &[Value], caller: &str, target: &str) -> bool {
    record(room, caller, target).is_some_and(live)
}

/// The person's Revoke of one direction. The caller holds the policy lock.
pub(crate) fn revoke(log: &Log, caller: &str, target: &str) -> Result<bool, String> {
    match record(&log.load(&StreamId::Room), caller, target) {
        Some(found) => tombstone(log, found),
        None => Ok(false),
    }
}

/// Every live record naming a teammate of an unlinked desk, either way,
/// from the room stream read strictly: one that cannot be read whole is an
/// error before anything is written, so the link's end is not taken as done
/// over a record it never saw. The first grant that cannot be ended is an
/// error too; the caller keeps what it would have removed after.
pub(crate) fn forget_where(log: &Log, gone: impl Fn(&str) -> bool) -> Result<(), String> {
    let room = log
        .try_load_strict(&StreamId::Room)
        .map_err(|error| error.to_string())?;
    forget_in(log, &room, gone)
}

fn forget_in(log: &Log, room: &[Value], gone: impl Fn(&str) -> bool) -> Result<(), String> {
    for event in room {
        let names = [&event["from"], &event["to"]]
            .iter()
            .any(|id| id.as_str().is_some_and(&gone));
        if event["kind"] == INFORMED && names {
            tombstone(log, event)?;
        }
    }
    Ok(())
}

/// A deleted teammate's Always records, in both directions: they name
/// nobody any more. Best effort over what the room stream reads, as it
/// always was; ending a link uses [`forget_where`] instead.
pub(crate) fn forget(log: &Log, persona: &str) {
    if let Err(error) = forget_in(log, &log.load(&StreamId::Room), |id| id == persona) {
        eprintln!("forget informed collaboration: {error}");
    }
}

/// Each sender's Always for `target`, in the room stream's order, and
/// whether it is in force where `target` stands now: what its settings
/// list.
pub(crate) fn always_for(room: &[Value], target: &Persona) -> Vec<AlwaysGrant> {
    let now = footing(target);
    room.iter()
        .filter(|event| event["kind"] == INFORMED && event["to"] == target.id.as_str())
        .filter(|event| live(event))
        .filter_map(|event| {
            let covered = footings(event);
            let grant = AlwaysGrant {
                from: event["from"].as_str()?.to_string(),
                in_force: covered.contains(&now.as_str()),
                footings: covered.into_iter().map(str::to_string).collect(),
            };
            (!grant.footings.is_empty()).then_some(grant)
        })
        .collect()
}

/// The senders whose Always for `target` is in force now.
pub(crate) fn senders_in_force(room: &[Value], target: &Persona) -> Vec<String> {
    always_for(room, target)
        .into_iter()
        .filter(|grant| grant.in_force)
        .map(|grant| grant.from)
        .collect()
}

/// The footings the person said Always on for this direction when none of
/// them is where `target` stands now: what the card that asks again says
/// it was allowed for.
pub(crate) fn allowed_elsewhere(room: &[Value], caller: &str, target: &Persona) -> Vec<String> {
    let now = footing(target);
    record(room, caller, &target.id)
        .filter(|event| live(event))
        .map(footings)
        .filter(|covered| !covered.contains(&now.as_str()))
        .map(|covered| covered.into_iter().map(str::to_string).collect())
        .unwrap_or_default()
}

/// What the person is told of a change to a teammate's settings that grew
/// what it reaches on the footing it stands on: the senders who hand it
/// work unasked, that work reaching what was added too. Nothing when no
/// Always is in force, or nothing grew.
pub(crate) fn told(
    room: &[Value],
    previous: &Persona,
    updated: &Persona,
    servers: &[String],
) -> Option<AlwaysTold> {
    let grew = widened(previous, updated, servers)?;
    let senders = senders_in_force(room, updated);
    (!senders.is_empty()).then_some(AlwaysTold { senders, grew })
}

/// Whether `caller` asking `target` to work needs the person's card: when
/// `target` has more access, the whole machine being more than its own
/// folders, or runs on another agent, whose access Hotline cannot see; and
/// never when `caller` has the whole machine, which nothing is above. A
/// caller on another agent is not known to have it, so it is asked about.
pub(crate) fn asks_the_person(caller: &Persona, target: &Persona) -> bool {
    !whole_machine(caller) && (whole_machine(target) || another_agent(target))
}

/// Whether a teammate of this desk runs on another agent (an ACP harness),
/// which sets its own access ("Your harness manages the permissions of its
/// own tools"). A teammate on a linked desk is that desk's to ask about.
pub(crate) fn another_agent(persona: &Persona) -> bool {
    persona.node.is_none() && persona.backend_id != crate::driver::HOTLINE_BACKEND_ID
}

/// Whether a teammate has the whole machine: Hotline Agent with Whole
/// machine on. Another agent's callbacks stay in its workspace whatever its
/// record says (`driver/acp/session.rs`), as its settings show no such switch.
fn whole_machine(persona: &Persona) -> bool {
    persona.backend_id == crate::driver::HOTLINE_BACKEND_ID
        && persona.reach.unwrap_or_default() == Reach::Machine
}

/// A teammate's access in the words the person knows it by from its
/// settings, for the card that asks before one with more of it does work:
/// the whole machine (the Whole machine switch), else its own folders (its
/// Folders). A card up in access names the whole machine; only a caller on
/// a linked desk, always asked about, can meet the other. A teammate on
/// another agent has its own card's words (`peers::collaboration_title`).
pub(crate) fn access_words(target: &Persona) -> &'static str {
    if !whole_machine(target) {
        "its own folders"
    } else if cfg!(target_os = "macos") {
        "your whole Mac"
    } else {
        "the whole machine"
    }
}

/// Why the card asks again when the person said Always on other footings
/// than the one `target` stands on now: where it was allowed, and where
/// the receiver is now, as its settings name them.
pub(crate) fn asked_again_words(
    root: &std::path::Path,
    target: &Persona,
    allowed: &[String],
) -> String {
    let name = &target.name;
    let now = footing(target);
    let hotline = |one: &str| one == crate::driver::HOTLINE_BACKEND_ID || one == HOTLINE_MACHINE;
    if hotline(&now) && allowed.iter().all(|one| hotline(one)) {
        let (was, is) = if now == HOTLINE_MACHINE {
            ("off", "on")
        } else {
            ("on", "off")
        };
        return format!(
            "You allowed this while {name} had Whole machine {was}. It has it {is} now."
        );
    }
    let agent = |one: &str| {
        if hotline(one) {
            "Hotline Agent".to_string()
        } else {
            crate::driver::acp::registry::name_of(root, one).unwrap_or_else(|| one.to_string())
        }
    };
    let mut was: Vec<String> = Vec::new();
    for one in allowed {
        let named = agent(one);
        if !was.contains(&named) {
            was.push(named);
        }
    }
    format!(
        "You allowed this while {name} ran on {}. It runs on {} now.",
        was.join(" or "),
        agent(&now)
    )
}

/// The servers a policy grants out of those the desk has.
fn granted<'a>(persona: &'a Persona, servers: &'a [String]) -> HashSet<&'a str> {
    match persona.mcp_policy.mode {
        PolicyMode::All => servers.iter().map(String::as_str).collect(),
        PolicyMode::Some => persona
            .mcp_policy
            .server_ids
            .iter()
            .map(String::as_str)
            .collect(),
        PolicyMode::None => HashSet::new(),
    }
}

/// Whether `updated` reaches more than `previous` did on the footing it
/// stands on, and how: what the person is told of an Always in force
/// ([`told`]). `servers` are the desk's MCP servers. Only what lets the
/// teammate touch more counts; a
/// narrowing, its goal or its model do not, and a move to another agent or
/// Whole machine is a new footing, which suspends an Always rather than
/// growing it.
pub(crate) fn widened(
    previous: &Persona,
    updated: &Persona,
    servers: &[String],
) -> Option<AccessGrowth> {
    if updated.cwd != previous.cwd {
        return Some(AccessGrowth::Workspace);
    }
    if folder_grown(previous, updated) {
        return Some(AccessGrowth::Folder);
    }
    let on = |persona: &Persona| persona.computer.clone().filter(|computer| computer.enabled);
    match (on(previous), on(updated)) {
        (None, Some(_)) => return Some(AccessGrowth::Computer),
        (Some(was), Some(now)) => {
            let mounts = was.mounts.unwrap_or_default();
            let mount_grown = now.mounts.iter().flatten().any(|mount| {
                !mounts.iter().any(|old| {
                    old.host == mount.host
                        && old.path == mount.path
                        && (!old.readonly || mount.readonly)
                })
            });
            if mount_grown {
                return Some(AccessGrowth::Folder);
            }
        }
        _ => {}
    }
    let secrets = previous.secrets.clone().unwrap_or_default();
    if updated
        .secrets
        .iter()
        .flatten()
        .any(|name| !secrets.contains(name))
    {
        return Some(AccessGrowth::Secret);
    }
    let had = granted(previous, servers);
    if !granted(updated, servers).is_subset(&had) {
        return Some(AccessGrowth::McpServer);
    }
    None
}

/// A folder the teammate did not have, or may now change and could not.
fn folder_grown(previous: &Persona, updated: &Persona) -> bool {
    let had = previous.folders.clone().unwrap_or_default();
    updated.folders.iter().flatten().any(|folder| {
        !had.iter()
            .any(|old| old.path == folder.path && (old.writable || !folder.writable))
    })
}

/// A desk from before footings, settled once as the room opens, under the
/// policy lock, and safe to run again. Its Always was two records: the
/// sender's id in the receiver's `allowedSenders` and the informed record
/// beside it.
///
/// 1. A live record whose sender the receiver's `allowedSenders` lists
///    covers the footing the receiver stands on now: a grant alive then can
///    only have been given there, or, for a Hotline Agent whose Whole
///    machine was turned off since, the narrower of the two.
/// 2. A live record from before footings whose sender is not listed is
///    taken away: the person revoked it in the window and the record was
///    left behind.
/// 3. A listed sender with no live record is dropped: it never let work
///    through.
/// 4. `allowedSenders` is written empty everywhere, which is every teammate
///    written without it, since this build no longer has the field.
/// 5. A record already taken away stays so: it does not say which agent it
///    was given on.
///
/// A sender an older build lists again, having written the record again
/// without footings, is settled the same way the next time the room opens.
pub(crate) fn upgrade(log: &Log) -> Result<(), String> {
    let room = log.load(&StreamId::Room);
    let listed = |receiver: &str| -> Option<Vec<String>> {
        room.iter()
            .find(|event| event["kind"] == "persona" && event["id"] == receiver)
            .filter(|event| live(event))
            .and_then(|event| event["allowedSenders"].as_array())
            .map(|senders| {
                senders
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
    };
    let roster = crate::room::roster(log);
    for event in room
        .iter()
        .filter(|event| event["kind"] == INFORMED && live(event))
    {
        let (Some(from), Some(to)) = (event["from"].as_str(), event["to"].as_str()) else {
            continue;
        };
        let Some(receiver) = roster.iter().find(|persona| persona.id == to) else {
            continue;
        };
        if listed(to).is_some_and(|senders| senders.iter().any(|sender| sender == from)) {
            let now = footing(receiver);
            if !footings(event).contains(&now.as_str()) {
                let mut covered = event["footings"].as_array().cloned().unwrap_or_default();
                covered.push(json!(now));
                let mut settled = event.clone();
                settled["footings"] = Value::Array(covered);
                append(log, &settled)?;
            }
        } else if event.get("footings").is_none() {
            tombstone(log, event)?;
        }
    }
    for persona in &roster {
        if listed(&persona.id).is_some_and(|senders| !senders.is_empty()) {
            crate::room::append_persona(log, persona)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
