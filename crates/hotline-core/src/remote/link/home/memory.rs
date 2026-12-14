//! The portable record is deliberately much smaller than a backup.
//! Reconstruct a fresh draft on the destination. A path, a grant, an
//! outstanding approval and an agent's private restart id never travel.
use super::*;
use crate::contract::{End, Persona, PersonaDraft, ScheduledJob, ThreadId, ThreadKind};
use crate::log::{Log, MoveWriter, StreamId};
use crate::store::{
    link::{Link, ThreadState},
    loops,
};
use crate::{paths, room};
use std::collections::{HashSet, VecDeque};

const CORRUPT: &str = "A conversation or schedule could not be read safely. Nothing moved.";
pub(super) const IN_USE: &str = "A teammate, conversation, schedule or workspace already exists on the server with this identity. Nothing moved.";
const TOO_MUCH: &str =
    "This move is larger than the current transfer limit. Everything is still on this desk.";
pub(super) const NOT_IDLE: &str =
    "Finish open requests, deliveries and running jobs, then review the move again.";
const MAX_THREADS: usize = 4096;
const MAX_PEOPLE: usize = 200;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Person {
    id: String,
    name: String,
    goal: String,
    team: Option<String>,
    face_seed: Option<String>,
    bubble: Option<String>,
    backend: String,
    model: Option<String>,
    effort: Option<String>,
    background: bool,
    created: i64,
    updated: i64,
    /// When the teammate was archived, for one that moves archived and
    /// arrives so. Left out for a teammate on the team, so a record with no
    /// archived teammate is the record it was before archiving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    archived: Option<i64>,
    chat: Vec<Value>,
    memory: Vec<Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Conversation {
    thread: ThreadId,
    lines: Vec<Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pack {
    people: Vec<Person>,
    jobs: Vec<ScheduledJob>,
    conversations: Vec<Conversation>,
    lead: Option<String>,
}

fn read(log: &Log, stream: &StreamId) -> Result<Vec<Value>, String> {
    log.try_load_strict(stream).map_err(|_| CORRUPT.to_string())
}

fn valid(id: &str) -> bool {
    paths::valid_persona_id(id)
        && !id.starts_with('-')
        && !matches!(
            id.to_ascii_uppercase().as_str(),
            "NUL" | "CON" | "PRN" | "AUX"
        )
        && !matches!(
            id.to_ascii_uppercase().as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
}

fn thread_ok(thread: &ThreadId, people: &HashSet<String>) -> bool {
    if thread.desk.is_some() {
        return false;
    }
    match thread.kind {
        ThreadKind::Dm => false,
        ThreadKind::Pair => paths::thread_participants(&thread.key)
            .is_some_and(|(a, b)| people.contains(a) && people.contains(b)),
        _ => crate::hands::uuid(&thread.key),
    }
}

fn workspace_free(log: &Log, id: &str) -> bool {
    let dir = paths::default_workspace(log.root(), id);
    let Some(parent) = dir.parent() else {
        return false;
    };
    let clean_parent = match std::fs::symlink_metadata(parent) {
        Ok(meta) => meta.is_dir() && !meta.file_type().is_symlink(),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    };
    clean_parent
        && std::fs::symlink_metadata(dir).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

impl Person {
    fn draft(&self, log: &Log) -> Result<Persona, String> {
        if !valid(&self.id)
            || !valid(&self.backend)
            || self.name.trim().is_empty()
            || self.name.chars().count() > 96
            || self.name.chars().any(char::is_control)
            || self.goal.len() > 256 * 1024
            || self.archived.is_some_and(|at| at <= 0)
            || [self.model.as_deref(), self.effort.as_deref()]
                .into_iter()
                .flatten()
                .any(|v| v.len() > 512 || v.starts_with('-') || v.chars().any(char::is_control))
            || self
                .bubble
                .as_ref()
                .is_some_and(|b| b != "grey" && !crate::contract::BUBBLES.contains(&b.as_str()))
        {
            return Err(CORRUPT.into());
        }
        let mut persona = crate::wire::commands::persona::drafted_persona(
            log,
            self.id.clone(),
            PersonaDraft {
                name: self.name.clone(),
                goal: Some(self.goal.clone()),
                team: self.team.clone(),
                face_seed: self.face_seed.clone(),
                backend_id: Some(self.backend.clone()),
                model_id: self.model.clone(),
                effort_id: self.effort.clone(),
                reach: None,
                cwd: None,
                folders: None,
                computer: None,
                background_work: Some(self.background),
            },
        )?;
        persona.bubble.clone_from(&self.bubble);
        persona.created_at = self.created;
        persona.updated_at = self.updated;
        persona.archived_at = self.archived;
        Ok(persona)
    }
}

/// Only inert records. Even a perfectly valid card, command, browser
/// grant or provider session reference on the old desk is not portable.
fn line(event: &Value, people: &HashSet<String>) -> Result<Option<Value>, String> {
    let kind = event["kind"].as_str().ok_or(CORRUPT)?;
    let Some(id) = event["id"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 512)
    else {
        return Err(CORRUPT.into());
    };
    let ts = event["ts"].as_i64().unwrap_or_default();
    if let Some(mut link) = Link::read(event) {
        if !thread_ok(&link.thread, people)
            || link
                .persona_id
                .as_ref()
                .is_some_and(|p| !people.contains(p))
        {
            return Ok(None);
        }
        link.binding = None;
        link.opener = None;
        link.handoff_ended = true;
        link.asked_in = None;
        link.from_item = None;
        if !matches!(link.state, ThreadState::Closed(_)) {
            link.state = ThreadState::Closed(End::Stopped);
        }
        return Ok(Some(link.event()));
    }
    let mut plain = json!({"id":id,"kind":kind,"ts":ts});
    let fields: &[&str] = match kind {
        "user" | "agent" => &["text", "replyTo", "spoken", "silent", "reactions", "client"],
        "chapter" => &[
            "backendId",
            "title",
            "note",
            "tags",
            "status",
            "endedAt",
            "closedBy",
            "resumedFrom",
        ],
        "outcome" => &["type", "message", "state", "key", "closedAt"],
        "notice" => &["level", "text"],
        "peer" => &["from", "to", "text"],
        _ => return Ok(None),
    };
    for &key in fields {
        let v = &event[key];
        if v.is_string()
            || v.is_i64()
            || v.is_boolean()
            || v.as_array()
                .is_some_and(|a| a.len() <= 256 && a.iter().all(Value::is_string))
        {
            plain[key] = v.clone();
        }
    }
    if matches!(kind, "agent" | "user") {
        if !plain["text"].is_string() {
            return Err(CORRUPT.into());
        }
        if event["attachments"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
        {
            let s = plain["text"].as_str().unwrap_or_default();
            plain["text"] = Value::String(format!("{s}\n[Attachments kept on the original desk.]"));
        }
    }
    Ok(Some(plain))
}

fn lines(input: &[Value], people: &HashSet<String>) -> Result<Vec<Value>, String> {
    input
        .iter()
        .filter_map(|v| line(v, people).transpose())
        .collect()
}

fn memories(input: &[Value]) -> Result<Vec<Value>, String> {
    input
        .iter()
        .map(|v| {
            let mut item = loops::read(v).ok_or(CORRUPT)?;
            item.newer.clear();
            Ok(loops::line(&item))
        })
        .collect()
}

fn children(events: &[Value]) -> impl Iterator<Item = ThreadId> + '_ {
    events.iter().filter_map(Link::read).map(|link| link.thread)
}

pub(super) fn snapshot(log: &Log) -> Result<Pack, String> {
    let events = read(log, &StreamId::Room)?;
    // An archived teammate moves with the team and arrives archived: left
    // behind, it would be lost with the desk it was on, and a desk that
    // archives by itself could then never move.
    let mut roster = room::personas(&events);
    roster.extend(room::archived_personas(&events));
    let expected = |kind: &str| {
        events
            .iter()
            .filter(|e| e["kind"] == kind && e["deleted"] != true)
            .count()
    };
    if expected("persona") != roster.len() {
        return Err(CORRUPT.into());
    }
    if roster.len() > MAX_PEOPLE {
        return Err(TOO_MUCH.into());
    }
    let ids: HashSet<_> = roster.iter().map(|p| p.id.clone()).collect();
    if ids.len() != roster.len() || ids.iter().any(|s| !valid(s)) {
        return Err(CORRUPT.into());
    }
    let mut jobs = room::jobs(&events);
    if expected("schedule") != jobs.len()
        || jobs
            .iter()
            .any(|job| job.ended_at.is_none() && !ids.contains(&job.persona_id))
    {
        return Err(CORRUPT.into());
    }
    jobs.retain(|job| ids.contains(&job.persona_id));
    let mut queue = VecDeque::new();
    for job in &mut jobs {
        if job.final_firing.is_some() || job.awaiting.as_ref().is_some_and(|a| !a.is_empty()) {
            return Err(NOT_IDLE.into());
        }
        job.from_item = None;
        job.awaiting = None;
        queue.push_back(ThreadId {
            kind: ThreadKind::Job,
            key: job.id.clone(),
            desk: None,
        });
    }
    // Local pairs need not have a live link left on either DM. Only
    // pairs of the transferred people are portable. Sort for a stable digest.
    let mut pairs = crate::log::thread::list_all_keys(log.root());
    pairs.sort();
    for key in pairs {
        let pair = ThreadId {
            kind: ThreadKind::Pair,
            key,
            desk: None,
        };
        if thread_ok(&pair, &ids) {
            queue.push_back(pair);
        }
    }
    let mut people = Vec::new();
    for p in roster {
        let archived = p.archived_at.is_some();
        if p.computer.as_ref().is_some_and(|c| c.enabled) {
            return Err(if archived {
                format!(
                    "Restore {} and turn off its computer first. Its disk will stay on its original host.",
                    linked::plain(&p.name, 64)
                )
            } else {
                "Turn off teammates’ computers first. Their disks will stay on their original hosts.".into()
            });
        }
        let tape = StreamId::Tape(p.id.clone());
        // What waits on an archived teammate cannot be finished while it is
        // archived, and none of it travels: a card, an open message and an
        // unheard note are left out of the record whoever they belong to.
        // So they hold a move only for a teammate on the team.
        if !archived {
            let inbox = read(log, &StreamId::Inbox(p.id.clone()))?;
            let notes = read(log, &StreamId::Asides(p.id.clone()))?;
            if inbox.iter().any(|v| {
                crate::store::inbox::read(v).is_none_or(|i| {
                    i.held || i.fetching || i.state != crate::contract::InboxState::Closed
                })
            }) || notes
                .iter()
                .any(|v| crate::store::asides::read(v).is_none_or(|a| a.heard.is_none()))
            {
                return Err(NOT_IDLE.into());
            }
            if !log.live_cards(&tape).is_empty() {
                return Err(NOT_IDLE.into());
            }
        }
        let chat = lines(&read(log, &tape)?, &ids)?;
        let memory = memories(&read(log, &StreamId::Loops(p.id.clone()))?)?;
        queue.extend(children(&chat));
        people.push(Person {
            id: p.id,
            name: p.name,
            goal: p.goal,
            team: p.team,
            face_seed: p.face_seed,
            bubble: p.bubble,
            backend: p.backend_id,
            model: p.model_id,
            effort: p.effort_id,
            background: p.background_work,
            created: p.created_at,
            updated: p.updated_at,
            archived: p.archived_at,
            chat,
            memory,
        });
    }
    let mut seen = HashSet::new();
    let mut conversations = Vec::new();
    while let Some(thread) = queue.pop_front() {
        if !thread_ok(&thread, &ids) {
            return Err(CORRUPT.into());
        }
        if !seen.insert(thread.clone()) {
            continue;
        }
        if seen.len() > MAX_THREADS {
            return Err(TOO_MUCH.into());
        }
        let stream = StreamId::of_thread(&thread).ok_or(CORRUPT)?;
        if !log.live_cards(&stream).is_empty() {
            return Err(NOT_IDLE.into());
        }
        let lines = lines(&read(log, &stream)?, &ids)?;
        queue.extend(children(&lines));
        conversations.push(Conversation { thread, lines });
    }
    Ok(Pack {
        people,
        jobs,
        conversations,
        lead: room::team_lead(log),
    })
}

struct Writes {
    streams: Vec<(StreamId, Vec<Value>)>,
    roster: Vec<Value>,
}

fn count(n: usize) -> Result<u32, String> {
    n.try_into().map_err(|_| TOO_MUCH.to_owned())
}

fn write(log: &Log, held: &MoveWriter<'_>, stream: &StreamId, v: &Value) -> Result<(), String> {
    held.append(stream, v).map_err(|_| IO)?;
    if *stream == StreamId::Room {
        log.sync(stream).map_err(|_| IO)?;
    }
    Ok(())
}

fn validate_events(data: &[Value]) -> Result<(), String> {
    let mut ids = HashSet::new();
    for e in data {
        if !ids.insert(e["id"].as_str().ok_or(CORRUPT)?) {
            return Err(CORRUPT.into());
        }
    }
    Ok(())
}

fn checked_stream(
    log: &Log,
    stream: StreamId,
    data: Vec<Value>,
    recovering: bool,
) -> Result<(StreamId, Vec<Value>), String> {
    validate_events(&data)?;
    let previous = read(log, &stream)?;
    if !previous.is_empty() && (!recovering || !data.starts_with(&previous)) {
        return Err(IN_USE.into());
    }
    Ok((stream, data.into_iter().skip(previous.len()).collect()))
}

impl Pack {
    pub(super) fn encoded(&self) -> Result<Vec<u8>, String> {
        let data = serde_json::to_vec(self).map_err(|_| CORRUPT)?;
        if data.len() > MAX_BYTES {
            return Err(TOO_MUCH.into());
        }
        Ok(data)
    }
    pub(super) fn describe(
        &self,
        id: String,
        root: String,
        from: HostPin,
        to: HostPin,
    ) -> Result<HomePlan, String> {
        let data = self.encoded()?;
        let messages = self
            .people
            .iter()
            .flat_map(|p| &p.chat)
            .chain(self.conversations.iter().flat_map(|c| &c.lines))
            .filter(|e| matches!(e["kind"].as_str(), Some("user" | "agent" | "peer")))
            .count();
        Ok(HomePlan {
            id,
            root,
            from,
            to,
            digest: digest(&data),
            bytes: count(data.len())?,
            teammates: self
                .people
                .iter()
                .map(|p| linked::plain(&p.name, 64))
                .collect(),
            messages: count(messages)?,
            memories: count(
                self.people
                    .iter()
                    .map(|p| {
                        p.memory.len() + p.chat.iter().filter(|v| v["kind"] == "chapter").count()
                    })
                    .sum(),
            )?,
            background: count(self.people.iter().filter(|p| p.background).count())?,
            schedules: count(self.jobs.iter().filter(|j| j.ended_at.is_none()).count())?,
        })
    }

    pub(super) fn check(&self, plan: &HomePlan) -> Result<(), String> {
        if &self.describe(
            plan.id.clone(),
            plan.root.clone(),
            plan.from.clone(),
            plan.to.clone(),
        )? != plan
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn records(&self, log: &Log, plan: &HomePlan, recovering: bool) -> Result<Writes, String> {
        self.check(plan)?;
        if self.people.len() > MAX_PEOPLE
            || self.conversations.len() > MAX_THREADS
            || self.jobs.len() > MAX_THREADS
        {
            return Err(TOO_MUCH.into());
        }
        let events = read(log, &StreamId::Room)?;
        let people: HashSet<String> = self.people.iter().map(|p| p.id.clone()).collect();
        let mut keys: HashSet<_> = people.iter().map(|id| id.to_ascii_lowercase()).collect();
        if keys.len() != self.people.len() {
            return Err(CORRUPT.into());
        }
        let mut streams = Vec::new();
        let mut roster = Vec::new();
        let mut needed = HashSet::new();
        for p in &self.people {
            if !valid(&p.id) || !workspace_free(log, &p.id) {
                return Err(IN_USE.into());
            }
            let chat = lines(&p.chat, &people)?;
            if chat != p.chat || memories(&p.memory)? != p.memory {
                return Err(CORRUPT.into());
            }
            needed.extend(children(&chat));
            streams.push(checked_stream(
                log,
                StreamId::Tape(p.id.clone()),
                chat,
                recovering,
            )?);
            streams.push(checked_stream(
                log,
                StreamId::Loops(p.id.clone()),
                p.memory.clone(),
                recovering,
            )?);
            let mut event = room::room_event("persona", json!(p.draft(log)?));
            event["homeMove"] = json!(plan.id);
            roster.push(event);
        }
        for job in &self.jobs {
            if !people.contains(&job.persona_id)
                || !crate::hands::uuid(&job.id)
                || !keys.insert(job.id.to_ascii_lowercase())
                || (match job.kind {
                    crate::contract::ScheduleKind::Schedule => {
                        job.when.is_none() || job.calendar.is_some() || job.every.is_some()
                    }
                    crate::contract::ScheduleKind::Loop => {
                        job.when.is_some() || job.calendar.is_some() == job.every.is_some()
                    }
                })
                || job.prompt.trim().is_empty()
                || job.prompt.chars().count() > 8000
                || job.next_at <= 0
                || job.awaiting.is_some()
                || job.from_item.is_some()
                || job.final_firing.is_some()
                || job
                    .every
                    .is_some_and(|e| !(15_000..=604_800_000).contains(&e))
            {
                return Err(CORRUPT.into());
            }
            if let Some(calendar) = &job.calendar {
                crate::session::schedule::calendar::check(calendar)?;
            }
            needed.insert(ThreadId {
                kind: ThreadKind::Job,
                key: job.id.clone(),
                desk: None,
            });
            let mut event = room::room_event("schedule", json!(job));
            event["homeMove"] = json!(plan.id);
            roster.push(event);
        }
        for event in &events {
            if let Some(id) = event["id"].as_str()
                && keys.contains(&id.to_ascii_lowercase())
                && (!recovering || event["homeMove"] != plan.id || !roster.contains(event))
            {
                return Err(IN_USE.into());
            }
        }
        let mut carried = HashSet::new();
        for c in &self.conversations {
            if !thread_ok(&c.thread, &people)
                || !carried.insert(c.thread.clone())
                || lines(&c.lines, &people)? != c.lines
            {
                return Err(CORRUPT.into());
            }
            if c.thread.kind == ThreadKind::Pair {
                needed.insert(c.thread.clone());
            }
            needed.extend(children(&c.lines));
            let stream = StreamId::of_thread(&c.thread).ok_or(CORRUPT)?;
            streams.push(checked_stream(log, stream, c.lines.clone(), recovering)?);
        }
        if carried != needed {
            return Err(CORRUPT.into());
        }
        if let Some(id) = &self.lead
            && people.contains(id)
            && room::team_lead(log).is_none()
        {
            roster.push(json!({"kind":"setting","id":room::TEAM_LEAD,"value":id}));
        }
        roster.push(receipt(plan));
        Ok(Writes { streams, roster })
    }

    pub(super) fn preflight(&self, log: &Log, plan: &HomePlan) -> Result<(), String> {
        self.records(log, plan, false).map(|_| ())
    }

    /// No activation before the signed source retirement. Reentry is
    /// allowed only for exactly the prefix this transfer already wrote.
    pub(super) fn install(
        &self,
        log: &Log,
        plan: &HomePlan,
        held: &MoveWriter<'_>,
    ) -> Result<(), String> {
        let writes = self.records(log, plan, true)?;
        for (stream, lines) in writes.streams {
            if let StreamId::Pair(key) = &stream {
                crate::log::thread::ensure(log.root(), key).map_err(|_| IO)?;
            }
            for event in lines {
                write(log, held, &stream, &event)?;
            }
            log.sync(&stream).map_err(|_| IO)?;
        }
        for event in &writes.roster {
            write(log, held, &StreamId::Room, event)?;
        }
        let after = read(log, &StreamId::Room)?;
        if !writes.roster.iter().all(|e| after.contains(e)) {
            return Err(IO.into());
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn write_first_line(&self, writer: &MoveWriter<'_>) -> Result<(), String> {
        let p = self.people.first().ok_or(CORRUPT)?;
        writer
            .append(
                &StreamId::Tape(p.id.clone()),
                p.chat.first().ok_or(CORRUPT)?,
            )
            .map_err(|_| IO.to_owned())
    }

    pub(super) fn teammate_ids(&self) -> Vec<String> {
        self.people.iter().map(|p| p.id.clone()).collect()
    }

    pub(super) fn ids(&self) -> Vec<String> {
        self.people
            .iter()
            .map(|p| p.id.clone())
            .chain(self.jobs.iter().map(|j| j.id.clone()))
            .collect()
    }

    pub(super) fn retire(
        &self,
        log: &Log,
        plan: &HomePlan,
        held: &MoveWriter<'_>,
    ) -> Result<(), String> {
        self.check(plan)?;
        let roles = self
            .jobs
            .iter()
            .map(|j| ("schedule", &j.id))
            .chain(self.people.iter().map(|p| ("persona", &p.id)));
        for (kind, id) in roles {
            write(
                log,
                held,
                &StreamId::Room,
                &json!({"kind":kind,"id":id,"deleted":true,"homeMove":plan.id}),
            )?;
        }
        if self.lead.is_some() {
            write(
                log,
                held,
                &StreamId::Room,
                &json!({"kind":"setting","id":room::TEAM_LEAD,"deleted":true}),
            )?;
        }
        write(log, held, &StreamId::Room, &receipt(plan))?;
        let after = read(log, &StreamId::Room)?;
        if !self.ids().iter().all(|id| {
            after
                .iter()
                .any(|e| e["id"] == *id && e["deleted"] == true && e["homeMove"] == plan.id)
        }) {
            return Err(IO.into());
        }
        Ok(())
    }
}
