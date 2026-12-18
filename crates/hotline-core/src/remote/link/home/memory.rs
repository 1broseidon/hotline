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

#[derive(Clone, Serialize, Deserialize)]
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

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Conversation {
    thread: ThreadId,
    lines: Vec<Value>,
}

#[derive(Clone, Serialize, Deserialize)]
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

#[cfg(test)]
pub(super) fn snapshot(log: &Log) -> Result<Pack, String> {
    selected(log, None)
}

pub(super) fn selected(log: &Log, chosen: Option<&[String]>) -> Result<Pack, String> {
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
    if let Some(chosen) = chosen {
        if chosen.is_empty() || chosen.len() > MAX_PEOPLE {
            return Err(CHANGED.into());
        }
        roster.retain(|p| chosen.contains(&p.id));
        if roster.len() != chosen.len() {
            return Err(CHANGED.into());
        }
        roster.sort_by(|a, b| a.id.cmp(&b.id));
        if !roster.iter().map(|p| &p.id).eq(chosen) {
            return Err(CHANGED.into());
        }
    }
    let ids: HashSet<_> = roster.iter().map(|p| p.id.clone()).collect();
    jobs.retain(|job| ids.contains(&job.persona_id));
    let mut queue = VecDeque::new();
    for job in &mut jobs {
        if job.ended_at.is_some() {
            job.dispatching = None;
            job.final_firing = None;
            job.awaiting = None;
        }
        if job.final_firing.is_some() || job.awaiting.as_ref().is_some_and(|a| !a.is_empty()) {
            return Err(NOT_IDLE.into());
        }
        if chosen.is_some() {
            let eligible = job.ended_at.is_none()
                && job.paused_on_move != Some(true)
                && job.dispatching.is_none()
                && roster.iter().any(|p| {
                    p.id == job.persona_id
                        && p.archived_at.is_none()
                        && (job.operator_created || p.background_work)
                });
            job.paused_on_move = (!eligible && job.ended_at.is_none()).then_some(true);
            job.operator_created = false;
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
            background: chosen.is_none() && p.background_work,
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
        lead: room::team_lead(log).filter(|lead| chosen.is_none() || ids.contains(lead)),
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
            selection: None,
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
        let mut actual = self.describe(
            plan.id.clone(),
            plan.root.clone(),
            plan.from.clone(),
            plan.to.clone(),
        )?;
        if let Some(selection) = plan.selection.as_ref() {
            if self.teammate_ids() != selection.ids
                || self.agents() != selection.agents
                || self.running() != selection.running
                || self.people.iter().any(|p| p.background)
                || self.jobs.iter().any(|j| j.operator_created)
                || self
                    .lead
                    .as_ref()
                    .is_some_and(|id| !selection.ids.contains(id))
                || (selection.resume && selection.running.is_empty())
            {
                return Err(CHANGED.into());
            }
            actual.schedules = count(selection.running.len())?;
            actual.selection = Some(selection.clone());
        }
        if &actual != plan {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn records(&self, log: &Log, plan: &HomePlan, recovering: bool) -> Result<Writes, String> {
        self.check(plan)?;
        if let Some(selection) = &plan.selection {
            for agent in &selection.agents {
                if agent != crate::driver::HOTLINE_BACKEND_ID
                    && !crate::driver::acp::registry::known(log.root(), agent)
                        .is_some_and(|b| b.id == *agent && b.unavailable.is_none())
                {
                    return Err("Install the teammate’s agent on the destination first.".into());
                }
            }
            return self
                .arriving(&plan.id, selection.resume)?
                .validated(log, plan, recovering);
        }
        self.validated(log, plan, recovering)
    }

    fn validated(&self, log: &Log, plan: &HomePlan, recovering: bool) -> Result<Writes, String> {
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
            if plan.selection.is_some()
                && [
                    StreamId::Inbox(p.id.clone()),
                    StreamId::Asides(p.id.clone()),
                ]
                .into_iter()
                .any(|s| !read(log, &s).is_ok_and(|v| v.is_empty()))
            {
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
                        job.when.is_some()
                            || job.every.is_none()
                            || (job.calendar.is_some() && job.every != Some(86_400_000))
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
        if plan.selection.is_none()
            && let Some(id) = &self.lead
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
    pub(super) fn write_first_line(
        &self,
        writer: &MoveWriter<'_>,
        plan: &HomePlan,
    ) -> Result<(), String> {
        let data;
        let source = if let Some(s) = &plan.selection {
            data = self.arriving(&plan.id, s.resume)?;
            &data
        } else {
            self
        };
        let p = source.people.first().ok_or(CORRUPT)?;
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
        #[cfg(test)] cut_after_first: bool,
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
            #[cfg(test)]
            if cut_after_first {
                return Err(IO.into());
            }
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

/// Use a fresh local incarnation even on a return. Deterministic IDs let
/// interrupted writes resume without ever reusing a folder, grant or job.
pub(super) fn arrival(transfer: &str, id: &str) -> String {
    let hash = Sha256::digest(format!("hotline-arrival-v2/{transfer}/{id}").as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash[..16]);
    uuid::Builder::from_random_bytes(bytes)
        .into_uuid()
        .to_string()
}

fn redirect(transfer: &str, thread: &mut ThreadId) -> Result<(), String> {
    thread.key = if thread.kind == ThreadKind::Pair {
        let (a, b) = paths::thread_participants(&thread.key).ok_or(CORRUPT)?;
        paths::thread_key(&arrival(transfer, a), &arrival(transfer, b)).ok_or(CORRUPT)?
    } else {
        if !crate::hands::uuid(&thread.key) {
            return Err(CORRUPT.into());
        }
        arrival(transfer, &thread.key)
    };
    Ok(())
}

fn remap(transfer: &str, events: &mut [Value], people: &HashSet<String>) -> Result<(), String> {
    for event in events {
        if let Some(mut link) = Link::read(event) {
            if !thread_ok(&link.thread, people)
                || link
                    .persona_id
                    .as_ref()
                    .is_some_and(|p| !people.contains(p))
            {
                return Err(CORRUPT.into());
            }
            redirect(transfer, &mut link.thread)?;
            link.persona_id = link.persona_id.map(|id| arrival(transfer, &id));
            *event = link.event();
        } else if event["kind"] == "peer" {
            for key in ["from", "to"] {
                if let Some(id) = event[key].as_str().filter(|id| people.contains(*id)) {
                    event[key] = json!(arrival(transfer, id));
                }
            }
        }
    }
    Ok(())
}

impl Pack {
    pub(super) fn agents(&self) -> Vec<String> {
        self.people.iter().map(|p| p.backend.clone()).collect()
    }

    pub(super) fn running(&self) -> Vec<ScheduledJob> {
        self.jobs
            .iter()
            .filter(|j| {
                j.ended_at.is_none() && j.paused_on_move != Some(true) && j.dispatching.is_none()
            })
            .cloned()
            .collect()
    }

    fn arriving(&self, transfer: &str, resume: bool) -> Result<Self, String> {
        let people: HashSet<_> = self.teammate_ids().into_iter().collect();
        let mut next = self.clone();
        for person in &mut next.people {
            if !valid(&person.id) {
                return Err(CORRUPT.into());
            }
            for event in &mut person.memory {
                let mut item = loops::read(event).ok_or(CORRUPT)?;
                item.job_id = item
                    .job_id
                    .filter(|id| {
                        self.jobs
                            .iter()
                            .any(|job| job.persona_id == person.id && job.id == *id)
                    })
                    .map(|id| arrival(transfer, &id));
                *event = loops::line(&item);
            }
            person.id = arrival(transfer, &person.id);
            remap(transfer, &mut person.chat, &people)?;
        }
        for job in &mut next.jobs {
            if !crate::hands::uuid(&job.id) || !people.contains(&job.persona_id) {
                return Err(CORRUPT.into());
            }
            job.id = arrival(transfer, &job.id);
            job.persona_id = arrival(transfer, &job.persona_id);
            // The only background authorization is the destination owner's
            // explicit decision for the reviewed, still outstanding jobs.
            job.operator_created = resume
                && job.ended_at.is_none()
                && job.paused_on_move != Some(true)
                && job.dispatching.is_none();
            job.paused_on_move = (!job.operator_created && job.ended_at.is_none()).then_some(true);
        }
        for conversation in &mut next.conversations {
            if !thread_ok(&conversation.thread, &people) {
                return Err(CORRUPT.into());
            }
            if conversation.thread.kind == ThreadKind::Pair {
                let (first, second) =
                    paths::thread_participants(&conversation.thread.key).ok_or(CORRUPT)?;
                // The sorted pair's first participant is always the user.
                if arrival(transfer, first) > arrival(transfer, second) {
                    for event in &mut conversation.lines {
                        match event["kind"].as_str() {
                            Some("user") => event["kind"] = json!("agent"),
                            Some("agent") => event["kind"] = json!("user"),
                            _ => {}
                        }
                    }
                }
            }
            redirect(transfer, &mut conversation.thread)?;
            remap(transfer, &mut conversation.lines, &people)?;
        }
        next.lead = None;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_pair_keeps_its_authors_in_both_destination_orders() {
        let scratch = tempfile::tempdir().unwrap();
        let log = Log::open(scratch.path());
        for id in ["ada", "bob"] {
            crate::session::tests::enrol(&log, &crate::session::tests::persona(id));
        }
        let key = paths::thread_key("ada", "bob").unwrap();
        crate::log::thread::ensure(log.root(), &key).unwrap();
        for (id, kind) in [("ada", "user"), ("bob", "agent")] {
            log.append(
                &StreamId::Pair(key.clone()),
                &json!({"kind":kind,"text":id,"id":id,"ts":1}),
            )
            .unwrap();
        }
        let pack = selected(&log, Some(&["ada".into(), "bob".into()])).unwrap();
        let mut orders = HashSet::new();
        for transfer in (0..32).map(|i| i.to_string()) {
            let arrived = pack.arriving(&transfer, false).unwrap();
            let convo = &arrived.conversations[0];
            let (first, second) = paths::thread_participants(&convo.thread.key).unwrap();
            orders.insert(first == arrival(&transfer, "ada"));
            assert_eq!(convo.lines.len(), 2);
            for event in &convo.lines {
                let author = if event["kind"] == "user" {
                    first
                } else {
                    second
                };
                assert_eq!(author, arrival(&transfer, event["text"].as_str().unwrap()));
            }
        }
        assert_eq!(orders.len(), 2);
    }
}
