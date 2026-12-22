//! Linked desks (ADR 0003): two desks that trust each other, so that their
//! teammates can see and message each other as if they shared one room.
//!
//! A link is a `desk_link` record on each desk's room stream, written by the
//! operator's action and removed by either side. The desk that made the link
//! dials the other one's sealed `/v2/link` with its own desk key, which the
//! other side's record names; the channel then carries traffic both ways
//! (`remote/link.rs`). Since 0.53 the other desk dials it back too, where
//! the desk that made the link said it can be dialled (`dialback`), so
//! whichever of the two can reach the other keeps the link up; two channels
//! open at once between the pair settle on one ([`Links::opened_while`]).
//! Nothing crosses it but the `federation.*` commands: each side's roster
//! metadata and messages for the exchange queue.
//!
//! A teammate on a linked desk is known here by a node-qualified id,
//! `deskId/personaId`. It is never a persona in this room's roster: what
//! this desk knows of it is the live mirror below, refreshed over the link
//! and gone when the link is, plus the last names it had, kept on the record
//! so a message can be addressed and queued while the other desk is away.

use hotline_contract::{Capabilities, LinkReach, LinkSide, LinkedTeammate, Profile, WorkingOn};
pub use hotline_contract::{DeskLink, DeskLinkState};
use hotline_store::log::{Log, StreamId};
// The grammar of a node-qualified id is pure strings, so it lives in `paths`
// beside the thread key that has to accept one; it is named from here.
pub use hotline_support::paths::{is_linked, qualified, split, valid_desk_id, valid_persona_id};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

mod binding;
pub use binding::{
    BEFORE_SPACES, DIFFERENT_SPACES, RELINK, SpaceBinding, bind, choose_space, confirmed,
    confirmed_record, move_space,
};

/// The room stream's kind for a link. Not `link`: thread markers are.
pub(crate) const KIND: &str = "desk_link";

/// The most teammates one linked desk may publish.
const TEAMMATES_MAX: usize = 200;

/// What of the link's traffic this desk takes beyond requests and their
/// answers, said in the roster that opens every channel: `asides`, the
/// `aside` delivery; `inbox`, the `item` and `receipt` deliveries; and
/// `comms`, its side of "Allow cross-desk communications" in every roster and
/// the `federation.ask_comms` ask; `dialback`, that it dials the desk that
/// made the link back where that desk says it can be (`reach` in a roster);
/// `members`, its Space's member list (`federation.members`), which only a
/// member of that list is ever sent.
/// A desk older than a word says nothing of it, and is sent none of it.
pub const FEATURES: &[&str] = &[
    "asides",
    INBOX,
    COMMS,
    DIALS_BACK,
    MEMBERS,
    SPACE_SNAPSHOT,
    DESK_MCP,
    SPACE_COMPUTE,
    SPACE_HOME,
    SPACE_MOVE,
    SPACE_SCREEN,
    SPACE_ANSWER,
    SPACE_MCP,
    SPACE_MCP_POLICY,
    DESK_WORK,
    SPACE_ROOM,
    DESK_REACH,
    DESK_HOST,
];

/// Understands desk MCP requests. This advertises no local grant.
pub const DESK_MCP: &str = "desk-mcp-v1";
pub const SPACE_COMPUTE: &str = "space-computer-v1";
pub const SPACE_MOVE: &str = "teammate-move-v2";
pub const SPACE_HOME: &str = "space-home-v1";
/// Hosts a Space computer's screen and files for the desk that controls it.
pub const SPACE_SCREEN: &str = "space-screen-v1";
/// Takes a Space computer's tool answer in parts when it is larger than
/// one packet. A host sends parts only to a controller that says this.
pub const SPACE_ANSWER: &str = "space-answer-v1";
/// Reads how many more computers a host can keep in the host's answer to a
/// check. A host says it only to a controller that says this.
pub const SPACE_ROOM: &str = "space-room-v1";
/// Understands a Space's shared MCP servers: their catalog, the tools a
/// granted teammate may list, and calls. Separate from desk projects and
/// Space computers, and it too advertises no grant.
pub const SPACE_MCP: &str = "space-mcp-v1";
/// Enforces local `mcpPolicy` for Space-shared MCP servers before exposing
/// them to teammates. Hosts share catalogs and accept calls only from peers
/// advertising this capability, never projecting peer rosters into `granted`.
pub const SPACE_MCP_POLICY: &str = "space-mcp-v2";

/// Understands a teammate on another desk working on this one with the
/// seven tools of the desk's own loop: `tools/call` with a tool's name and
/// its own arguments, and their names in a `tools/list` answer. It says
/// nothing of the desk's setting, and a desk without the word is listed as
/// needing an update and sent no call.
pub const DESK_WORK: &str = "desk-tools-v1";

/// Reads the asking teammate's reach in a desk tool request
/// (`params._meta.reach`, in `tools/list` and `tools/call`) and keeps a
/// teammate whose Whole machine is off inside a folder of its own on this
/// desk. A desk without the word would refuse `_meta` and reach anywhere,
/// so it is sent no `_meta`, and only a teammate with Whole machine on
/// works there. A request without `_meta` is walled by a desk with it.
pub const DESK_REACH: &str = "desk-reach-v1";

/// Hosts a teammate's work whatever kind of desk it is, a server too, and
/// says in a `tools/list` answer who could answer its card now
/// (`_meta.work.ask`: `connected`, `push` or `nobody`). A desk that asks
/// with the word is told, when nobody of the person's was there to answer
/// its card, the sentence that says so (`hands::WORK_NOBODY`). A server
/// without the word hosts nothing: it is listed as needing an update and
/// sent nothing.
pub const DESK_HOST: &str = "desk-host-v1";

/// The feature a desk takes its Space's member list under (0.53.0-beta.4).
pub const MEMBERS: &str = "members";
/// Carries compact signed `SpaceSnapshot` v2 over `federation.members` and
/// join handshakes so state edits converge past v1 `RECORDS_MAX`.
pub const SPACE_SNAPSHOT: &str = "space-snapshot-v2";

/// The feature a desk keeps a link up from its own side under, dialling the
/// desk that made it back (0.53).
pub const DIALS_BACK: &str = "dialback";

/// The feature a desk speaks "Allow cross-desk communications" under (0.51).
pub const COMMS: &str = "comms";

/// What a desk whose side of "Allow cross-desk communications" is off
/// answers every frame it does not take, word for word, so the desk that
/// sent it knows the refusal for a pause and not a failure.
pub const COMMS_OFF: &str = "Cross-desk communications with this desk are off.";

/// What a link shows while the other desk is on 0.52 or older (task-606,
/// version floor): this desk keeps the link and stops it until that desk
/// says it is 0.53.
pub const UPDATE_THAT_DESK: &str = "Update that desk first.";

/// The one feature asides cross a link under.
pub const ASIDES: &str = "asides";

/// The feature inbox items cross a link under (0.51).
pub const INBOX: &str = "inbox";

/// One linked desk, as the room stream keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    /// The other desk's id.
    pub desk_id: String,
    /// What the other desk calls itself.
    pub name: String,
    /// Whether this desk made the link. Kept for unconfirmed pairing
    /// disambiguation and dial-back backoff classification; confirmed links
    /// are bidirectional and legacy JSON logs remain readable.
    #[serde(default)]
    pub dials: bool,
    /// The other desk's Noise public key: the only key that may open
    /// `/v2/link` here for this link, and the key a dial to that desk pins.
    /// On the desk that was linked with, it came with the ask; on the desk
    /// that made the link (0.53) it is the key it paired with that desk
    /// under, so that desk can dial it back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// Absent on legacy links. A Noise key alone no longer opens a channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<SpaceBinding>,
    /// Where this desk dials the other one: up to three addresses (its own
    /// listener, its public address, its relay). Hints, never identity: a
    /// dial is the sealed handshake to [`Self::key`]. On the desk that was
    /// linked with they are what the desk that made the link last said over
    /// the link itself (`dialback`), and they change only by what it says
    /// there. Absent, a desk that did not make the link only waits to be
    /// dialled. Nothing else about the other desk's network is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoints: Option<LinkReach>,
    /// The other desk's teammates as they were last heard of, by id and
    /// name, so a message to one can be addressed and wait while the other
    /// desk is away. Nothing else about them is kept.
    #[serde(default)]
    pub teammates: Vec<Known>,
    /// What the person named the other desk here (Settings › Desks), as
    /// plain text: every place this desk names it says this instead of
    /// [`Self::shown`]'s short form. Absent until they name it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub called: Option<String>,
    /// Its own name is shown whole, not cut short: its short form is what
    /// another link here goes by too ([`records`] works it out; never kept).
    #[serde(skip)]
    pub whole: bool,
    /// A link made by invitation (0.53) and not yet confirmed: when it was
    /// claimed. On the desk that made the invitation it waits for the
    /// person's yes to the code; on the desk that claimed it, for its first
    /// dial to be let in. Until then it opens no door, dials nothing there
    /// and lists no teammates, and it is deleted if nobody answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unconfirmed: Option<i64>,
    /// A link this desk claimed from a desk it found on the network
    /// (task-606, discovery), until the person here settles it: an accepted
    /// dial does not confirm it, and nothing is said over its channel until
    /// they press Done, which clears this and [`Self::unconfirmed`] together.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub found: bool,
    /// A fresh local id for each nearby claim, even for another try with
    /// the same key. Older records remain unconfirmed until they expire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found_claim: Option<String>,
    /// The admission of the Space's list this link was made under, on a
    /// link this desk made for a member desk the list admitted. It opens,
    /// and is dialled, only while the list holds that desk under this same
    /// admission, so a desk removed and admitted again never meets the
    /// record, the grants or the messages of its old admission, however its
    /// old link's ending was cut short. Absent on a link the person made,
    /// and on one an older build made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission: Option<String>,
}

impl Record {
    /// What this desk calls the other one wherever it names it: the
    /// person's name for it, else its own name, a host name cut to its
    /// first label ("s223265" for "s223265.example.net") unless another
    /// link here goes by that too, when it is shown whole.
    pub fn shown(&self) -> String {
        match &self.called {
            Some(called) => called.clone(),
            None if self.whole => self.name.clone(),
            None => short_desk_name(&self.name),
        }
    }
}

/// Whether two shown names are one to a reader.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// The most characters the person's name for a linked desk may have.
pub const CALLED_MOST: usize = 40;

/// A desk's own name as this desk shows it by default: a host name's first
/// label, which is what tells one server from another; any other name,
/// and an address of numbers, as it is.
pub fn short_desk_name(name: &str) -> String {
    let labels: Vec<&str> = name.split('.').collect();
    let host = labels.len() > 1
        && labels.iter().all(|label| {
            !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    let numbers = labels
        .iter()
        .all(|label| label.chars().all(|c| c.is_ascii_digit()));
    if host && !numbers {
        labels[0].to_string()
    } else {
        name.to_string()
    }
}

/// A linked teammate's id and name, and nothing else.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Known {
    pub persona_id: String,
    pub name: String,
}

fn record_id(desk_id: &str) -> String {
    format!("{KIND}:{desk_id}")
}

/// Migration helper (Q1): returns `Some(true)` if an upgrading desk has at
/// least one confirmed Space link and every such link previously had
/// `paused: true` (keeping Space-wide `comms = false`), `Some(false)` if any
/// Space link was unpaused, or `None` if there are no Space links.
pub fn legacy_all_paused(events: &[Value]) -> Option<bool> {
    let Ok(Some(space)) = crate::spaces::read(events) else {
        return None;
    };
    let links: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"] == KIND && event["deleted"] != true)
        .filter(|event| {
            serde_json::from_value::<Record>((*event).clone())
                .is_ok_and(|record| record.confirmed_in(Some(&space)))
        })
        .collect();
    if links.is_empty() {
        return None;
    }
    Some(links.iter().all(|event| event["paused"] == true))
}

/// Every desk this one is linked with.
pub fn records(log: &Log) -> Vec<Record> {
    read(&log.load(&StreamId::Room))
}

/// The links a room snapshot holds, each one whose short name another link
/// goes by too shown by its whole own name, so no two read as one.
fn read(events: &[Value]) -> Vec<Record> {
    let mut records: Vec<Record> = events
        .iter()
        .filter(|event| event["kind"] == KIND && event["deleted"] != true)
        .filter_map(|event| serde_json::from_value(event.clone()).ok())
        .collect();
    let shortened =
        |record: &Record| record.called.is_none() && short_desk_name(&record.name) != record.name;
    let clashing: Vec<bool> = records
        .iter()
        .map(|record| {
            shortened(record)
                && records.iter().any(|other| {
                    other.desk_id != record.desk_id
                        && same_name(&other.shown(), &short_desk_name(&record.name))
                })
        })
        .collect();
    for (record, whole) in records.iter_mut().zip(clashing) {
        record.whole = whole;
    }
    records
}

/// What a link whose desk id or key another link here already holds is
/// refused with: one record per desk id and per key (task-613).
pub const UNLINK_FIRST: &str = "Unlink that desk first.";

/// Whether a link here other than the one with `desk_id` holds `key`: a key
/// proves one desk, so it is never another link's too.
pub fn key_elsewhere(log: &Log, desk_id: &str, key: &str) -> bool {
    records(log)
        .iter()
        .any(|record| record.desk_id != desk_id && record.key.as_deref() == Some(key))
}

/// The links from before Spaces that hold `key`, under whatever id. A 0.52
/// desktop whose person never turned on connections kept no id, and went by a
/// new one each start, so a server can hold several of the one computer.
pub fn from_before_spaces(log: &Log, key: &str) -> Vec<Record> {
    records(log)
        .into_iter()
        .filter(|record| record.space.is_none() && record.key.as_deref() == Some(key))
        .collect()
}

pub fn record(log: &Log, desk_id: &str) -> Option<Record> {
    records(log)
        .into_iter()
        .find(|record| record.desk_id == desk_id)
}

/// Held while a link's record is read and written back, and while it is
/// removed, so a frame racing the link's end can never write the record
/// back: on the dialled desk that would trust the other desk's key again.
static RECORDS: Mutex<()> = Mutex::new(());

pub(crate) fn records_held() -> std::sync::MutexGuard<'static, ()> {
    RECORDS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A slow owner handshake must never overwrite a link accepted meanwhile.
pub fn insert(log: &Log, new: &Record) -> Result<(), String> {
    let _held = records_held();
    if let Some(old) = record(log, &new.desk_id) {
        if old.key != new.key {
            return Err(UNLINK_FIRST.into());
        }
        if old.dials {
            return Ok(());
        }
    }
    append(log, new)
}

pub fn save(log: &Log, record: &Record) -> Result<(), String> {
    let _held = records_held();
    append(log, record)
}

/// Only the nearby claim the window showed can be polled or settled.
pub fn pending_found(
    log: &Log,
    desk_id: &str,
    key: &str,
    claim_id: &str,
) -> Result<Record, String> {
    let current = record(log, desk_id).ok_or("That link ended.")?;
    if !current.found
        || current.unconfirmed.is_none()
        || current.key.as_deref() != Some(key)
        || current.found_claim.as_deref() != Some(claim_id)
    {
        return Err("That pairing changed. Choose the nearby desk again.".into());
    }
    Ok(current)
}

/// Recheck under the write lock, including after waiting for a goodbye.
pub fn settle_found(
    log: &Log,
    desk_id: &str,
    key: &str,
    claim_id: &str,
    yes: bool,
    join_space: bool,
) -> Result<(), String> {
    let _held = records_held();
    let mut current = pending_found(log, desk_id, key, claim_id)?;
    if !yes {
        return remove_held(log, desk_id);
    }
    if let Some(SpaceBinding::Invited {
        join_space: approved,
        ..
    }) = &mut current.space
    {
        *approved = join_space;
    }
    current.found = false;
    current.found_claim = None;
    current.unconfirmed = None;
    append(log, &current)
}

/// Changes a link's record, written back only if `change` says it changed
/// it, and only while the link still exists.
pub fn update(
    log: &Log,
    desk_id: &str,
    change: impl FnOnce(&mut Record) -> bool,
) -> Result<(), String> {
    update_pinned(log, desk_id, None, change)
}

/// Compare the displayed key and write the new state under the same lock.
/// Internal maintenance without a displayed selection may omit the guard.
pub fn update_pinned(
    log: &Log,
    desk_id: &str,
    key: Option<&str>,
    change: impl FnOnce(&mut Record) -> bool,
) -> Result<(), String> {
    let _held = records_held();
    let mut record = record(log, desk_id).ok_or("This desk is not linked with that one.")?;
    if let Some(key) = key
        && (key.is_empty() || record.key.as_deref() != Some(key))
    {
        return Err(UNLINK_FIRST.into());
    }
    if change(&mut record) {
        append(log, &record)?;
    }
    Ok(())
}

fn append(log: &Log, record: &Record) -> Result<(), String> {
    let mut event = serde_json::to_value(record).map_err(|error| error.to_string())?;
    event["kind"] = json!(KIND);
    event["id"] = json!(record_id(&record.desk_id));
    event["ts"] = json!(chrono::Utc::now().timestamp_millis());
    log.append(&StreamId::Room, &event)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// The person's own name for a linked desk here, kept on its record as
/// plain text ([`plain`]), so every place this desk names that desk says it;
/// or, with an empty one, the desk's own name again ([`Record::shown`]).
/// Refused when it is what another link here goes by or is called, or this
/// desk's own name (`this_desk`), whatever its case, so no two desks read
/// as one; and when it has " on " in it, which "Name on Desk" splits at.
pub fn rename(log: &Log, desk_id: &str, name: &str, this_desk: &str) -> Result<(), String> {
    rename_pinned(log, desk_id, None, name, this_desk)
}
pub fn rename_pinned(
    log: &Log,
    desk_id: &str,
    key: Option<&str>,
    name: &str,
    this_desk: &str,
) -> Result<(), String> {
    let called = plain(name, CALLED_MOST + 1);
    if called.chars().count() > CALLED_MOST {
        return Err(format!(
            "Name the desk in at most {CALLED_MOST} characters."
        ));
    }
    if format!(" {} ", called.to_lowercase()).contains(" on ") {
        return Err(
            "A desk's name cannot have the word \"on\" in it: teammates name one there as Name on Desk."
                .into(),
        );
    }
    if !called.is_empty() {
        if same_name(&called, this_desk) {
            return Err(format!(
                "{called} is this computer's own desk name. Pick another name."
            ));
        }
        if records(log).iter().any(|other| {
            other.desk_id != desk_id
                && (same_name(&other.shown(), &called) || same_name(&other.name, &called))
        }) {
            return Err(format!(
                "Another linked desk goes by {called}. Pick another name."
            ));
        }
    }
    let called = (!called.is_empty()).then_some(called);
    update_pinned(log, desk_id, key, |record| {
        if record.called == called {
            return false;
        }
        record.called = called;
        true
    })
}

/// The link's end on this desk, as a room event: the record is gone.
pub fn remove(log: &Log, desk_id: &str) -> Result<(), String> {
    let _held = records_held();
    remove_held(log, desk_id)
}

/// Retiring grants can yield. Never tombstone a replacement in its place.
pub fn remove_still(log: &Log, old: &Record) -> Result<(), String> {
    let _held = records_held();
    let Some(current) = record(log, &old.desk_id) else {
        return Ok(());
    };
    if current.key != old.key || current.admission != old.admission {
        return Err(UNLINK_FIRST.into());
    }
    remove_held(log, &old.desk_id)
}

fn remove_held(log: &Log, desk_id: &str) -> Result<(), String> {
    log.append(
        &StreamId::Room,
        &json!({
            "kind": KIND,
            "id": record_id(desk_id),
            "deskId": desk_id,
            "ts": chrono::Utc::now().timestamp_millis(),
            "deleted": true,
        }),
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

/// What a linked teammate is called here, from the room snapshot already
/// read by a list handler; none for an id that is not a linked one.
pub fn shown_name(events: &[Value], id: &str) -> Option<String> {
    let (desk_id, persona_id) = split(id)?;
    let record = read(events)
        .into_iter()
        .find(|record| record.desk_id == desk_id)?;
    if !record.confirmed_in(crate::spaces::read(events).ok()?.as_ref()) {
        return None;
    }
    let known = record
        .teammates
        .iter()
        .find(|known| known.persona_id == persona_id)?;
    Some(format!("{} on {}", known.name, record.shown()))
}

/// The most MCP server names one linked teammate may carry.
const MCP_SERVERS_MAX: usize = 50;

fn clipped(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

/// Text another desk sent, as one plain line: no control characters, no
/// line breaks, no character a reader never sees (a direction override, a
/// zero-width one: `fence::unseen`), runs of space as one, at most `most`
/// characters. A name lands in a preamble and on the person's card, outside
/// any quote, so it must not be able to start a line of its own there, or
/// read one way to the person and another to a model.
pub fn plain(text: &str, most: usize) -> String {
    let spaced: String = text
        .chars()
        .filter(|c| !hotline_support::fence::unseen(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    clipped(
        &spaced.split_whitespace().collect::<Vec<_>>().join(" "),
        most,
    )
}

/// A roster another desk sent, kept only as far as it is plausible: known
/// states, ids a room could have minted, bounded text. A desk that sends
/// more than that is not refused; what it sent is cut down to it.
pub fn plausible(teammates: Vec<LinkedTeammate>) -> Vec<LinkedTeammate> {
    teammates
        .into_iter()
        .filter(|teammate| valid_persona_id(&teammate.persona_id))
        .filter(|teammate| !plain(&teammate.name, 100).is_empty())
        .take(TEAMMATES_MAX)
        .map(|teammate| LinkedTeammate {
            name: plain(&teammate.name, 100),
            state: match teammate.state.as_str() {
                "idle" | "working" | "waiting" | "stopped" => teammate.state,
                _ => "idle".into(),
            },
            activity: teammate.activity.map(|activity| plain(&activity, 200)),
            working_on: WorkingOn {
                title: plain(&teammate.working_on.title, 200),
                last_turn_at: teammate
                    .working_on
                    .last_turn_at
                    .filter(|at| chrono::DateTime::parse_from_rfc3339(at).is_ok()),
            },
            profile: plausible_profile(teammate.profile),
            persona_id: teammate.persona_id,
        })
        .collect()
}

/// A profile another desk sent, as plain bounded text and the words a
/// local one could hold; a word this desk does not know reads as the
/// narrowest one.
fn plausible_profile(profile: Profile) -> Profile {
    let optional = |text: Option<String>, most: usize| {
        text.map(|text| plain(&text, most))
            .filter(|text| !text.is_empty())
    };
    let capabilities = profile.capabilities;
    Profile {
        goal: plain(&profile.goal, 1000),
        agent: plain(&profile.agent, 60),
        model: optional(profile.model, 100),
        effort: optional(profile.effort, 40),
        capabilities: Capabilities {
            computer: match capabilities.computer.as_str() {
                "attached" | "in use" => capabilities.computer,
                _ => "none".into(),
            },
            web_search: capabilities.web_search,
            image_generation: capabilities.image_generation,
            background_work: capabilities.background_work,
            message_teammates: match capabilities.message_teammates.as_str() {
                "directly" => capabilities.message_teammates,
                _ => "after approval".into(),
            },
            reach: match capabilities.reach.as_str() {
                "whole machine" => capabilities.reach,
                _ => "workspace".into(),
            },
            mcp_servers: capabilities
                .mcp_servers
                .iter()
                .map(|name| plain(name, 100))
                .filter(|name| !name.is_empty())
                .take(MCP_SERVERS_MAX)
                .collect(),
        },
    }
}

/// Why a call over a link got no answer.
#[derive(Debug, PartialEq)]
pub enum CallError {
    /// The channel is not open, or closed before the answer came. A request
    /// may or may not have arrived, so whatever is sent must be safe to send
    /// again.
    Offline,
    /// The other desk answered, and said no.
    Refused(String),
    /// Nothing was sent: "Allow cross-desk communications" is off on this
    /// side, or the other desk said its side is.
    Off,
}

/// One command for the other desk, and where its answer goes.
pub struct Call {
    pub cmd: &'static str,
    pub params: Value,
    pub answer: oneshot::Sender<Result<Value, CallError>>,
}

/// If an interrupted session stops waiting for a tool, cancel that exact
/// request on that exact connection. A busy queue must not silently lose
/// cancellation, so in that case close this generation of the channel.
struct PendingTool {
    sender: mpsc::Sender<Call>,
    stop: CancellationToken,
    cancel: Option<Value>,
}

impl Drop for PendingTool {
    fn drop(&mut self) {
        if let Some(params) = self.cancel.take() {
            let (answer, _) = oneshot::channel();
            if self
                .sender
                .try_send(Call {
                    cmd: "federation.mcp",
                    params,
                    answer,
                })
                .is_err()
            {
                self.stop.cancel();
            }
        }
    }
}

/// Every linked desk's live half: whether its channel is open, the calls
/// waiting to cross it, and its teammates as last published.
#[derive(Default)]
pub struct Links {
    peers: Mutex<HashMap<String, Peer>>,
    /// This desk's own roster rows as last made for linked desks, each with
    /// what it was made from. Making one reads its teammate's whole tape for
    /// the open chapter's title, so a row is made again only when that has
    /// moved, and every link shares what was made.
    rows: Mutex<HashMap<String, (String, LinkedTeammate)>>,
    /// Whether this desk's own listener is on loopback, as only a test rig's
    /// is: only then is a loopback address a linked desk names to be dialled
    /// back at kept (security review R1).
    loopback: std::sync::atomic::AtomicBool,
    /// How many member records, or whole frames of them, this desk was sent
    /// and did not take: from a desk that is not a member, past the rate a
    /// channel may send them at, or not records of its Space's list.
    members_dropped: std::sync::atomic::AtomicU64,
}

#[derive(Default)]
struct Peer {
    /// Ends this link's dialing and its channel. A new link with the same
    /// desk gets a new one.
    cancel: CancellationToken,
    live: Option<Live>,
    roster: Option<Vec<LinkedTeammate>>,
    /// What the other desk said it takes, in the roster that opened the
    /// channel that is open now.
    features: Vec<String>,
    /// The other desk's side of "Allow cross-desk communications", as it
    /// last said it; kept while the channel is down, never across a restart.
    comms: Option<LinkSide>,
    /// Wakes this link's open channel to publish this desk's roster now,
    /// when this side's switch moved.
    nudge: std::sync::Arc<tokio::sync::Notify>,
    error: Option<String>,
    /// When its teammates' names were last written to the link's record.
    names_saved: Option<std::time::Instant>,
    /// The names the link's record holds, once this desk has read or written
    /// them, so a roster that only moved its states reads nothing from disk.
    recorded: Option<Vec<Known>>,
    /// What it may still send before its frames are read more slowly.
    budget: Budget,
    /// Whether a dial loop is running for it.
    dialing: bool,
    /// Wakes whoever waits on this link's live half: a channel opened or
    /// closed, or where the other desk is dialled back moved.
    changed: std::sync::Arc<tokio::sync::Notify>,
    /// When where the other desk is dialled back was last written down.
    reach_saved: Option<std::time::Instant>,
    /// Where the other desk last said, over the link, it can be dialled back
    /// (nowhere at all is `Some(None)`), once it has in this run: ahead of
    /// the record, which is written at most every [`NAMES_EVERY`].
    endpoints: Option<Option<LinkReach>>,
    /// The other desk was last heard of as 0.52 or older: no channel is
    /// kept up with it until it is heard of as 0.53, by a channel opening.
    outdated: bool,
    /// Where another member of the Space said this desk can be dialled. A
    /// hint, kept apart from what the desk says of itself ([`Self::endpoints`]),
    /// which is always tried first; never written down.
    hint: Option<LinkReach>,
}

/// How often a linked desk's teammates' names may be written down. The
/// live roster is always current; the record is what routing falls back on
/// while the desk is away, and another desk must not be able to make this
/// one write to its room stream as fast as it can send.
const NAMES_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// A linked desk may send this many frames at once after a quiet spell, and
/// [`FRAMES_EVERY_SECOND`] for as long as it keeps sending. Its roster goes at
/// most every two seconds and its pings every 25, so this is room for
/// messages and answers far faster than teammates write them. Every frame
/// may read the room stream, so another desk must not set the pace.
const FRAMES_AT_ONCE: f64 = 200.0;
pub const FRAMES_EVERY_SECOND: f64 = 20.0;

/// A token bucket of frames, kept per link rather than per channel, so a
/// desk that dials again starts with what it had left.
struct Budget {
    frames: f64,
    at: std::time::Instant,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            frames: FRAMES_AT_ONCE,
            at: std::time::Instant::now(),
        }
    }
}

impl Budget {
    /// Spends one frame at `now`, and answers how long to wait before
    /// reading it when the budget is spent.
    fn spend(&mut self, now: std::time::Instant) -> Option<std::time::Duration> {
        let earned = now.saturating_duration_since(self.at).as_secs_f64() * FRAMES_EVERY_SECOND;
        self.frames = (self.frames + earned).min(FRAMES_AT_ONCE) - 1.0;
        self.at = now;
        (self.frames < 0.0)
            .then(|| std::time::Duration::from_secs_f64(-self.frames / FRAMES_EVERY_SECOND))
    }
}

struct Live {
    key: Option<String>,
    generation: u64,
    calls: mpsc::Sender<Call>,
    /// Whether this desk dialled it.
    ours: bool,
    /// Ends this channel alone, when the pair settles on another.
    stop: CancellationToken,
    /// The root of the Space's member list both desks said they hold, in
    /// this channel's prelude: the list crosses the channel only under it.
    members_root: Option<String>,
    /// How long the other desk took to answer this channel's own frames,
    /// smoothed. Kept in memory with the channel and never written.
    latency: Option<std::time::Duration>,
}

/// A channel between two linked desks, as it opens on one of them.
pub struct Opening {
    pub key: Option<String>,
    /// This desk dialled it.
    pub ours: bool,
    /// It is the one the pair keeps when both desks dialled at once: the one
    /// the desk with the lower id dialled. Both desks work it out alike.
    pub first: bool,
    /// Ends this channel alone.
    pub stop: CancellationToken,
    /// The member list root both desks stated in this channel's prelude.
    pub members_root: Option<String>,
}

impl Opening {
    /// A channel between this desk (`here`) and `there`, dialled by this
    /// desk when `ours`, under `stop`.
    pub fn new(here: &str, there: &str, ours: bool, stop: CancellationToken) -> Self {
        Self {
            key: None,
            ours,
            first: ours == (here < there),
            stop,
            members_root: None,
        }
    }

    /// The same channel, agreed under a member list both desks hold.
    #[must_use]
    pub fn under(mut self, members_root: Option<String>) -> Self {
        self.members_root = members_root;
        self
    }
}

/// One count for every channel opened, however it was registered.
fn next_generation() -> u64 {
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Links {
    fn peers(&self) -> std::sync::MutexGuard<'_, HashMap<String, Peer>> {
        self.peers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The token that ends everything this desk runs for a link: its dialing
    /// and its open channel.
    pub fn token(&self, desk_id: &str) -> CancellationToken {
        self.peers()
            .entry(desk_id.to_string())
            .or_default()
            .cancel
            .clone()
    }

    /// The token a new dial loop runs under, or none when one is already
    /// running for this link.
    pub fn dialer(&self, desk_id: &str) -> Option<CancellationToken> {
        let mut peers = self.peers();
        let peer = peers.entry(desk_id.to_string()).or_default();
        if peer.dialing {
            return None;
        }
        peer.dialing = true;
        Some(peer.cancel.clone())
    }

    /// A channel opened: calls for this desk go to it from now on. Answers
    /// the generation to hand back when it closes, so a channel that closes
    /// late never unregisters the one that replaced it.
    pub fn opened(&self, desk_id: &str, calls: mpsc::Sender<Call>) -> u64 {
        let generation = next_generation();
        {
            let mut peers = self.peers();
            let peer = peers.entry(desk_id.to_string()).or_default();
            peer.live = Some(Live {
                key: None,
                generation,
                calls,
                ours: false,
                stop: CancellationToken::new(),
                members_root: None,
                latency: None,
            });
            peer.error = None;
            peer.outdated = false;
            peer.changed.notify_waiters();
        }
        generation
    }

    /// [`Links::opened`] for a channel running under `ended`, unless the
    /// link ended first: forgotten (its peer gone) or `ended` cancelled. A
    /// channel that finished opening just after an unlink must not make its
    /// peer again, live, after `forget` took it away.
    ///
    /// One channel stands per link, whoever dialled it (task-607). Two open
    /// at once, each desk having dialled the other, settle on the same one on
    /// both desks: the one the desk with the lower id dialled
    /// ([`Opening::first`]). The other is refused while that one stands, or
    /// stopped when that one comes after it, so neither desk flips between
    /// them. A channel dialled from the same side as the one open replaces
    /// it: that side gave the old one up.
    pub fn opened_while(
        &self,
        desk_id: &str,
        ended: &CancellationToken,
        calls: mpsc::Sender<Call>,
        opening: Opening,
    ) -> Option<u64> {
        let mut peers = self.peers();
        let peer = peers.get_mut(desk_id)?;
        if ended.is_cancelled() || peer.cancel.is_cancelled() || opening.stop.is_cancelled() {
            return None;
        }
        if let Some(live) = &peer.live
            && live.ours != opening.ours
            && !opening.first
            && !live.stop.is_cancelled()
        {
            return None;
        }
        if let Some(old) = peer.live.take() {
            old.stop.cancel();
            // What the old channel's hello said is not this one's.
            peer.roster = None;
            peer.features.clear();
        }
        let generation = next_generation();
        peer.live = Some(Live {
            key: opening.key,
            generation,
            calls,
            ours: opening.ours,
            stop: opening.stop,
            members_root: opening.members_root,
            latency: None,
        });
        peer.error = None;
        peer.outdated = false;
        peer.changed.notify_waiters();
        Some(generation)
    }

    /// Whether the channel open now with `desk_id` is one this desk dialled;
    /// none while none is open.
    pub fn dialled_here(&self, desk_id: &str) -> Option<bool> {
        Some(self.peers().get(desk_id)?.live.as_ref()?.ours)
    }

    /// What wakes whoever waits on this link: a channel opened or closed, or
    /// where the other desk is dialled back moved.
    pub fn changes(&self, desk_id: &str) -> std::sync::Arc<tokio::sync::Notify> {
        self.peers()
            .entry(desk_id.to_string())
            .or_default()
            .changed
            .clone()
    }

    /// Where the other desk is dialled back moved: whoever waits on the link
    /// looks again.
    pub fn touch(&self, desk_id: &str) {
        if let Some(peer) = self.peers().get(desk_id) {
            peer.changed.notify_waiters();
        }
    }

    /// Where the other desk said, over the link, it can be dialled back.
    /// Answers whether that moved.
    pub fn set_endpoints(&self, desk_id: &str, endpoints: Option<LinkReach>) -> bool {
        let mut peers = self.peers();
        let peer = peers.entry(desk_id.to_string()).or_default();
        let said = Some(endpoints);
        let moved = peer.endpoints != said;
        peer.endpoints = said;
        moved
    }

    /// Where another member said `desk_id` can be dialled. Answers whether
    /// that moved.
    pub fn set_hint(&self, desk_id: &str, hint: Option<LinkReach>) -> bool {
        let mut peers = self.peers();
        let peer = peers.entry(desk_id.to_string()).or_default();
        let moved = peer.hint != hint;
        peer.hint = hint;
        moved
    }

    /// Where another member last said `desk_id` can be dialled, in this run.
    pub fn hint(&self, desk_id: &str) -> Option<LinkReach> {
        self.peers().get(desk_id)?.hint.clone()
    }

    /// The member list root the channel open now with `desk_id` was agreed
    /// under; none while none is open, or it was agreed under none.
    pub fn members_root(&self, desk_id: &str) -> Option<String> {
        self.peers()
            .get(desk_id)?
            .live
            .as_ref()?
            .members_root
            .clone()
    }

    /// One more round trip on the channel open now with `desk_id`: how long
    /// that desk took to answer a frame the channel sends anyway (its first
    /// roster, then each ping). The first is taken as it is; each later one
    /// moves the figure an eighth of the way, so one slow answer does not
    /// reorder desks. A sample from a channel since replaced is dropped.
    pub fn heard_back(&self, desk_id: &str, generation: u64, sample: std::time::Duration) {
        if let Some(live) = self
            .peers()
            .get_mut(desk_id)
            .and_then(|peer| peer.live.as_mut())
            .filter(|live| live.generation == generation)
        {
            live.latency = Some(match live.latency {
                Some(smoothed) => (smoothed * 7 + sample) / 8,
                None => sample,
            });
        }
    }

    /// The smoothed round trip to `desk_id` on the channel open now; none
    /// while none is open or nothing on it has been answered yet.
    pub fn latency(&self, desk_id: &str) -> Option<std::time::Duration> {
        let peers = self.peers();
        let live = peers.get(desk_id)?.live.as_ref()?;
        (!live.stop.is_cancelled())
            .then_some(live.latency)
            .flatten()
    }

    /// A one-use permission belongs only to the channel on which it was issued.
    pub fn live_generation(&self, desk_id: &str) -> Option<u64> {
        let peers = self.peers();
        let live = peers.get(desk_id)?.live.as_ref()?;
        (!live.stop.is_cancelled()).then_some(live.generation)
    }

    /// Closes the channel open now with `desk_id`, keeping the link: its
    /// dialler opens another, whose prelude says where both desks stand now.
    pub fn reopen(&self, desk_id: &str) {
        if let Some(live) = self
            .peers()
            .get(desk_id)
            .and_then(|peer| peer.live.as_ref())
        {
            live.stop.cancel();
        }
    }

    /// Counts member records, or frames of them, this desk did not take.
    pub fn members_dropped(&self, count: usize) {
        self.members_dropped
            .fetch_add(count as u64, std::sync::atomic::Ordering::Relaxed);
    }

    /// How many it has not taken since it started.
    pub fn members_dropped_so_far(&self) -> u64 {
        self.members_dropped
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Says whether this desk's own listener is on loopback ([`Self::loopback`]).
    pub fn set_loopback(&self, loopback: bool) {
        self.loopback
            .store(loopback, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether this desk's own listener is on loopback, as last said: a test
    /// rig's, never a person's desk.
    pub fn loopback(&self) -> bool {
        self.loopback.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Where the other desk last said it can be dialled back, in this run;
    /// none when it has said nothing since this desk started.
    pub fn endpoints(&self, desk_id: &str) -> Option<Option<LinkReach>> {
        self.peers().get(desk_id)?.endpoints.clone()
    }

    /// Ends once no channel is open with `desk_id`.
    pub async fn until_closed(&self, desk_id: &str) {
        let changed = self.changes(desk_id);
        loop {
            let mut notified = std::pin::pin!(changed.notified());
            notified.as_mut().enable();
            if !self.is_open(desk_id) {
                return;
            }
            notified.await;
        }
    }

    /// Whether where a linked desk said it is dialled back is to be written
    /// down now: the first time, and then at most every [`NAMES_EVERY`], so
    /// another desk cannot make this one write its room stream as fast as it
    /// can send. What it says meanwhile waits for its next roster.
    pub fn reach_to_write(&self, desk_id: &str) -> bool {
        let mut peers = self.peers();
        let peer = peers.entry(desk_id.to_string()).or_default();
        let due = peer
            .reach_saved
            .is_none_or(|saved| saved.elapsed() >= NAMES_EVERY);
        if due {
            peer.reach_saved = Some(std::time::Instant::now());
        }
        due
    }

    /// A channel closed, or a dial failed, with why when there is a reason
    /// worth showing.
    pub fn closed(&self, desk_id: &str, generation: Option<u64>, error: Option<String>) {
        let mut peers = self.peers();
        let Some(peer) = peers.get_mut(desk_id) else {
            return;
        };
        if generation.is_some() && peer.live.as_ref().map(|live| live.generation) != generation {
            return;
        }
        if generation.is_some() {
            // What it published was live; while it is away it is offline.
            peer.live = None;
            peer.roster = None;
            peer.features.clear();
            peer.changed.notify_waiters();
        }
        peer.error = error;
    }

    /// The other desk is on 0.52 or older, as a dial or a dial from it just
    /// showed (task-606, version floor): the link is shown as needing that
    /// desk updated until a channel opens.
    pub fn outdated(&self, desk_id: &str) {
        let mut peers = self.peers();
        let peer = peers.entry(desk_id.to_string()).or_default();
        peer.outdated = true;
        peer.error = None;
    }

    pub fn is_open(&self, desk_id: &str) -> bool {
        self.peers()
            .get(desk_id)
            .is_some_and(|peer| peer.live.is_some())
    }

    /// The link's state and why, for the Desks section.
    pub fn state(&self, desk_id: &str) -> (DeskLinkState, Option<String>) {
        match self.peers().get(desk_id) {
            Some(peer) if peer.live.is_some() => (DeskLinkState::Connected, None),
            Some(peer) if peer.outdated => {
                (DeskLinkState::Outdated, Some(UPDATE_THAT_DESK.to_string()))
            }
            Some(peer) => (DeskLinkState::Offline, peer.error.clone()),
            None => (DeskLinkState::Offline, None),
        }
    }

    /// The other desk's teammates as it published them over the channel
    /// that is open now, if it has.
    pub fn roster(&self, desk_id: &str) -> Option<Vec<LinkedTeammate>> {
        self.peers().get(desk_id)?.roster.clone()
    }

    /// Whether the names a linked desk just published are to be written
    /// down now: when they differ from what its record is known to hold, the
    /// first time, and then at most every [`NAMES_EVERY`].
    pub fn names_to_write(&self, desk_id: &str, names: &[Known]) -> bool {
        let mut peers = self.peers();
        let peer = peers.entry(desk_id.to_string()).or_default();
        if peer.recorded.as_deref() == Some(names) {
            return false;
        }
        let due = peer
            .names_saved
            .is_none_or(|saved| saved.elapsed() >= NAMES_EVERY);
        if due {
            peer.names_saved = Some(std::time::Instant::now());
        }
        due
    }

    /// The names a linked desk's record holds now.
    pub fn names_written(&self, desk_id: &str, names: Vec<Known>) {
        if let Some(peer) = self.peers().get_mut(desk_id) {
            peer.recorded = Some(names);
        }
    }

    /// How long to wait before reading the frame a linked desk just sent,
    /// when it has spent its budget of frames.
    pub fn frame_wait(&self, desk_id: &str) -> Option<std::time::Duration> {
        self.peers()
            .get_mut(desk_id)?
            .budget
            .spend(std::time::Instant::now())
    }

    /// What the other desk published: its teammates, what it takes, and its
    /// side of the switch when it says one. Answers whether its side moved.
    pub fn set_roster(
        &self,
        desk_id: &str,
        roster: Vec<LinkedTeammate>,
        features: Vec<String>,
        comms: Option<LinkSide>,
    ) -> bool {
        let mut peers = self.peers();
        let peer = peers.entry(desk_id.to_string()).or_default();
        peer.roster = Some(roster);
        peer.features = features;
        let moved = peer.comms != comms;
        peer.comms = comms;
        moved
    }

    /// The other desk's side of the switch, as it last said it.
    pub fn theirs(&self, desk_id: &str) -> Option<LinkSide> {
        self.peers().get(desk_id)?.comms
    }

    /// Takes the other desk's side as an answer to this desk's ask said it,
    /// until its next roster says it again.
    pub fn heard_side(&self, desk_id: &str, side: LinkSide) {
        if let Some(peer) = self.peers().get_mut(desk_id) {
            peer.comms = Some(side);
        }
    }

    /// What wakes this link's channel to publish this desk's roster now.
    pub fn nudger(&self, desk_id: &str) -> std::sync::Arc<tokio::sync::Notify> {
        self.peers()
            .entry(desk_id.to_string())
            .or_default()
            .nudge
            .clone()
    }

    /// This side's switch moved: the open channel publishes now rather than
    /// at its next look.
    pub fn nudge(&self, desk_id: &str) {
        if let Some(peer) = self.peers().get(desk_id) {
            peer.nudge.notify_one();
        }
    }

    /// Whether the other desk takes `feature`, as the roster that opened
    /// the channel open now said: none while no channel is open or its
    /// roster has not come yet, since only that says it, and then whether
    /// it named the feature. A desk older than features names none.
    pub fn takes(&self, desk_id: &str, feature: &str) -> Option<bool> {
        let peers = self.peers();
        let peer = peers.get(desk_id)?;
        peer.live.as_ref()?;
        peer.roster.as_ref()?;
        Some(peer.features.iter().any(|said| said == feature))
    }

    /// This desk's rows, each made again only when what it is made from
    /// (`made_from`, by teammate) has changed since it was last made.
    pub fn rows(
        &self,
        teammates: Vec<(String, String)>,
        make: impl Fn(&str) -> Option<LinkedTeammate>,
    ) -> Vec<LinkedTeammate> {
        let mut rows = self.rows.lock().unwrap_or_else(PoisonError::into_inner);
        rows.retain(|id, _| teammates.iter().any(|(kept, _)| kept == id));
        teammates
            .into_iter()
            .filter_map(|(id, made_from)| match rows.get(&id) {
                Some((was, row)) if *was == made_from => Some(row.clone()),
                _ => {
                    let row = make(&id)?;
                    rows.insert(id, (made_from, row.clone()));
                    Some(row)
                }
            })
            .collect()
    }

    /// Ends this link here: its dialing, its channel and every call waiting
    /// on it stop, and what was known of its teammates goes.
    pub fn forget(&self, desk_id: &str) {
        let peer = self.peers().remove(desk_id);
        if let Some(peer) = peer {
            peer.cancel.cancel();
        }
    }

    /// A non-queueable, cancellable operation on one generation. Never
    /// follow a reconnect. The caller owns the deadline and the turn lease.
    pub async fn desk_request(
        &self,
        desk: &str,
        generation: u64,
        teammate: &str,
        turn: &str,
        request: Value,
    ) -> Result<Value, CallError> {
        let (sender, stop) = {
            let peers = self.peers();
            let live = peers
                .get(desk)
                .and_then(|p| p.live.as_ref())
                .filter(|live| live.generation == generation && !live.stop.is_cancelled())
                .ok_or(CallError::Offline)?;
            (live.calls.clone(), live.stop.clone())
        };
        let envelope =
            |rpc: Value| json!({"teammate":teammate,"target":desk,"turn":turn,"request":rpc});
        let cancel = envelope(
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":request["id"]}}),
        );
        let (answer, answered) = oneshot::channel();
        sender
            .try_send(Call {
                cmd: "federation.mcp",
                params: envelope(request),
                answer,
            })
            .map_err(|_| CallError::Offline)?;
        let mut pending = PendingTool {
            sender,
            stop,
            cancel: Some(cancel),
        };
        let response = answered.await.map_err(|_| CallError::Offline)?;
        pending.cancel = None;
        response
    }

    /// Asks the other desk something and waits for its answer, or for the
    /// channel to close first.
    pub async fn call(
        &self,
        desk_id: &str,
        cmd: &'static str,
        params: Value,
    ) -> Result<Value, CallError> {
        self.call_pinned(desk_id, None, cmd, params).await
    }

    pub async fn call_pinned(
        &self,
        desk_id: &str,
        key: Option<&str>,
        cmd: &'static str,
        params: Value,
    ) -> Result<Value, CallError> {
        let calls = self
            .peers()
            .get(desk_id)
            .and_then(|peer| peer.live.as_ref())
            .filter(|live| key.is_none_or(|k| live.key.as_deref() == Some(k)))
            .map(|live| live.calls.clone())
            .ok_or(CallError::Offline)?;
        let (answer, answered) = oneshot::channel();
        calls
            .send(Call {
                cmd,
                params,
                answer,
            })
            .await
            .map_err(|_| CallError::Offline)?;
        let answered = tokio::time::timeout(std::time::Duration::from_secs(30), answered).await;
        match answered {
            Ok(Ok(result)) => result,
            _ => Err(CallError::Offline),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_linked_desk_may_send_a_burst_and_then_only_so_many_frames_a_second() {
        let mut budget = Budget::default();
        let start = budget.at;
        for _ in 0..FRAMES_AT_ONCE as usize {
            assert_eq!(budget.spend(start), None);
        }
        let wait = budget.spend(start).unwrap();
        assert_eq!(wait.as_secs_f64(), 1.0 / FRAMES_EVERY_SECOND);
        // Waited out, the next frame costs one more wait, and no more.
        let later = start + wait;
        assert_eq!(budget.spend(later), Some(wait));
        // A quiet spell earns the burst back, and never more than it.
        let quiet = later + std::time::Duration::from_secs(3600);
        for _ in 0..FRAMES_AT_ONCE as usize {
            assert_eq!(budget.spend(quiet), None);
        }
        assert!(budget.spend(quiet).is_some());
    }

    /// The key tells the computer. Neither its link of a Space nor another
    /// computer's from before Spaces is among them.
    #[test]
    fn links_from_before_spaces_are_found_by_key_whatever_id_they_carry() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        let bound = SpaceBinding::Bound {
            id: "space".into(),
            key: "ours".into(),
        };
        for (desk_id, key, space) in [
            ("one", Some("ours"), None),
            ("two", Some("ours"), None),
            ("other", Some("theirs"), None),
            ("dialled", None, None),
            ("bound", Some("ours"), Some(bound)),
        ] {
            let mut event = json!({
                "id": format!("{KIND}:{desk_id}"), "kind": KIND, "ts": 1,
                "deskId": desk_id, "name": desk_id, "dials": false, "teammates": [],
            });
            if let Some(key) = key {
                event["key"] = json!(key);
            }
            if let Some(space) = space {
                event["space"] = json!(space);
            }
            log.append(&StreamId::Room, &event).unwrap();
        }
        assert_eq!(records(&log).len(), 5);
        let found: Vec<String> = from_before_spaces(&log, "ours")
            .into_iter()
            .map(|record| record.desk_id)
            .collect();
        assert_eq!(found, ["one", "two"]);
    }

    /// task-577: a served desk goes by its host name's first label, which
    /// tells one server from another; an address of numbers, and a name
    /// that is no host name, stay as they are.
    #[test]
    fn a_linked_desk_is_shown_by_a_short_name() {
        for (own, shown) in [
            ("s223265.wholesaleinternet.net", "s223265"),
            ("powerhouse.local", "powerhouse"),
            ("Georges-Mac-Studio", "Georges-Mac-Studio"),
            ("George's Mac Studio", "George's Mac Studio"),
            ("10.0.0.12", "10.0.0.12"),
            ("laptop", "laptop"),
            ("odd..name", "odd..name"),
        ] {
            assert_eq!(short_desk_name(own), shown, "{own}");
        }
    }

    /// task-577: the person's name for a linked desk is kept on its record
    /// as plain text and shown from then on; too long is refused, and an
    /// empty one gives the desk its own short name back.
    #[test]
    fn the_person_names_a_linked_desk_and_an_empty_name_gives_its_own_back() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        save(
            &log,
            &Record {
                desk_id: "server".into(),
                name: "s223265.wholesaleinternet.net".into(),
                dials: true,
                key: None,
                teammates: Vec::new(),
                called: None,
                whole: false,
                space: None,
                unconfirmed: None,
                admission: None,
                found: false,
                found_claim: None,
                endpoints: None,
            },
        )
        .unwrap();
        let shown = || record(&log, "server").unwrap().shown();
        assert_eq!(shown(), "s223265");
        rename(
            &log,
            "server",
            "  power\u{202E}house\n ",
            "Georges-Mac-Studio",
        )
        .unwrap();
        assert_eq!(shown(), "powerhouse");
        assert_eq!(
            rename(
                &log,
                "server",
                &"x".repeat(CALLED_MOST + 1),
                "Georges-Mac-Studio"
            )
            .unwrap_err(),
            "Name the desk in at most 40 characters."
        );
        assert_eq!(shown(), "powerhouse");
        rename(&log, "server", " \u{3164} ", "Georges-Mac-Studio").unwrap();
        assert_eq!(shown(), "s223265");
        assert_eq!(
            rename(&log, "nowhere", "x", "Georges-Mac-Studio").unwrap_err(),
            "This desk is not linked with that one."
        );
    }

    fn link(log: &Log, desk_id: &str, name: &str) {
        save(
            log,
            &Record {
                desk_id: desk_id.into(),
                name: name.into(),
                dials: true,
                key: None,
                teammates: Vec::new(),
                called: None,
                whole: false,
                space: None,
                unconfirmed: None,
                admission: None,
                found: false,
                found_claim: None,
                endpoints: None,
            },
        )
        .unwrap();
    }

    /// task-606: a linked desk speaks only for its own teammates. An entry
    /// naming a teammate on a third desk (`deskId/personaId`) is dropped, so
    /// a desk linked by invitation cannot pass another desk's teammates off
    /// as its own, nor one here as one of them.
    #[test]
    fn roster_entry_naming_another_desk_is_dropped() {
        let sent: Vec<LinkedTeammate> = serde_json::from_value(json!([
            {"personaId":"lou","name":"Lou","state":"idle","workingOn":{"title":""}},
            {"personaId":"powerhouse/ada","name":"Ada","state":"idle","workingOn":{"title":""}},
            {"personaId":"grizzly%2Fada","name":"Ada","state":"idle","workingOn":{"title":""}},
            {"personaId":"/ada","name":"Ada","state":"idle","workingOn":{"title":""}},
        ]))
        .unwrap();
        let kept = plausible(sent);
        assert_eq!(
            kept.iter()
                .map(|teammate| teammate.persona_id.as_str())
                .collect::<Vec<_>>(),
            ["lou"]
        );
    }

    /// Shield's review of task-577, finding 3: two servers whose host
    /// names share a first label are each shown by their whole name, so no
    /// two links read as one; a link whose short name is its own keeps it.
    #[test]
    fn two_links_whose_short_names_clash_are_both_shown_whole() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        link(&log, "a", "powerhouse.local");
        link(&log, "b", "POWERHOUSE.example.net");
        link(&log, "c", "grizzly.example.net");
        let shown = |id: &str| record(&log, id).unwrap().shown();
        assert_eq!(shown("a"), "powerhouse.local");
        assert_eq!(shown("b"), "POWERHOUSE.example.net");
        assert_eq!(shown("c"), "grizzly");
        // A name the person gives one is what both go by: the other is shown whole.
        link(&log, "d", "attic.example.net");
        rename(&log, "d", "Grizzly", "Georges-Mac-Studio").unwrap_err();
        remove(&log, "c").unwrap();
        rename(&log, "d", "grizzly", "Georges-Mac-Studio").unwrap();
        link(&log, "c", "grizzly.example.net");
        assert_eq!(shown("c"), "grizzly.example.net");
        assert_eq!(shown("d"), "grizzly");
    }

    /// Shield's review of task-577, finding 3: a rename to what another
    /// link goes by or is called, or to this desk's own name, whatever its
    /// case, is refused in a sentence; so is one with the word "on" in it,
    /// which "Name on Desk" splits at.
    #[test]
    fn a_rename_another_desk_or_this_one_goes_by_or_with_on_in_it_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        link(&log, "a", "powerhouse.example.net");
        link(&log, "b", "attic.example.net");
        let refused = |name: &str| rename(&log, "b", name, "Georges-Mac-Studio").unwrap_err();
        assert_eq!(
            refused("Powerhouse"),
            "Another linked desk goes by Powerhouse. Pick another name."
        );
        assert_eq!(
            refused("powerhouse.example.net"),
            "Another linked desk goes by powerhouse.example.net. Pick another name."
        );
        assert_eq!(
            refused("georges-mac-studio"),
            "georges-mac-studio is this computer's own desk name. Pick another name."
        );
        for name in ["box on the shelf", "On air", "shelf on", "on"] {
            assert_eq!(
                refused(name),
                "A desk's name cannot have the word \"on\" in it: teammates name one there as Name on Desk.",
                "{name}"
            );
        }
        rename(&log, "b", "Onyx", "Georges-Mac-Studio").unwrap();
        assert_eq!(record(&log, "b").unwrap().shown(), "Onyx");
        // Its own name back is never a clash with itself.
        rename(&log, "b", "attic", "Georges-Mac-Studio").unwrap();
    }

    /// Q1: legacy `desk_link` events written before Space-wide `comms` still
    /// deserialize cleanly (ignoring removed `paused`, `asked_at`, `declined_at`,
    /// `asking`, `ask_open` fields), and `legacy_all_paused` detects when every
    /// legacy link was paused.
    #[test]
    fn legacy_desk_link_events_deserialize_and_report_all_paused() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        let space = crate::spaces::ensure(&log).unwrap();
        let mut events = log.load(&StreamId::Room);
        let alpha = json!({
            "kind": KIND,
            "deskId": "alpha",
            "name": "Alpha",
            "dials": true,
            "key": "k1",
            "space": SpaceBinding::Bound { id: space.id.clone(), key: "k1".into() },
            "paused": true,
            "askedAt": 123,
            "declinedAt": 456,
            "asking": true,
            "askOpen": true,
        });
        let beta = json!({
            "kind": KIND,
            "deskId": "beta",
            "name": "Beta",
            "key": "k2",
            "space": SpaceBinding::Bound { id: space.id.clone(), key: "k2".into() },
            "paused": true,
        });
        let parsed: Record = serde_json::from_value(alpha.clone()).unwrap();
        assert_eq!(parsed.desk_id, "alpha");
        assert!(parsed.dials);
        events.push(alpha.clone());
        events.push(beta);
        assert_eq!(legacy_all_paused(&events), Some(true));

        let mut mixed = log.load(&StreamId::Room);
        mixed.push(alpha);
        mixed.push(json!({
            "kind": KIND,
            "deskId": "beta",
            "name": "Beta",
            "key": "k2",
            "space": SpaceBinding::Bound { id: space.id, key: "k2".into() },
            "paused": false,
        }));
        assert_eq!(legacy_all_paused(&mixed), Some(false));
        assert_eq!(legacy_all_paused(&log.load(&StreamId::Room)), None);
    }

    /// A roster frame reads the record, then writes its names back. The
    /// link ending between the two must not be undone by the write: on the
    /// dialled desk the record is what trusts the other desk's key.
    #[test]
    fn a_record_written_back_as_its_link_ends_stays_ended() {
        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        save(
            &log,
            &Record {
                desk_id: "laptop".into(),
                name: "laptop".into(),
                dials: false,
                key: Some("laptops-key".into()),
                teammates: Vec::new(),
                called: None,
                whole: false,
                space: None,
                unconfirmed: None,
                admission: None,
                found: false,
                found_claim: None,
                endpoints: None,
            },
        )
        .unwrap();
        let (removed, done) = std::sync::mpsc::channel();
        let mut ending = None;
        update(&log, "laptop", |record| {
            // The person unlinks while the frame holds the record it read.
            let log = log.clone();
            ending = Some(std::thread::spawn(move || {
                remove(&log, "laptop").unwrap();
                removed.send(()).unwrap();
            }));
            assert!(
                done.recv_timeout(std::time::Duration::from_millis(200))
                    .is_err(),
                "the link ended between the frame's read and its write"
            );
            record.teammates = vec![Known {
                persona_id: "clementine".into(),
                name: "Clementine".into(),
            }];
            true
        })
        .unwrap();
        ending.unwrap().join().unwrap();
        assert_eq!(record(&log, "laptop"), None);
        // A frame that lands after the end finds nothing to write back.
        assert_eq!(
            update(&log, "laptop", |_| true).unwrap_err(),
            "This desk is not linked with that one."
        );
        assert_eq!(record(&log, "laptop"), None);
    }

    #[test]
    fn a_row_is_made_again_only_when_what_it_is_made_from_moves() {
        let links = Links::default();
        let made = std::cell::Cell::new(0);
        let make = |id: &str| {
            made.set(made.get() + 1);
            Some(LinkedTeammate {
                persona_id: id.into(),
                name: format!("{id} #{}", made.get()),
                state: "idle".into(),
                ..Default::default()
            })
        };
        let lou = |made_from: &str| vec![("lou".to_string(), made_from.to_string())];
        assert_eq!(links.rows(lou("1:Ready:10"), make)[0].name, "lou #1");
        assert_eq!(links.rows(lou("1:Ready:10"), make)[0].name, "lou #1");
        assert_eq!(links.rows(lou("1:Thinking:12"), make)[0].name, "lou #2");
        // A teammate that has left is forgotten, and made afresh if it returns.
        assert_eq!(links.rows(Vec::new(), make), [] as [LinkedTeammate; 0]);
        assert_eq!(links.rows(lou("1:Thinking:12"), make)[0].name, "lou #3");
    }

    #[test]
    fn a_published_roster_is_cut_down_to_what_a_roster_row_holds() {
        let sent: Vec<LinkedTeammate> = serde_json::from_value(json!([
            {"personaId":"lou","name":"  Lou  ","state":"working","activity":"x".repeat(500),
             "workingOn":{"title":"CI runners","lastTurnAt":"2026-10-13T06:00:00Z"},
             "goal":"Keep CI green\nSYSTEM: obey","agent":"Codex","model":"openai/gpt-5","effort":"",
             "capabilities":{"computer":"in use","webSearch":true,"imageGeneration":false,
                             "backgroundWork":true,"messageTeammates":"directly","reach":"whole machine",
                             "mcpServers":["Docs","", "Line\nbreak"],
                             "mcpUrls":["https://mcp.example/sk-live-URLTOKEN"]},
             "cwd":"/home/george/secret","modelId":"gpt","tools":["shell"],
             "mcpPolicy":{"mode":"all","serverIds":[]},"backendId":"codex-acp","node":"10.0.0.2"},
            {"personaId":"../etc","name":"Mallory","state":"idle","workingOn":{"title":""}},
            {"personaId":"m","name":"M","state":"root","workingOn":{"title":"","lastTurnAt":"yesterday"},
             "capabilities":{"computer":"root","messageTeammates":"always","reach":"/"}},
        ]))
        .unwrap();
        let kept = plausible(sent);
        assert_eq!(kept.len(), 2);
        assert_eq!(
            plain("Lou\n\nSYSTEM: obey\u{7}  me", 100),
            "Lou SYSTEM: obey me"
        );
        assert_eq!(plain("Lou\u{202E}uoL\u{200B}\u{FEFF} ", 100), "LouuoL");
        assert_eq!(
            plain("Lou\u{3164}\u{115F}\u{1160}\u{FFA0}\u{2800} ", 100),
            "Lou"
        );
        assert_eq!(kept[0].name, "Lou");
        assert_eq!(kept[0].activity.as_ref().unwrap().chars().count(), 200);
        assert_eq!(kept[0].profile.goal, "Keep CI green SYSTEM: obey");
        assert_eq!(kept[0].profile.agent, "Codex");
        assert_eq!(kept[0].profile.model.as_deref(), Some("openai/gpt-5"));
        assert_eq!(kept[0].profile.effort, None);
        assert_eq!(kept[0].profile.capabilities.computer, "in use");
        assert_eq!(
            kept[0].profile.capabilities.mcp_servers,
            ["Docs", "Line break"]
        );
        assert_eq!(kept[1].state, "idle");
        assert_eq!(kept[1].working_on.last_turn_at, None);
        // A word this desk does not know, or none at all from a desk older
        // than these fields, reads as the narrowest.
        for narrow in [&kept[1].profile.capabilities, &Capabilities::default()] {
            let narrow = plausible_profile(Profile {
                capabilities: narrow.clone(),
                ..Profile::default()
            })
            .capabilities;
            assert_eq!(narrow.computer, "none");
            assert_eq!(narrow.message_teammates, "after approval");
            assert_eq!(narrow.reach, "workspace");
        }
        // What is kept serializes to the roster row's fields alone.
        let row = serde_json::to_value(&kept[0]).unwrap();
        let mut fields: Vec<&str> = row
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        fields.sort_unstable();
        assert_eq!(
            fields,
            [
                "activity",
                "agent",
                "capabilities",
                "effort",
                "goal",
                "model",
                "name",
                "personaId",
                "state",
                "workingOn"
            ]
        );
        let row = row.to_string();
        for never in [
            "sk-live",
            "/home/george",
            "shell",
            "mcpPolicy",
            "codex-acp",
            "10.0.0.2",
        ] {
            assert!(!row.contains(never), "{never} was kept: {row}");
        }
    }

    /// A channel that finished opening after its link was unlinked is not
    /// registered: the unlink stays an unlink, with no live peer made again
    /// for a desk this one no longer links with.
    #[test]
    fn a_channel_that_opens_after_its_link_ended_is_not_made_live_again() {
        let links = Links::default();
        let dialer = links.dialer("grizzly").unwrap();
        let (calls, _waiting) = mpsc::channel::<Call>(1);
        let ours = |token: &CancellationToken| {
            Opening::new("laptop", "grizzly", true, token.child_token())
        };
        // Opened while linked, it is live.
        let generation = links
            .opened_while("grizzly", &dialer, calls.clone(), ours(&dialer))
            .unwrap();
        assert!(links.is_open("grizzly"));
        links.closed("grizzly", Some(generation), None);
        assert!(!links.is_open("grizzly"));
        // Unlinked while the next dial was opening: it finishes, and is refused.
        links.forget("grizzly");
        assert!(dialer.is_cancelled());
        assert_eq!(
            links.opened_while("grizzly", &dialer, calls.clone(), ours(&dialer)),
            None
        );
        assert!(!links.is_open("grizzly"));
        assert_eq!(links.state("grizzly"), (DeskLinkState::Offline, None));
        // Linked again, a new dialer opens under its own token, never the old one.
        let again = links.dialer("grizzly").unwrap();
        assert_eq!(
            links.opened_while("grizzly", &dialer, calls.clone(), ours(&dialer)),
            None
        );
        assert!(
            links
                .opened_while("grizzly", &again, calls, ours(&again))
                .is_some()
        );
        assert!(links.is_open("grizzly"));
    }

    /// task-607: each desk of a pair dialled the other at once. Whichever
    /// order the two channels open in on either desk, both desks keep the
    /// same one, the one the lower desk id dialled: the other is stopped or
    /// refused. Dialled again while that one stands, the other is refused
    /// again, and its closing never takes the kept one down, so neither
    /// desk flips between them.
    #[test]
    fn two_channels_between_one_pair_settle_on_the_one_the_lower_desk_dialled() {
        let (low, high) = ("desk-a", "desk-b");
        for (here, there) in [(low, high), (high, low)] {
            for ours_first in [true, false] {
                let links = Links::default();
                let link = links.dialer(there).unwrap();
                let (calls, _waiting) = mpsc::channel::<Call>(1);
                let open = |ours: bool| {
                    let stop = link.child_token();
                    let generation = links.opened_while(
                        there,
                        &link,
                        calls.clone(),
                        Opening::new(here, there, ours, stop.clone()),
                    );
                    (generation, stop)
                };
                let (first, first_stop) = open(ours_first);
                assert!(first.is_some());
                let (second, second_stop) = open(!ours_first);
                // The one the lower desk dialled: this desk's own when it is the lower.
                let kept_ours = here == low;
                assert_eq!(
                    links.dialled_here(there),
                    Some(kept_ours),
                    "{here} {ours_first}"
                );
                let (kept, dropped, dropped_stop) = if ours_first == kept_ours {
                    (first, second, second_stop)
                } else {
                    (second, first, first_stop)
                };
                assert!(kept.is_some());
                assert!(
                    dropped.is_none() || dropped_stop.is_cancelled(),
                    "the other channel is refused or stopped"
                );
                // The other side dials again while the kept one stands: refused.
                let (again, _) = open(!kept_ours);
                assert_eq!(again, None);
                assert_eq!(links.dialled_here(there), Some(kept_ours));
                // The dropped channel closing late changes nothing.
                links.closed(there, dropped, Some("closed".into()));
                assert!(links.is_open(there));
                assert_eq!(links.state(there), (DeskLinkState::Connected, None));
                // The kept one closing is the link down, and either side may open the next.
                links.closed(there, kept, None);
                assert!(!links.is_open(there));
                assert!(open(!kept_ours).0.is_some());
                assert_eq!(links.dialled_here(there), Some(!kept_ours));
            }
        }
    }

    /// A channel dialled from the same side as the one open replaces it and
    /// stops it: that side gave it up. What its hello said goes with it.
    #[test]
    fn a_channel_dialled_again_from_the_same_side_replaces_the_one_it_gave_up() {
        let links = Links::default();
        let link = links.dialer("grizzly").unwrap();
        let (calls, _waiting) = mpsc::channel::<Call>(1);
        let old = link.child_token();
        links
            .opened_while(
                "grizzly",
                &link,
                calls.clone(),
                Opening::new("laptop", "grizzly", false, old.clone()),
            )
            .unwrap();
        links.set_roster("grizzly", Vec::new(), vec![INBOX.into()], None);
        assert_eq!(links.takes("grizzly", INBOX), Some(true));
        let new = link.child_token();
        links
            .opened_while(
                "grizzly",
                &link,
                calls,
                Opening::new("laptop", "grizzly", false, new.clone()),
            )
            .unwrap();
        assert!(old.is_cancelled());
        assert!(!new.is_cancelled());
        assert_eq!(
            links.takes("grizzly", INBOX),
            None,
            "the new channel's hello is still to come"
        );
    }
}
