//! The room, folded out of its stream: who is on the team, how the room is
//! set, and which jobs will wake a teammate later.
//!
//! There is no roster table and no settings file. Everything the room
//! remembers is an event on [`StreamId::Room`], shaped `{kind, id, …}`, and
//! these functions are the whole of reading it back:
//!
//! - `persona` carries a teammate's record — the [`Persona`] fields beside the
//!   kind, `id` being the teammate's — and [`roster`] is every one of them
//!   that is neither deleted nor archived. An archived teammate's record
//!   stays, with `archivedAt` on it, and [`archived`] is those.
//! - `setting` carries one preference, `id` naming it and `value` holding it,
//!   and [`settings`] is those laid over the room's defaults.
//! - `schedule` carries a job — who to wake, when, with what prompt — and
//!   [`schedules`] is every one that is not deleted. The event's kind is
//!   always `schedule`; a loop is the job that carries `every`.
//!
//! - `exchange_pair` carries the durable queue and message brake for two
//!   teammates. `session::exchanges` owns its transitions.
//!
//! - `quiet_limit` says a teammate is held at its hourly limit on quiet
//!   turns, by an id of its own (`quiet-limit:<personaId>`).
//!   `session::inbox::limit` owns it.
//!
//! - `models` says the room's model choices changed where no other event
//!   shows it: a discovery refresh, a manual model id, a sign-in's account
//!   list. It carries no data. It always has the same id, so the stream
//!   folds it to one line, and a live session and the window each read the
//!   list again when it arrives.
//!
//! A delete is not a new kind: it is the same kind and id again with
//! `deleted: true`. The stream folds by id, so the tombstone is the last word
//! and a reader finds it instead of what it replaced — which is also what
//! makes a delete something a mirror can ship, rather than an absence it has
//! to notice.

use hotline_contract::{
    ImageSettings, Persona, ScheduleKind, ScheduledJob, SessionCheckpoint, SpendingSettings,
};
use hotline_store::log::{Log, StreamId};
use serde_json::{Map, Value, json};

/// What a setting means before anybody has set it. `hotline` is the built-in Hotline
/// Agent, which is what a new teammate runs on, and a chapter closes after
/// eight hours of quiet — a working day's gap, so yesterday's context does not
/// follow you into this morning. `enabledModels` is empty: a provider nobody
/// has filtered shows every model, because a missing filter is not an empty
/// one. `defaultModelId` and `lastModelId` stay out of this map: a desk that
/// has never named a model has no preference, not an empty string. Link
/// previews are on until the person turns them off.
fn defaults() -> Map<String, Value> {
    let mut settings = Map::new();
    settings.insert("defaultBackendId".into(), Value::from("hotline"));
    settings.insert(CHAPTER_IDLE_HOURS.into(), Value::from(8));
    settings.insert(INBOX_KEEP_DAYS.into(), Value::from(DEFAULT_KEEP_DAYS));
    settings.insert(
        QUIET_TURNS_PER_HOUR.into(),
        Value::from(DEFAULT_QUIET_TURNS),
    );
    settings.insert(LINK_PREVIEWS.into(), Value::Bool(true));
    settings.insert("mcpServers".into(), Value::Array(Vec::new()));
    settings.insert("enabledModels".into(), json!({}));
    settings.insert("images".into(), json!(ImageSettings::default()));
    settings.insert("spending".into(), json!(SpendingSettings::default()));
    settings
}

/// The person's accent (decision-42), a room setting so every window and the
/// phone draw the same one. Unset is mint, the default; the names are the
/// presets ui/src/tokens.css draws.
pub const ACCENT: &str = "accent";
pub const ACCENTS: [&str; 6] = ["mint", "teal", "sky", "iris", "orchid", "rose"];

/// Whether the desk reads the pages agents link to for a card, and fetches
/// their pictures and site icons. Off, the desk contacts no site for a
/// preview at all.
pub const LINK_PREVIEWS: &str = "linkPreviews";

/// The `linkPreviews` setting: on unless the person turned it off.
pub fn link_previews(log: &Log) -> bool {
    settings(log)
        .get(LINK_PREVIEWS)
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// Whether the desk reads models.dev while it runs, for the effort levels,
/// limits and prices of models newer than the build. Off, it reads only the
/// snapshot the build carries and contacts models.dev not at all. No screen
/// offers it: it is set with `settings.update` (`{"modelsDev": false}`).
pub const MODELS_DEV: &str = "modelsDev";

/// The `modelsDev` setting: on unless the person turned it off.
pub fn models_dev(log: &Log) -> bool {
    settings(log)
        .get(MODELS_DEV)
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

pub fn normalize_setting(key: &str, value: &Value) -> Result<Value, String> {
    if key == "mcpServers" && crate::mcp_servers::reserved_in(value).is_some() {
        return Err(crate::mcp_servers::RESERVED_NAME.to_string());
    }
    if key == "personName" {
        let name = value.as_str().ok_or("Your name must be text.")?.trim();
        if name.chars().count() > 100 || name.chars().any(char::is_control) {
            return Err("Your name must be at most 100 characters on one line.".into());
        }
        return Ok(json!(name));
    }
    if key == "webSearch" {
        return hotline_websearch::normalize_setting(value);
    }
    if key == LINK_PREVIEWS {
        return value
            .as_bool()
            .map(Value::Bool)
            .ok_or_else(|| "Link previews are on or off: true or false.".to_string());
    }
    if key == MODELS_DEV {
        return value
            .as_bool()
            .map(Value::Bool)
            .ok_or_else(|| "Reading models.dev is on or off: true or false.".to_string());
    }
    if key == ACCENT {
        let accent = value
            .as_str()
            .ok_or("The accent must be one of the presets' names.")?;
        return ACCENTS
            .contains(&accent)
            .then(|| json!(accent))
            .ok_or_else(|| {
                format!(
                    "{accent} is not an accent. Choose one of {}.",
                    ACCENTS.join(", ")
                )
            });
    }
    if key == CHAPTER_IDLE_HOURS {
        return value
            .as_i64()
            .filter(|hours| (1..=MAX_CHAPTER_IDLE_HOURS).contains(hours))
            .map(Value::from)
            .ok_or_else(|| {
                format!(
                    "A new chapter starts after a whole number of hours, from 1 to {MAX_CHAPTER_IDLE_HOURS}."
                )
            });
    }
    if key == INBOX_KEEP_DAYS {
        return value
            .as_i64()
            .filter(|days| (1..=MAX_KEEP_DAYS).contains(days))
            .map(Value::from)
            .ok_or_else(|| {
                format!(
                    "Closed messages are kept a whole number of days, from 1 to {MAX_KEEP_DAYS}."
                )
            });
    }
    if key == QUIET_TURNS_PER_HOUR {
        return value
            .as_i64()
            .filter(|turns| (1..=MAX_QUIET_TURNS).contains(turns))
            .map(Value::from)
            .ok_or_else(|| {
                format!("The times a teammate may work an hour without you are a whole number from 1 to {MAX_QUIET_TURNS}.")
            });
    }
    if key == ARCHIVE_AFTER_DAYS {
        return value
            .as_i64()
            .filter(|days| (1..=MAX_ARCHIVE_AFTER_DAYS).contains(days))
            .map(Value::from)
            .ok_or_else(|| {
                format!(
                    "A teammate is archived after a whole number of days, from 1 to {MAX_ARCHIVE_AFTER_DAYS}. Clear the setting for never."
                )
            });
    }
    if matches!(key, "images" | "spending") && !value.is_object() {
        return Err(format!("The {key} setting must be an object."));
    }
    match key {
        "images" => {
            let settings: ImageSettings = serde_json::from_value(value.clone()).map_err(|_| {
                "Images settings must be an object with optional provider and model strings."
                    .to_string()
            })?;
            for (name, selection) in [
                ("provider", settings.provider.as_deref()),
                ("model", settings.model.as_deref()),
            ] {
                if selection.is_some_and(|selection| selection.trim().is_empty()) {
                    return Err(format!("The images {name} must not be blank."));
                }
            }
            Ok(json!(settings))
        }
        "spending" => {
            let settings: SpendingSettings =
                serde_json::from_value(value.clone()).map_err(|_| {
                    "Spending settings must give chat, voice and images budgets, each with optional numeric dayUsd and monthUsd limits."
                        .to_string()
                })?;
            settings.validate()?;
            Ok(json!(settings))
        }
        "pinnedTeammates" => {
            let unique = unique_ids(value, "Pinned teammates")?;
            if unique.len() > MAX_PINS {
                return Err(too_many_pins());
            }
            Ok(json!(unique))
        }
        TEAM_ORDER => Ok(json!(unique_ids(value, "The team's order")?)),
        _ => Ok(value.clone()),
    }
}

/// After how many quiet hours a teammate's conversation starts a new chapter
/// (`chapterIdleHours`): eight until the person changes it, and never more
/// than two weeks, the same bounds the chapter rule clamps a stored value to.
pub const CHAPTER_IDLE_HOURS: &str = "chapterIdleHours";
pub const MAX_CHAPTER_IDLE_HOURS: i64 = 14 * 24;

/// How many days a message between teammates is kept once it has closed,
/// before Hotline removes it from the inbox (`inboxKeepDays`, the person's to
/// change in Settings): [`DEFAULT_KEEP_DAYS`] until they do, at most
/// [`MAX_KEEP_DAYS`].
pub const INBOX_KEEP_DAYS: &str = "inboxKeepDays";
pub const DEFAULT_KEEP_DAYS: i64 = 30;
pub const MAX_KEEP_DAYS: i64 = 3650;

/// How many quiet turns a teammate may begin in an hour before it is paused
/// with a card (`quietTurnsPerHour`, the person's to change in Settings):
/// [`DEFAULT_QUIET_TURNS`] until they do, at most [`MAX_QUIET_TURNS`]. The
/// default is a placeholder until desks say how many a teammate needs.
pub const QUIET_TURNS_PER_HOUR: &str = "quietTurnsPerHour";
pub const DEFAULT_QUIET_TURNS: i64 = 20;
pub const MAX_QUIET_TURNS: i64 = 1000;

/// After how many days with nothing said or done a teammate is archived by
/// the desk itself (`archiveAfterDays`, the person's to choose in Settings).
/// Unset is never, the default; at most [`MAX_ARCHIVE_AFTER_DAYS`].
pub const ARCHIVE_AFTER_DAYS: &str = "archiveAfterDays";
pub const MAX_ARCHIVE_AFTER_DAYS: i64 = 3650;

/// The days of quiet after which a teammate is archived, or none for never.
pub fn archive_after_days(log: &Log) -> Option<i64> {
    settings(log)
        .get(ARCHIVE_AFTER_DAYS)
        .and_then(Value::as_i64)
        .filter(|days| (1..=MAX_ARCHIVE_AFTER_DAYS).contains(days))
}

/// A setting that is a list of teammate ids, each once, in the order given.
fn unique_ids<'a>(value: &'a Value, what: &str) -> Result<Vec<&'a str>, String> {
    let ids = value
        .as_array()
        .and_then(|ids| ids.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
        .filter(|ids| ids.iter().all(|id| !id.is_empty()))
        .ok_or_else(|| format!("{what} must be a list of teammate ids."))?;
    let mut unique: Vec<&str> = Vec::new();
    for id in ids {
        if !unique.contains(&id) {
            unique.push(id);
        }
    }
    Ok(unique)
}

/// How many teammates a desk can pin. Three faces fit a phone's header and
/// the desktop rail's width, and a fourth would stop being a favourite.
pub const MAX_PINS: usize = 3;

pub fn too_many_pins() -> String {
    format!("A desk pins up to {MAX_PINS} teammates. Unpin one first.")
}

/// The pinned teammates, in order, out of the `pinnedTeammates` setting's
/// stored value, read as [`settled_order`] reads and cut at three, so a
/// stored list that runs long still reads as pins that can be shown.
pub fn settled_pins(value: Option<&Value>, team: &[Persona]) -> Vec<String> {
    let mut pins = settled_order(value, team);
    pins.truncate(MAX_PINS);
    pins
}

/// The setting holding the desk's own order of its team: the teammates
/// the person has put in place, first to last. A teammate it does not name
/// has no place yet, and the window lists it after those that have one.
pub const TEAM_ORDER: &str = "teamOrder";

/// A stored list of teammate ids, read leniently and settled against who is
/// on the team, so a list that names a teammate who is gone or repeats one
/// (an older or hand-edited stream) still reads as one that can be shown.
pub fn settled_order(value: Option<&Value>, team: &[Persona]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for id in value.and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = id.as_str() else { continue };
        if team.iter().any(|persona| persona.id == id) && !ids.iter().any(|known| known == id) {
            ids.push(id.to_string());
        }
    }
    ids
}

/// The desk's order of its team, as it stands.
pub fn team_order(log: &Log) -> Vec<String> {
    let events = log.load(&StreamId::Room);
    settled_order(
        settings_from_events(&events).get(TEAM_ORDER),
        &personas(&events),
    )
}

/// The desk's pinned teammates, in the order they sit.
pub fn pinned_teammates(log: &Log) -> Vec<String> {
    let events = log.load(&StreamId::Room);
    settled_pins(
        settings_from_events(&events).get("pinnedTeammates"),
        &personas(&events),
    )
}

/// The setting naming the desk's lead: one teammate's id.
pub const TEAM_LEAD: &str = "teamLead";

/// The lead out of the `teamLead` setting's stored value, if it names
/// somebody still on the team.
pub fn settled_lead(value: Option<&Value>, team: &[Persona]) -> Option<String> {
    let id = value?.as_str()?;
    team.iter()
        .any(|persona| persona.id == id)
        .then(|| id.to_string())
}

/// The desk's lead.
pub fn team_lead(log: &Log) -> Option<String> {
    let events = log.load(&StreamId::Room);
    settled_lead(
        settings_from_events(&events).get(TEAM_LEAD),
        &personas(&events),
    )
}

/// Writes the lead the team implies, and answers it.
///
/// A lead who has left is cleared, and a desk with exactly one teammate and
/// no lead makes that one lead: so the first teammate leads, a desk upgraded
/// with one teammate gets its lead, and deleting down to one leaves that one
/// leading. Among two or more nobody is picked; that is the person's choice.
/// Nothing is written when the stored value already says it.
pub fn settle_lead(log: &Log) -> Result<Option<String>, String> {
    let events = log.load(&StreamId::Room);
    let team = personas(&events);
    let stored = settings_from_events(&events).remove(TEAM_LEAD);
    let lead = settled_lead(stored.as_ref(), &team).or_else(|| match team.as_slice() {
        [only] => Some(only.id.clone()),
        _ => None,
    });
    if stored.as_ref().and_then(Value::as_str) != lead.as_deref() {
        write_lead(log, lead.as_deref())?;
    }
    Ok(lead)
}

/// The `teamLead` setting set to `id`, or deleted when there is none.
pub fn write_lead(log: &Log, id: Option<&str>) -> Result<(), String> {
    let event = match id {
        Some(id) => json!({ "kind": "setting", "id": TEAM_LEAD, "value": id }),
        None => json!({ "kind": "setting", "id": TEAM_LEAD, "deleted": true }),
    };
    log.append(&StreamId::Room, &event)
        .map(|_| ())
        .map_err(|error| format!("The room's stream could not be written: {error}."))
}

/// The one id every `models` event shares.
pub const MODELS_CHANGED: &str = "models-changed";

/// Tells the room its model choices changed. A failed write only costs the
/// prompt update: the list is read fresh on the next start either way.
pub fn models_changed(log: &Log) {
    let _ = log.append(
        &StreamId::Room,
        &room_event(
            "models",
            json!({
                "id": MODELS_CHANGED,
                "ts": chrono::Utc::now().timestamp_millis(),
            }),
        ),
    );
}

/// Whether a room event can change which models Hotline Agent offers: a
/// connection added, revoked or removed, the "Models shown" filter, or the
/// `models` event itself.
pub fn changes_models(event: &Value) -> bool {
    is_kind(event, "credential")
        || is_kind(event, "models")
        || (is_kind(event, "setting")
            && event.get("id").and_then(Value::as_str) == Some("enabledModels"))
}

fn is_kind(event: &Value, kind: &str) -> bool {
    event.get("kind").and_then(Value::as_str) == Some(kind)
}

fn is_deleted(event: &Value) -> bool {
    event.get("deleted").and_then(Value::as_bool) == Some(true)
}

/// A room event with `kind` as the first key.
///
/// serde_json preserves insert order, so putting `kind` on after the body's
/// fields would leave it last, and a reader of the raw file would not see
/// the field a fold discriminates on first.
pub fn room_event(kind: &str, body: Value) -> Value {
    let Value::Object(fields) = body else {
        unreachable!("a room event is an object");
    };
    let mut event = serde_json::Map::new();
    event.insert("kind".into(), Value::from(kind));
    for (key, value) in fields {
        if key != "kind" {
            event.insert(key, value);
        }
    }
    Value::Object(event)
}

/// The team, in the order its teammates first appeared on the stream.
///
/// An event that does not read as a `Persona` is skipped rather than fatal: a
/// line a newer build wrote, or one a half-written record left behind, costs
/// its own teammate and not the whole roster. A record whose `id` is empty is
/// one of those: an id with no characters in it cannot name the files that
/// hold a tape, so a teammate that has one could never be opened at all.
/// Read in place: the room's fold is cached, and the watches that ask this
/// every few seconds for every teammate would otherwise copy every line the
/// room holds each time.
///
/// An archived teammate is not on the team: everything that asks who is
/// here — a session starting, a job firing, a colleague sending, a roster a
/// client draws — reads this and so finds nobody by that id. Its record is
/// read through [`archived`].
pub fn roster(log: &Log) -> Vec<Persona> {
    log.read(&StreamId::Room, personas)
}

pub fn personas(events: &[Value]) -> Vec<Persona> {
    kept_personas(events)
        .into_iter()
        .filter(|persona| persona.archived_at.is_none())
        .collect()
}

/// The archived teammates, in the order they first appeared on the stream.
pub fn archived(log: &Log) -> Vec<Persona> {
    log.read(&StreamId::Room, archived_personas)
}

pub fn archived_personas(events: &[Value]) -> Vec<Persona> {
    kept_personas(events)
        .into_iter()
        .filter(|persona| persona.archived_at.is_some())
        .collect()
}

/// What a command about an archived teammate is refused with.
pub fn archived_words(name: &str) -> String {
    format!(
        "{name} is archived. Restore it from Archived, at the foot of the team list, to use it again."
    )
}

/// Every teammate the room keeps a record of, on the team or archived.
fn kept_personas(events: &[Value]) -> Vec<Persona> {
    events
        .iter()
        .filter(|event| is_kind(event, "persona") && !is_deleted(event))
        .filter_map(|event| Persona::from_record(event).ok())
        .filter(|persona| !persona.id.is_empty())
        .collect()
}

/// Whether a teammate has ever been made in this room, whether or not one
/// is left. Deleting a teammate writes a `persona` tombstone, and the fold
/// keeps it in the teammate's place, so the stream still says one was here:
/// that is how the room knows it has been set up without storing that it was.
pub fn has_had_a_teammate(events: &[Value]) -> bool {
    events.iter().any(|event| {
        is_kind(event, "persona")
            && event
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.is_empty())
    })
}

/// Every setting the room has, the ones nobody set included.
///
/// A deleted setting is not an override, so its default stands again — which
/// is what "delete" means to somebody clearing a preference.
pub fn settings(log: &Log) -> Map<String, Value> {
    settings_from_events(&log.load(&StreamId::Room))
}

/// Whether the owner has set `key`, as opposed to it standing at its default.
pub fn is_set(log: &Log, key: &str) -> bool {
    log.load(&StreamId::Room).iter().any(|event| {
        is_kind(event, "setting")
            && !is_deleted(event)
            && event.get("id").and_then(Value::as_str) == Some(key)
    })
}

/// The value the owner set for `key`, or `None` while it stands at its
/// default: what a Space's value for the key is compared with.
pub fn set_value(log: &Log, key: &str) -> Option<Value> {
    log.load(&StreamId::Room)
        .into_iter()
        .find(|event| {
            is_kind(event, "setting") && event.get("id").and_then(Value::as_str) == Some(key)
        })
        .filter(|event| !is_deleted(event))
        .and_then(|event| event.get("value").cloned())
}

pub fn try_settings(log: &Log) -> Result<Map<String, Value>, String> {
    let events = log.try_load_strict(&StreamId::Room).map_err(|_| {
        "The room's settings could not be safely read. Images and spending are unavailable."
            .to_string()
    })?;
    if events.iter().any(|event| {
        matches!(
            event.get("id").and_then(Value::as_str),
            Some("images" | "spending")
        ) && !is_kind(event, "setting")
    }) {
        return Err("An image or spending setting has an invalid event kind.".into());
    }
    Ok(settings_from_events(&events))
}

/// Settings no feature reads any more, left on old rooms' streams and
/// skipped on read: `cookieOffers` switched the desk's own cookie offers,
/// which are gone, since a teammate asks for a sign-in instead.
const RETIRED: [&str; 1] = ["cookieOffers"];

pub fn settings_from_events(events: &[Value]) -> Map<String, Value> {
    let mut settings = defaults();
    for event in events {
        if !is_kind(event, "setting") || is_deleted(event) {
            continue;
        }
        let Some(key) = event.get("id").and_then(Value::as_str) else {
            continue;
        };
        if RETIRED.contains(&key) {
            continue;
        }
        let value = event.get("value").cloned().unwrap_or(Value::Null);
        let value = normalize_setting(key, &value).unwrap_or(value);
        settings.insert(key.to_string(), value);
    }
    // The raw list is what was stored; a half-written entry costs that
    // entry on the way out, so a teammate never sees a server that cannot
    // be started.
    let normalised = crate::mcp_servers::normalize_servers(
        settings
            .get("mcpServers")
            .unwrap_or(&Value::Array(Vec::new())),
    );
    settings.insert("mcpServers".into(), Value::Array(normalised));
    settings
}

/// The jobs still waiting to fire, soonest first: neither deleted nor ended.
///
/// The event's `kind` is always `schedule` — that is the stream's kind, and
/// overwriting a job's own `kind` is what lets a loop share the kind with a
/// one-shot. A loop is recovered from `every` being present, a calendar loop
/// included, which carries a daily `every` beside its `calendar`. An event that
/// does not read as a job is skipped rather than fatal, the same as a
/// teammate that does not read as a persona.
pub fn schedules(log: &Log) -> Vec<ScheduledJob> {
    jobs(&log.load(&StreamId::Room))
        .into_iter()
        .filter(|job| job.ended_at.is_none())
        .collect()
}

/// Every job not deleted, ended ones included, soonest first: an ended job's
/// thread stays readable, so it is still listed.
pub fn all_jobs(log: &Log) -> Vec<ScheduledJob> {
    jobs(&log.load(&StreamId::Room))
}

pub fn jobs(events: &[Value]) -> Vec<ScheduledJob> {
    let mut jobs: Vec<ScheduledJob> = events
        .iter()
        .filter(|event| is_kind(event, "schedule") && !is_deleted(event))
        .filter_map(job_from_event)
        .collect();
    jobs.sort_by(|a, b| a.next_at.cmp(&b.next_at).then(a.id.cmp(&b.id)));
    jobs
}

/// One teammate's jobs, ended ones included, soonest first, for a reader
/// that will take the answer as the whole truth: `None` when the room holds no living teammate
/// by that id, and an error when the room could not be read. Neither may
/// come back looking like a teammate with nothing scheduled.
pub fn teammate_schedules(
    log: &Log,
    persona_id: &str,
) -> Result<Option<Vec<ScheduledJob>>, String> {
    let events = log
        .try_load(&StreamId::Room)
        .map_err(|error| format!("The room's stream could not be read: {error}."))?;
    if personas(&events)
        .iter()
        .all(|persona| persona.id != persona_id)
    {
        return Ok(None);
    }
    Ok(Some(
        jobs(&events)
            .into_iter()
            .filter(|job| job.persona_id == persona_id)
            .collect(),
    ))
}

/// A job event is the job's record with the stream kind beside it. The job's
/// own kind is not written as `kind` — that slot is the stream's — and is
/// recovered on the way back from `every`.
pub fn append_schedule(log: &Log, job: &ScheduledJob) -> Result<(), String> {
    log.append(&StreamId::Room, &event_of(job))
        .map(|_| ())
        .map_err(|error| format!("The room's stream could not be written: {error}."))
}

/// The tombstone is the same kind and id again, so the fold finds it instead
/// of the job and a mirror has a line to ship rather than an absence to
/// notice.
pub fn tombstone_schedule(log: &Log, id: &str) -> Result<(), String> {
    log.append(
        &StreamId::Room,
        &json!({"kind": "schedule", "id": id, "deleted": true}),
    )
    .map(|_| ())
    .map_err(|error| format!("The room's stream could not be written: {error}."))
}

fn event_of(job: &ScheduledJob) -> Value {
    room_event(
        "schedule",
        serde_json::to_value(job).expect("a job serializes as JSON"),
    )
}

fn job_from_event(event: &Value) -> Option<ScheduledJob> {
    let id = event.get("id")?.as_str()?.to_string();
    let persona_id = event.get("personaId")?.as_str()?.to_string();
    let prompt = event.get("prompt")?.as_str()?.to_string();
    if id.is_empty() || persona_id.is_empty() || prompt.trim().is_empty() {
        return None;
    }
    Some(ScheduledJob {
        id,
        persona_id,
        kind: if event.get("every").and_then(Value::as_i64).is_some() {
            ScheduleKind::Loop
        } else {
            ScheduleKind::Schedule
        },
        when: event.get("when").and_then(Value::as_i64),
        every: event.get("every").and_then(Value::as_i64),
        // A calendar this build cannot read, written by a newer one, leaves
        // the loop its daily `every`: a loop that still runs, once a day.
        calendar: event
            .get("calendar")
            .and_then(|calendar| serde_json::from_value(calendar.clone()).ok()),
        prompt,
        quiet: event
            .get("quiet")
            .and_then(Value::as_bool)
            .filter(|quiet| *quiet),
        reminder: event
            .get("reminder")
            .and_then(Value::as_bool)
            .filter(|reminder| *reminder),
        goal: event
            .get("goal")
            .and_then(Value::as_str)
            .map(str::to_string),
        until: event.get("until").and_then(Value::as_i64),
        times: event
            .get("times")
            .and_then(Value::as_u64)
            .and_then(|times| u32::try_from(times).ok()),
        without: event.get("without").map(without_of),
        dispatching: event.get("dispatching").map(|v| v.as_i64().unwrap_or(0)),
        paused_on_move: event
            .get("pausedOnMove")
            .map(|v| v.as_bool().unwrap_or(true)),
        operator_created: event
            .get("operatorCreated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        next_at: event.get("nextAt")?.as_i64()?,
        created_at: event.get("createdAt")?.as_i64()?,
        last_post: event
            .get("lastPost")
            .and_then(|post| serde_json::from_value(post.clone()).ok()),
        ended_at: event.get("endedAt").and_then(Value::as_i64),
        awaiting: event
            .get("awaiting")
            .and_then(|whom| serde_json::from_value(whom.clone()).ok()),
        from_item: event
            .get("fromItem")
            .and_then(Value::as_str)
            .map(str::to_string),
        final_firing: event.get("finalFiring").and_then(Value::as_i64),
        skipped: event
            .get("skipped")
            .and_then(|skipped| serde_json::from_value(skipped.clone()).ok()),
    })
}

/// What a job was narrowed by. A list this desk cannot read, written by a
/// newer one with an ability it does not know, leaves every ability out:
/// a narrowing it misread must not become a job with more than it was given.
fn without_of(value: &Value) -> Vec<hotline_contract::Ability> {
    use hotline_contract::Ability;
    serde_json::from_value(value.clone())
        .unwrap_or_else(|_| vec![Ability::Computer, Ability::Folders, Ability::McpServers])
}

/// What has been brought over to a teammate's computer from the host's
/// browsers: the latest `cookie-imports` event for that teammate, whole,
/// since the stream folds by teammate and a line carrying one import would
/// leave the fold holding one import. Nothing recorded is an empty list.
pub fn cookie_imports(log: &Log, persona_id: &str) -> Vec<hotline_contract::CookieImport> {
    log.read(&StreamId::Room, |events| {
        events
            .iter()
            .filter(|event| is_kind(event, "cookie-imports"))
            .filter(|event| event.get("personaId").and_then(Value::as_str) == Some(persona_id))
            .filter_map(|event| {
                serde_json::from_value::<Vec<hotline_contract::CookieImport>>(
                    event.get("imports").cloned().unwrap_or(Value::Null),
                )
                .ok()
            })
            .next_back()
    })
    .unwrap_or_default()
}

/// Folds one import into the record: the same browser and profile again
/// keeps one entry, with its sites the union — a site brought over twice
/// carries the latest count — and its time the latest; another browser or
/// profile is another entry.
pub fn merge_cookie_import(
    imports: &mut Vec<hotline_contract::CookieImport>,
    import: hotline_contract::CookieImport,
) {
    if let Some(earlier) = imports.iter_mut().find(|earlier| {
        earlier.browser_id == import.browser_id && earlier.profile_id == import.profile_id
    }) {
        for site in import.sites {
            match earlier
                .sites
                .iter_mut()
                .find(|known| known.domain == site.domain)
            {
                Some(known) => known.cookies = site.cookies,
                None => earlier.sites.push(site),
            }
        }
        earlier.sites.sort_by(|a, b| a.domain.cmp(&b.domain));
        earlier.browser_name = import.browser_name;
        earlier.profile_name = import.profile_name;
        earlier.imported_at = import.imported_at;
    } else {
        let mut import = import;
        import.sites.sort_by(|a, b| a.domain.cmp(&b.domain));
        imports.push(import);
    }
}

/// Records the whole list of what a teammate's computer has been handed,
/// replacing the earlier record; domains and counts only, never a value.
pub fn record_cookie_imports(
    log: &Log,
    persona_id: &str,
    imports: &[hotline_contract::CookieImport],
) -> Result<(), String> {
    log.append(
        &StreamId::Room,
        &room_event(
            "cookie-imports",
            // The stream folds by id, so one entry per teammate is what the
            // fold keeps, and the latest record is the whole record.
            json!({"id": format!("cookie-imports:{persona_id}"), "personaId": persona_id, "imports": imports}),
        ),
    )
    .map(|_| ())
    .map_err(|error| format!("The room's stream could not be written: {error}."))
}

#[cfg(test)]
mod cookie_import_tests {
    use super::tests::scratch;
    use super::*;
    use hotline_contract::{CookieImport, CookieSite};

    fn import(browser: &str, profile: &str, sites: &[(&str, u32)], at: i64) -> CookieImport {
        CookieImport {
            browser_id: browser.to_owned(),
            browser_name: browser.to_uppercase(),
            profile_id: profile.to_owned(),
            profile_name: profile.to_owned(),
            imported_at: at,
            sites: sites
                .iter()
                .map(|(domain, cookies)| CookieSite {
                    domain: (*domain).to_owned(),
                    cookies: *cookies,
                })
                .collect(),
        }
    }

    #[test]
    fn an_import_from_the_same_browser_and_profile_merges_and_another_is_listed_beside_it() {
        let mut imports = Vec::new();
        merge_cookie_import(
            &mut imports,
            import("chrome", "Default", &[("github.com", 3)], 1),
        );
        merge_cookie_import(
            &mut imports,
            import(
                "chrome",
                "Default",
                &[("gitlab.com", 2), ("github.com", 5)],
                2,
            ),
        );
        merge_cookie_import(
            &mut imports,
            import("firefox", "default", &[("github.com", 1)], 3),
        );
        assert_eq!(imports.len(), 2);
        assert_eq!(imports[0].imported_at, 2);
        assert_eq!(
            imports[0]
                .sites
                .iter()
                .map(|site| (site.domain.as_str(), site.cookies))
                .collect::<Vec<_>>(),
            vec![("github.com", 5), ("gitlab.com", 2)],
            "the union, sorted, with the latest count"
        );
        assert_eq!(imports[1].browser_id, "firefox");
    }

    #[test]
    fn the_record_is_the_latest_whole_list_per_teammate() {
        let log = scratch("cookie-imports");
        assert_eq!(cookie_imports(&log, "ada"), [] as [CookieImport; 0]);
        let first = vec![import("chrome", "Default", &[("github.com", 3)], 1)];
        record_cookie_imports(&log, "ada", &first).unwrap();
        record_cookie_imports(
            &log,
            "bob",
            &[import("firefox", "default", &[("x.test", 1)], 2)],
        )
        .unwrap();
        assert_eq!(cookie_imports(&log, "ada"), first);
        record_cookie_imports(&log, "ada", &[]).unwrap();
        assert!(
            cookie_imports(&log, "ada").is_empty(),
            "the latest record wins"
        );
        assert_eq!(cookie_imports(&log, "bob").len(), 1);
    }
}

/// A persona event is the teammate's record with the kind beside it, and the
/// whole record every time: a stream folds by id, so a line carrying only what
/// changed would leave the fold holding only what changed.
pub fn append_persona(log: &Log, persona: &Persona) -> Result<(), String> {
    log.append(&StreamId::Room, &room_event("persona", json!(persona)))
        .map(|_| ())
        .map_err(|error| format!("The room's stream could not be written: {error}."))
}

/// Remembers an agent's own id for this teammate's conversation, so a later
/// session can ask that same backend to reopen it.
///
/// One entry per backend, replaced in place: a teammate that moves between
/// harnesses and back finds both conversations where it left them, and Cursor
/// is never handed Claude's session id.
pub fn checkpoint_session(
    log: &Log,
    persona_id: &str,
    backend_id: &str,
    session_id: &str,
) -> Result<(), String> {
    with_checkpoints(log, persona_id, |checkpoints| {
        checkpoints.retain(|checkpoint| checkpoint.backend_id != backend_id);
        checkpoints.push(SessionCheckpoint {
            backend_id: backend_id.to_string(),
            session_id: session_id.to_string(),
        });
    })
}

/// Withdraws the promise to reopen that backend's session. The session itself
/// is not touched; what is gone is Hotline's intention to return to it, which is
/// what closing a chapter means.
pub fn clear_checkpoint(log: &Log, persona_id: &str, backend_id: &str) -> Result<(), String> {
    with_checkpoints(log, persona_id, |checkpoints| {
        checkpoints.retain(|checkpoint| checkpoint.backend_id != backend_id);
    })
}

/// The teammate's record with its checkpoints changed and nothing else, or
/// nothing at all when they did not change.
fn with_checkpoints(
    log: &Log,
    persona_id: &str,
    change: impl FnOnce(&mut Vec<SessionCheckpoint>),
) -> Result<(), String> {
    let mut persona = roster(log)
        .into_iter()
        .find(|persona| persona.id == persona_id)
        .ok_or_else(|| format!("There is no teammate {persona_id}."))?;
    let before = persona.session_checkpoints.clone();
    change(&mut persona.session_checkpoints);
    if persona.session_checkpoints == before {
        return Ok(());
    }
    persona.updated_at = chrono::Utc::now().timestamp_millis();
    append_persona(log, &persona)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotline_contract::SkillPolicy;
    use hotline_contract::{McpPolicy, PolicyMode};
    use serde_json::json;

    pub(super) fn scratch(name: &str) -> Log {
        let root =
            std::env::temp_dir().join(format!("hotline-core-room-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Log::open(root)
    }

    fn persona(id: &str, name: &str) -> Persona {
        Persona {
            cwd_identity: None,
            node: None,
            id: id.to_string(),
            name: name.to_string(),
            goal: "Keep the harbour running.".to_string(),
            avatar: None,
            team: None,
            bubble: None,
            backend_id: "hotline".to_string(),
            cwd: "/tmp/harbour".to_string(),
            reach: None,
            model_id: None,
            mode_id: None,
            effort_id: None,
            config_choices: std::collections::BTreeMap::new(),
            effort_by_model: std::collections::BTreeMap::new(),
            harness_override: None,
            hop_notice: None,
            mcp_policy: McpPolicy {
                mode: PolicyMode::All,
                server_ids: Vec::new(),
            },
            skill_policy: SkillPolicy::default(),
            background_work: false,
            web_search_policy: None,
            folders: None,
            computer: None,
            secrets: None,
            secret_grants: None,
            voice: None,
            face_seed: None,
            session_checkpoints: Vec::new(),
            last_session_id: None,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
            archived_at: None,
        }
    }

    /// A persona event is the teammate's record with the kind beside it.
    fn persona_event(persona: &Persona) -> Value {
        let mut event = serde_json::to_value(persona).unwrap();
        let fields = event.as_object_mut().unwrap();
        fields.insert("kind".into(), Value::from("persona"));
        event
    }

    /// A teammate whose policy names a provider this build does not have
    /// still reads: the provider is dropped from its policy, not the teammate from the room.
    /// A room written before secrets were the teammate's own granted them on
    /// its computer. They read as the teammate's, the computer keeps the rest
    /// of its settings, and the next write puts them on the teammate alone.
    #[test]
    fn secrets_granted_on_a_computer_before_read_as_the_teammates() {
        let log = scratch("computer-secrets");
        let mut event = persona_event(&persona("ada", "Ada"));
        event["computer"] = json!({"enabled": true, "memory": "8g", "secrets": ["GITHUB_TOKEN"]});
        append(&log, &event);
        let mut ada = roster(&log).remove(0);
        assert_eq!(ada.secrets, Some(vec!["GITHUB_TOKEN".to_string()]));
        assert_eq!(ada.computer.as_ref().unwrap().memory.as_deref(), Some("8g"));
        let written = json!(ada);
        assert_eq!(written["secrets"], json!(["GITHUB_TOKEN"]));
        assert!(written["computer"].get("secrets").is_none());

        // A record that already says what the teammate has keeps its own.
        ada.secrets = Some(vec!["NPM_TOKEN".to_string()]);
        let mut both = persona_event(&ada);
        both["computer"]["secrets"] = json!(["GITHUB_TOKEN"]);
        append(&log, &both);
        assert_eq!(roster(&log)[0].secrets, Some(vec!["NPM_TOKEN".to_string()]));
    }

    #[test]
    fn a_teammate_whose_policy_names_a_provider_that_is_gone_still_loads() {
        let log = scratch("firecrawl-policy");
        let mut event = persona_event(&persona("ada", "Ada"));
        event["webSearchPolicy"] = json!({
            "mode": "some",
            "providers": ["youcom", "exa", "brave", "firecrawl"],
        });
        append(&log, &event);
        let ada = roster(&log)
            .into_iter()
            .next()
            .expect("ada is still on the roster");
        let policy = ada.web_search_policy.expect("the policy survived");
        assert_eq!(policy.mode, PolicyMode::Some);
        assert_eq!(
            policy.providers,
            vec![
                hotline_contract::WebSearchProvider::Exa,
                hotline_contract::WebSearchProvider::Firecrawl
            ]
        );
        // Written back, it is in the new vocabulary only.
        assert_eq!(
            serde_json::to_value(&policy).unwrap(),
            json!({"mode": "some", "providers": ["exa", "firecrawl"]})
        );
    }

    fn setting(key: &str, value: Value) -> Value {
        json!({"kind": "setting", "id": key, "value": value})
    }

    fn tombstone(kind: &str, id: &str) -> Value {
        json!({"kind": kind, "id": id, "deleted": true})
    }

    fn append(log: &Log, event: &Value) {
        log.append(&StreamId::Room, event).unwrap();
    }

    #[test]
    fn a_persona_event_is_the_contracts_persona_beside_its_kind() {
        let log = scratch("persona-round-trip");
        let ada = persona("ada", "Ada");
        let written = persona_event(&ada);
        append(&log, &written);

        // Out of the stream and back into the struct the wire is defined by,
        // and out again as the same bytes: a field spelled differently here
        // than the contract spells it fails on one side or the other.
        assert_eq!(roster(&log), [ada]);
        assert_eq!(log.load(&StreamId::Room), [written]);
    }

    /// Closed messages are kept 30 days until the person says otherwise, a
    /// whole number of days from 1 to ten years.
    #[test]
    fn the_days_closed_messages_are_kept_are_a_setting_with_a_default() {
        let log = Log::open(
            std::env::temp_dir().join(format!("hotline-room-keep-days-{}", std::process::id())),
        );
        assert_eq!(settings(&log)[INBOX_KEEP_DAYS], DEFAULT_KEEP_DAYS);
        assert_eq!(
            normalize_setting(INBOX_KEEP_DAYS, &json!(7)).unwrap(),
            json!(7)
        );
        for bad in [json!(0), json!(MAX_KEEP_DAYS + 1), json!(7.5), json!("7")] {
            assert!(normalize_setting(INBOX_KEEP_DAYS, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn quiet_turns_an_hour_are_a_setting_with_a_default() {
        let log = Log::open(
            std::env::temp_dir().join(format!("hotline-room-quiet-turns-{}", std::process::id())),
        );
        assert_eq!(settings(&log)[QUIET_TURNS_PER_HOUR], DEFAULT_QUIET_TURNS);
        assert_eq!(
            normalize_setting(QUIET_TURNS_PER_HOUR, &json!(5)).unwrap(),
            json!(5)
        );
        for bad in [json!(0), json!(MAX_QUIET_TURNS + 1), json!(2.5), json!("5")] {
            assert!(
                normalize_setting(QUIET_TURNS_PER_HOUR, &bad).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn pins_are_validated_as_a_setting_and_settled_against_the_team() {
        assert_eq!(
            normalize_setting("pinnedTeammates", &json!(["a", "b", "a"])).unwrap(),
            json!(["a", "b"])
        );
        for bad in [
            json!("a"),
            json!([1]),
            json!([""]),
            json!(["a", "b", "c", "d"]),
        ] {
            assert!(normalize_setting("pinnedTeammates", &bad).is_err(), "{bad}");
        }
        // A hand-written list that names a stranger or repeats one still reads.
        let team = [persona("a", "A"), persona("b", "B")];
        assert_eq!(
            settled_pins(Some(&json!(["x", "b", "b", "a"])), &team),
            vec!["b".to_string(), "a".to_string()]
        );
        assert_eq!(settled_pins(None, &team), [] as [String; 0]);
    }

    #[test]
    fn the_team_order_is_a_list_of_ids_of_any_length_settled_against_the_team() {
        assert_eq!(
            normalize_setting(TEAM_ORDER, &json!(["a", "b", "c", "d", "a"])).unwrap(),
            json!(["a", "b", "c", "d"])
        );
        for bad in [json!("a"), json!([1]), json!([""])] {
            assert!(normalize_setting(TEAM_ORDER, &bad).is_err(), "{bad}");
        }
        let team = [persona("a", "A"), persona("b", "B")];
        assert_eq!(
            settled_order(Some(&json!(["x", "b", "b", "a"])), &team),
            vec!["b".to_string(), "a".to_string()]
        );
    }

    #[test]
    fn an_accent_is_one_of_the_presets_by_name() {
        for accent in ACCENTS {
            assert_eq!(
                normalize_setting(ACCENT, &json!(accent)).unwrap(),
                json!(accent)
            );
        }
        for bad in [
            json!("amber"),
            json!("Mint"),
            json!(""),
            json!(3),
            json!(null),
        ] {
            assert!(normalize_setting(ACCENT, &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_roster_is_the_living_teammates_in_the_order_they_arrived() {
        let log = scratch("roster");
        let ada = persona("ada", "Ada");
        let bob = persona("bob", "Bob");
        append(&log, &persona_event(&ada));
        append(&log, &persona_event(&bob));

        // A rename is the same id again, and keeps the place it arrived in.
        let mut renamed = ada;
        renamed.name = "Ada Lovelace".to_string();
        renamed.updated_at = 1_700_000_001_000;
        append(&log, &persona_event(&renamed));

        assert_eq!(roster(&log), [renamed, bob]);
    }

    #[test]
    fn a_tombstone_is_the_last_word_on_a_teammate() {
        let log = scratch("tombstone");
        let ada = persona("ada", "Ada");
        let bob = persona("bob", "Bob");
        append(&log, &persona_event(&ada));
        append(&log, &persona_event(&bob));
        append(&log, &tombstone("persona", "ada"));

        assert_eq!(roster(&log), [bob]);
        // The stream still carries the delete, which is what a mirror ships.
        let ids: Vec<String> = log
            .load(&StreamId::Room)
            .iter()
            .map(|event| event["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids, ["ada", "bob"]);
    }

    /// An archived teammate keeps its record and is on no roster; the same
    /// record without the stamp is the teammate back, in the place it had.
    #[test]
    fn an_archived_teammate_is_kept_and_is_not_on_the_roster() {
        let log = scratch("archived");
        let ada = persona("ada", "Ada");
        let bob = persona("bob", "Bob");
        append(&log, &persona_event(&ada));
        append(&log, &persona_event(&bob));

        let mut away = ada.clone();
        away.archived_at = Some(1_700_000_002_000);
        append(&log, &persona_event(&away));
        assert_eq!(roster(&log), std::slice::from_ref(&bob));
        assert_eq!(archived(&log), [away]);
        assert_eq!(teammate_schedules(&log, "ada").unwrap(), None);

        append(&log, &persona_event(&ada));
        assert_eq!(roster(&log), [ada, bob]);
        assert_eq!(archived(&log), []);
    }

    /// The stamp is absent from a teammate who is not archived, so a record
    /// is written as it was before the field, and one from before it reads
    /// as a teammate on the team.
    #[test]
    fn a_record_from_before_archiving_reads_as_not_archived() {
        let log = scratch("archived-older-record");
        let event = persona_event(&persona("ada", "Ada"));
        assert!(event.get("archivedAt").is_none());
        append(&log, &event);
        assert_eq!(roster(&log)[0].archived_at, None);
        assert_eq!(archived(&log), []);
    }

    /// A pin, a place and the lead are read against the team, so an archived
    /// teammate holds none of them while it is away, and the stored pin and
    /// place are its own again once it is back.
    #[test]
    fn an_archived_teammate_holds_no_pin_place_or_lead_while_away() {
        let log = scratch("archived-standing");
        let ada = persona("ada", "Ada");
        for one in [&ada, &persona("bob", "Bob"), &persona("cy", "Cy")] {
            append(&log, &persona_event(one));
        }
        append(&log, &setting("pinnedTeammates", json!(["ada", "bob"])));
        append(&log, &setting(TEAM_ORDER, json!(["cy", "ada", "bob"])));
        write_lead(&log, Some("ada")).unwrap();

        let mut away = ada.clone();
        away.archived_at = Some(1_700_000_002_000);
        append(&log, &persona_event(&away));
        assert_eq!(pinned_teammates(&log), ["bob"]);
        assert_eq!(team_order(&log), ["cy", "bob"]);
        assert_eq!(settle_lead(&log).unwrap(), None);

        append(&log, &persona_event(&ada));
        assert_eq!(pinned_teammates(&log), ["ada", "bob"]);
        assert_eq!(team_order(&log), ["cy", "ada", "bob"]);
        assert_eq!(
            team_lead(&log),
            None,
            "the lead is the person's to give again"
        );
    }

    #[test]
    fn archiving_after_quiet_is_never_or_a_whole_number_of_days() {
        let log = scratch("archive-after");
        assert_eq!(archive_after_days(&log), None);
        for days in [1, 14, 30, 90, MAX_ARCHIVE_AFTER_DAYS] {
            assert_eq!(
                normalize_setting(ARCHIVE_AFTER_DAYS, &json!(days)).unwrap(),
                json!(days)
            );
        }
        for bad in [json!(0), json!(-1), json!(1.5), json!("14"), json!(3651)] {
            assert!(
                normalize_setting(ARCHIVE_AFTER_DAYS, &bad).is_err(),
                "{bad}"
            );
        }
        append(&log, &setting(ARCHIVE_AFTER_DAYS, json!(30)));
        assert_eq!(archive_after_days(&log), Some(30));
        append(&log, &tombstone("setting", ARCHIVE_AFTER_DAYS));
        assert_eq!(archive_after_days(&log), None);
    }

    /// Set up is read off the stream, so a delete cannot undo it and a
    /// compaction, which writes the fold back, keeps the tombstone that says so.
    #[test]
    fn a_room_that_ever_had_a_teammate_stays_set_up_after_the_last_is_deleted() {
        let log = scratch("set-up");
        append(&log, &setting("theme", Value::from("dark")));
        append(&log, &persona_event(&persona("", "Nobody")));
        assert!(!has_had_a_teammate(&log.load(&StreamId::Room)));

        append(&log, &persona_event(&persona("ada", "Ada")));
        assert!(has_had_a_teammate(&log.load(&StreamId::Room)));

        append(&log, &tombstone("persona", "ada"));
        log.compact(&StreamId::Room).unwrap();
        let events = log.load(&StreamId::Room);
        assert_eq!(personas(&events), [] as [Persona; 0]);
        assert!(has_had_a_teammate(&events));
    }

    #[test]
    fn a_setting_nobody_set_is_the_default_and_a_set_one_stands_over_it() {
        let log = scratch("settings");
        assert_eq!(settings(&log)["defaultBackendId"], "hotline");
        assert_eq!(settings(&log)["chapterIdleHours"], 8);
        assert_eq!(settings(&log)["enabledModels"], json!({}));
        assert!(link_previews(&log));

        append(&log, &setting(LINK_PREVIEWS, Value::Bool(false)));
        assert!(!link_previews(&log));
        append(&log, &setting("chapterIdleHours", Value::from(2)));
        append(&log, &setting("theme", Value::from("dark")));
        assert_eq!(settings(&log)["chapterIdleHours"], 2);
        assert_eq!(settings(&log)["theme"], "dark");
        assert_eq!(settings(&log)["defaultBackendId"], "hotline");

        // Clearing a setting is a tombstone, and puts the default back. A
        // setting that never had one is simply gone.
        append(&log, &tombstone("setting", "chapterIdleHours"));
        append(&log, &tombstone("setting", "theme"));
        assert_eq!(settings(&log)["chapterIdleHours"], 8);
        assert!(!settings(&log).contains_key("theme"));
    }

    #[test]
    fn a_malformed_mcp_server_entry_is_skipped_on_read() {
        let log = scratch("mcp-bad-entry");
        append(
            &log,
            &setting(
                "mcpServers",
                json!([
                    { "id": "no-name", "type": "stdio", "command": "echo" },
                    { "id": "good", "type": "stdio", "name": "Good", "command": "run" },
                ]),
            ),
        );
        let folded = settings(&log);
        let servers = folded["mcpServers"].as_array().unwrap();
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0]["id"], "good");
    }

    #[test]
    fn voices_own_caps_count_only_until_the_owner_sets_spending() {
        use crate::voice::settings::VoiceSettings;
        use hotline_contract::BudgetLimits;
        let log = scratch("voice-shared-caps");
        append(
            &log,
            &setting("voice", json!({"dayUsd": 5, "monthUsd": 50})),
        );
        assert!(!is_set(&log, "spending"));
        let voice = VoiceSettings::from_log(&log);
        assert_eq!(voice.voice, BudgetLimits::new(Some(5.0), Some(50.0)));
        assert_eq!(voice.chat, BudgetLimits::default());
        append(
            &log,
            &setting("spending", json!({"dayUsd": 0.5, "monthUsd": 4})),
        );
        assert!(is_set(&log, "spending"));
        let voice = VoiceSettings::from_log(&log);
        assert_eq!(voice.voice, BudgetLimits::new(Some(0.5), Some(4.0)));
        assert_eq!(voice.chat, BudgetLimits::default());
        append(&log, &setting("spending", json!({"chat": {"dayUsd": 1}})));
        let voice = VoiceSettings::from_log(&log);
        assert_eq!(
            voice.voice,
            BudgetLimits::default(),
            "voice's own caps are gone"
        );
        assert_eq!(voice.chat, BudgetLimits::new(Some(1.0), None));
        append(&log, &tombstone("setting", "spending"));
        assert!(!is_set(&log, "spending"));
        let voice = VoiceSettings::from_log(&log);
        assert_eq!(voice.voice, BudgetLimits::new(Some(5.0), Some(50.0)));
    }

    #[test]
    fn image_and_spending_settings_have_typed_defaults_and_tombstones_restore_them() {
        let log = scratch("image-spending-settings");
        assert_eq!(settings(&log)["images"], json!({}));
        assert_eq!(
            settings(&log)["spending"],
            json!({"chat": {}, "voice": {}, "images": {}})
        );
        append(
            &log,
            &setting(
                "images",
                json!({"provider": "openai", "model": "gpt-image-1-mini"}),
            ),
        );
        append(&log, &setting("spending", json!({"dayUsd": 0.0})));
        let selected = settings(&log);
        let images: ImageSettings = serde_json::from_value(selected["images"].clone()).unwrap();
        assert_eq!(images.provider.as_deref(), Some("openai"));
        assert_eq!(images.model.as_deref(), Some("gpt-image-1-mini"));
        // The shared limit of earlier versions reads as voice's and images'.
        assert_eq!(
            selected["spending"],
            json!({"chat": {}, "voice": {"dayUsd": 0.0}, "images": {"dayUsd": 0.0}})
        );
        append(&log, &tombstone("setting", "images"));
        append(&log, &tombstone("setting", "spending"));
        assert_eq!(settings(&log)["images"], json!(ImageSettings::default()));
        assert_eq!(
            settings(&log)["spending"],
            json!(SpendingSettings::default())
        );
    }

    #[test]
    fn malformed_image_and_spending_settings_remain_visible_to_fail_closed() {
        let log = scratch("invalid-image-spending-settings");
        append(&log, &setting("images", json!({"provider": 17})));
        append(
            &log,
            &setting("spending", json!({"dayUsd": -1.0, "monthUsd": 0.0})),
        );
        assert_eq!(settings(&log)["images"], json!({"provider": 17}));
        assert_eq!(
            settings(&log)["spending"],
            json!({"dayUsd": -1.0, "monthUsd": 0.0})
        );
        assert!(serde_json::from_value::<ImageSettings>(settings(&log)["images"].clone()).is_err());
        assert!(normalize_setting("spending", &settings(&log)["spending"]).is_err());
        assert_eq!(try_settings(&log).unwrap(), settings(&log));
    }

    #[test]
    fn strict_settings_preserve_zero_limits_and_refuse_corrupt_saved_caps() {
        let log = scratch("strict-spending-settings");
        assert_eq!(try_settings(&log).unwrap(), settings(&log));
        append(&log, &setting("spending", json!({"dayUsd": 0.0})));
        assert_eq!(
            try_settings(&log).unwrap()["spending"],
            json!({"chat": {}, "voice": {"dayUsd": 0.0}, "images": {"dayUsd": 0.0}})
        );
        std::fs::write(
            hotline_support::paths::room_path(log.root()),
            "{\"kind\":\"setting\",\"id\":\"spending\",\"value\":{\"dayUsd\":0,\"monthUsd\":0},\"private\":\"corrupt-room-canary\"\n",
        ).unwrap();
        // Corruption is a saved-file fixture, outside the live log's one
        // writer. Reopen it as startup does rather than retain its old fold.
        let log = Log::open(log.root());
        assert_eq!(
            settings(&log)["spending"],
            json!(SpendingSettings::default())
        );
        let error = try_settings(&log).unwrap_err();
        assert!(error.contains("could not be safely read"));
        assert!(!error.contains("corrupt-room-canary"));
    }

    #[test]
    fn strict_settings_refuse_reserved_ids_with_other_event_kinds() {
        let log = scratch("strict-setting-event-kinds");
        for key in ["images", "spending"] {
            append(&log, &setting(key, json!({})));
            assert!(try_settings(&log).is_ok());
            for deleted in [false, true] {
                append(
                    &log,
                    &json!({"kind": "credential", "id": key, "deleted": deleted}),
                );
                assert!(
                    try_settings(&log)
                        .unwrap_err()
                        .contains("invalid event kind")
                );
            }
            append(&log, &tombstone("setting", key));
            assert_eq!(try_settings(&log).unwrap(), settings(&log));
        }
    }

    fn job(
        id: &str,
        persona_id: &str,
        kind: ScheduleKind,
        prompt: &str,
        quiet: bool,
    ) -> ScheduledJob {
        ScheduledJob {
            id: id.to_string(),
            persona_id: persona_id.to_string(),
            kind,
            when: (kind == ScheduleKind::Schedule).then_some(1_700_000_100_000),
            every: (kind == ScheduleKind::Loop).then_some(15_000),
            calendar: None,
            prompt: prompt.to_string(),
            quiet: quiet.then_some(true),
            reminder: None,
            goal: None,
            until: None,
            times: None,
            without: None,
            dispatching: None,
            paused_on_move: None,
            operator_created: false,
            next_at: 1_700_000_100_000,
            created_at: 1_700_000_000_000,
            last_post: None,
            ended_at: None,
            final_firing: None,
            awaiting: None,
            from_item: None,
            skipped: None,
        }
    }

    #[test]
    fn a_schedule_event_folds_as_the_job_it_was() {
        let log = scratch("schedule-create");
        let once = job(
            "job-1",
            "ada",
            ScheduleKind::Schedule,
            "check the crane",
            false,
        );
        append_schedule(&log, &once).unwrap();

        assert_eq!(&schedules(&log)[0], &once);
        // The stream's kind is always `schedule`, even though this job's kind
        // is too — a loop has to share the slot, so the job's own kind is not
        // what `kind` says on disk.
        assert_eq!(log.load(&StreamId::Room)[0]["kind"], "schedule");
        assert_eq!(log.load(&StreamId::Room)[0].get("every"), None);
        assert_eq!(log.load(&StreamId::Room)[0]["when"], once.when.unwrap());
    }

    #[test]
    fn operator_schedule_provenance_survives_the_room_fold() {
        let log = scratch("schedule-operator");
        let mut operator = job(
            "job-operator",
            "ada",
            ScheduleKind::Schedule,
            "operator check",
            false,
        );
        operator.operator_created = true;
        append_schedule(&log, &operator).unwrap();

        assert_eq!(schedules(&log), vec![operator]);
        assert_eq!(log.load(&StreamId::Room)[0]["operatorCreated"], true);
    }

    #[test]
    fn a_loop_is_the_schedule_event_that_carries_every() {
        let log = scratch("schedule-loop");
        let loop_job = job("job-2", "ada", ScheduleKind::Loop, "sweep the inbox", true);
        append_schedule(&log, &loop_job).unwrap();

        assert_eq!(schedules(&log)[0], loop_job);
        assert_eq!(log.load(&StreamId::Room)[0]["kind"], "schedule");
        assert_eq!(log.load(&StreamId::Room)[0]["every"], 15_000);
        assert_eq!(log.load(&StreamId::Room)[0]["quiet"], true);
    }

    /// A calendar loop is kept with its time and days, and with a day as its
    /// `every`: a build that knows only `every` reads the same line, the
    /// calendar it does not know left aside, as a loop that runs once a day.
    /// A calendar written in a shape this build cannot read does the same.
    #[test]
    fn a_calendar_loop_reads_as_a_daily_loop_to_a_build_without_calendars() {
        let log = scratch("schedule-calendar");
        let mut weekdays = job(
            "job-cal",
            "ada",
            ScheduleKind::Loop,
            "read the alerts",
            false,
        );
        weekdays.every = Some(86_400_000);
        weekdays.calendar = Some(hotline_contract::Calendar {
            at: "09:00".to_string(),
            days: vec![
                hotline_contract::CalendarDay::Mon,
                hotline_contract::CalendarDay::Fri,
            ],
        });
        append_schedule(&log, &weekdays).unwrap();
        assert_eq!(schedules(&log), vec![weekdays]);
        let line = log.load(&StreamId::Room).remove(0);
        assert_eq!(
            line["calendar"],
            json!({"at": "09:00", "days": ["mon", "fri"]})
        );
        assert_eq!(line["every"], 86_400_000);

        let mut older = line.clone();
        older.as_object_mut().unwrap().remove("calendar");
        let mut unreadable = line;
        unreadable["calendar"] = json!({"at": "09:00", "days": ["someday"]});
        for read in [older, unreadable] {
            let daily = jobs(&[read]).remove(0);
            assert_eq!(daily.kind, ScheduleKind::Loop);
            assert_eq!(daily.every, Some(86_400_000));
            assert_eq!(daily.calendar, None);
        }
    }

    /// An ended job no longer fires, and is still listed: its thread stays
    /// readable. Its end and its last post survive the fold.
    #[test]
    fn an_ended_job_leaves_the_clock_and_stays_on_the_list() {
        let log = scratch("schedule-ended");
        let mut ended = job("job-3", "ada", ScheduleKind::Loop, "watch CI", false);
        ended.goal = Some("CI is green".to_string());
        ended.times = Some(2);
        ended.last_post = Some(hotline_contract::JobPost {
            at: 1_700_000_050_000,
            text: "CI is green.".to_string(),
        });
        ended.ended_at = Some(1_700_000_060_000);
        append_schedule(&log, &ended).unwrap();

        assert_eq!(schedules(&log), []);
        assert_eq!(all_jobs(&log), vec![ended]);
    }

    /// A teammate whose id names no file could never be opened, and the
    /// startup fold opens every teammate's tape before it serves one.
    #[test]
    fn a_record_with_an_empty_id_is_not_a_teammate() {
        let log = scratch("empty-id");
        append(&log, &persona_event(&persona("", "Nobody")));
        append(&log, &persona_event(&persona("ada", "Ada")));

        let ids: Vec<String> = roster(&log).into_iter().map(|persona| persona.id).collect();
        assert_eq!(ids, ["ada"]);
    }

    #[test]
    fn kind_is_the_first_key_on_every_room_event_this_writes() {
        let log = scratch("kind-leads");
        append_persona(&log, &persona("ada", "Ada")).unwrap();
        append_schedule(
            &log,
            &job(
                "job-1",
                "ada",
                ScheduleKind::Schedule,
                "check the crane",
                false,
            ),
        )
        .unwrap();
        tombstone_schedule(&log, "job-1").unwrap();

        let raw = std::fs::read_to_string(log.root().join("room.jsonl")).unwrap();
        let lines: Vec<&str> = raw.lines().collect();
        assert_eq!(lines.len(), 3, "{raw}");
        for line in &lines {
            assert!(
                line.starts_with("{\"kind\":"),
                "kind was not the leading key: {line}"
            );
        }
        assert!(
            lines[0].starts_with("{\"kind\":\"persona\""),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].starts_with("{\"kind\":\"schedule\""),
            "{}",
            lines[1]
        );
        assert!(
            lines[2].starts_with("{\"kind\":\"schedule\""),
            "{}",
            lines[2]
        );
    }

    #[test]
    fn one_teammates_schedules_are_its_own_and_none_is_an_answer() {
        let log = scratch("teammate-schedules");
        append_persona(&log, &persona("ada", "Ada")).unwrap();
        append_persona(&log, &persona("bob", "Bob")).unwrap();

        // A teammate with nothing waiting is a list with nothing in it; a
        // teammate the room does not hold is no list at all.
        assert_eq!(teammate_schedules(&log, "ada").unwrap(), Some(Vec::new()));
        assert_eq!(teammate_schedules(&log, "nobody").unwrap(), None);

        let mut sweep = job("job-1", "ada", ScheduleKind::Loop, "sweep the inbox", true);
        let once = job(
            "job-2",
            "ada",
            ScheduleKind::Schedule,
            "check the crane",
            false,
        );
        let theirs = job(
            "job-3",
            "bob",
            ScheduleKind::Schedule,
            "count the boats",
            false,
        );
        for job in [&sweep, &once, &theirs] {
            append_schedule(&log, job).unwrap();
        }
        assert_eq!(
            teammate_schedules(&log, "ada").unwrap(),
            Some(vec![sweep.clone(), once])
        );
        assert_eq!(teammate_schedules(&log, "bob").unwrap(), Some(vec![theirs]));

        // A loop that ran is the same job with a later next run, once; a
        // one-shot that fired is gone.
        sweep.next_at += 15_000;
        append_schedule(&log, &sweep).unwrap();
        tombstone_schedule(&log, "job-2").unwrap();
        assert_eq!(teammate_schedules(&log, "ada").unwrap(), Some(vec![sweep]));

        // A teammate deleted is no longer one whose jobs can be read, though
        // the clock has not yet cleared them away.
        append(&log, &tombstone("persona", "ada"));
        assert_eq!(teammate_schedules(&log, "ada").unwrap(), None);
    }

    #[test]
    fn a_room_that_cannot_be_read_is_an_error_not_an_empty_list() {
        let log = scratch("teammate-schedules-unreadable");
        // Nobody has written to the room yet: that is a room with no
        // teammates, which is an answer.
        assert_eq!(teammate_schedules(&log, "ada").unwrap(), None);
        // A room stream that is there but cannot be read is not.
        std::fs::create_dir_all(log.root().join("room.jsonl")).unwrap();
        let error = teammate_schedules(&log, "ada").unwrap_err();
        assert!(error.contains("could not be read"), "{error}");
        assert!(log.try_load(&StreamId::Room).is_err());
        assert_eq!(log.load(&StreamId::Room), [] as [Value; 0]);
    }

    #[test]
    fn a_tombstone_cancels_a_job_and_a_rewrite_flips_its_silence() {
        let log = scratch("schedule-cancel-quiet");
        let mut loud = job("job-1", "ada", ScheduleKind::Loop, "check the order", false);
        let quiet = job("job-2", "bob", ScheduleKind::Schedule, "say the word", true);
        append_schedule(&log, &loud).unwrap();
        append_schedule(&log, &quiet).unwrap();
        assert_eq!(schedules(&log), [loud.clone(), quiet.clone()]);

        loud.quiet = Some(true);
        append_schedule(&log, &loud).unwrap();
        assert_eq!(schedules(&log)[0].quiet, Some(true));

        loud.quiet = None;
        append_schedule(&log, &loud).unwrap();
        assert_eq!(schedules(&log)[0].quiet, None);

        tombstone_schedule(&log, "job-1").unwrap();
        assert_eq!(schedules(&log), [quiet]);
        // The stream still carries the delete, which is what a mirror ships.
        let ids: Vec<String> = log
            .load(&StreamId::Room)
            .iter()
            .map(|event| event["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids, ["job-1", "job-2"]);
    }
}
