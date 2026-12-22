//! Subscriptions: a stream's snapshot, its events and its live deltas.

use super::phone::{
    PHONE_WINDOW, desk_budget, link_as_sent, opening_start, phone_event, snapshot_shaped,
};
use super::seat::Seat;
use super::socket::{FORBIDDEN, Outbox, Refused, UNKNOWN_TEAMMATE, UNREADABLE, reply};
use super::{Agents, RoomHandle, roster, schedules, send};
use crate::contract::{DeltaKind, StreamDelta, Target, ViewName};
use crate::contract::{ThreadId, ThreadKind};
use crate::log::{Log, StreamId};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;

/// Opens a subscription.
///
/// The acknowledgement is queued before the task that forwards the stream
/// exists, because a task the runtime starts on another thread would
/// otherwise be free to queue its snapshot first, and a client is promised
/// `ok`, then one snapshot, then events. Inside that task the fold and its
/// broadcast receiver come from the same writer lock, with no gap or overlap.
pub(super) fn subscribe(
    id: i64,
    frame: &Value,
    seat: Seat,
    desk: &Agents,
    sender: &Outbox,
    subscriptions: &mut HashMap<i64, JoinHandle<()>>,
) -> Result<(), Refused> {
    let Agents { log, room, parts } = desk;
    let target: Target = serde_json::from_value(frame["sub"].clone())
        .map_err(|error| format!("That is not something to subscribe to: {error}."))?;
    let remote_work = seat != Seat::Desk
        && matches!(
            target,
            Target::View(ViewName::ComputerAccess | ViewName::DeskAsks | ViewName::DeskAnswers)
        );
    if !seat.permits_sub(&target)
        || (remote_work
            && !sender
                .work_owner
                .as_ref()
                .is_some_and(crate::remote::Phone::owns_work))
    {
        return Err(Refused::because(
            FORBIDDEN,
            "That seat may not subscribe to that.",
        ));
    }
    // A task that ended on its own — the stream closed, the socket's writer
    // went away — still occupies this map unless we notice. Reusing the id
    // would otherwise be "already open" for a subscription that will never
    // deliver.
    subscriptions.retain(|_, handle| !handle.is_finished());
    if seat == Seat::Phone && subscriptions.len() >= 8 {
        return Err(String::from("A phone can open at most eight subscriptions.").into());
    }
    if subscriptions.contains_key(&id) {
        return Err(format!("Subscription {id} is already open.").into());
    }

    let stream = match target {
        Target::Call(call_id) => {
            let voice = parts
                .voice
                .as_ref()
                .ok_or_else(|| "Voice is not available on this desk.".to_string())?;
            let (before, mut events) = voice.subscribe(&call_id)?;
            // The subscription is replayed by both clients after reconnecting.
            // An ended call still supplies its terminal snapshot.
            if !matches!(
                before,
                crate::contract::VoiceEvent::State {
                    state: crate::contract::VoiceState::Ended,
                    ..
                }
            ) {
                voice.bind_connection(
                    call_id.clone(),
                    &sender.call_owner,
                    std::sync::Arc::new(sender.call_writer.clone()),
                    sender.cancel.clone(),
                    sender.pairing_cancel.clone(),
                )?;
            }
            let (snapshot, _) = voice.subscribe(&call_id)?;
            reply(sender, id, Ok(Value::Null));
            if !send(sender, json!({"sub": id, "snapshot": [snapshot]})) {
                return Ok(());
            }
            let sender = sender.clone();
            subscriptions.insert(
                id,
                tokio::spawn(async move {
                    loop {
                        match events.recv().await {
                            Ok(event) => {
                                let ended = matches!(
                                    event,
                                    crate::contract::VoiceEvent::State {
                                        state: crate::contract::VoiceState::Ended,
                                        ..
                                    }
                                );
                                if !send(&sender, json!({"sub": id, "event": event})) || ended {
                                    break;
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => {
                                // Missing a clip changes what was said. Reconnect for a fresh state.
                                sender.cancel.cancel();
                                break;
                            }
                            Err(broadcast::error::RecvError::Closed) => break,
                        }
                    }
                }),
            );
            return Ok(());
        }
        // The list is read before the subscription is acknowledged, because a
        // teammate the room does not hold, or a room that cannot be read, is
        // a refusal — never `ok` followed by an empty list. The room stream
        // is subscribed to first, so a job that lands between the read and
        // the view's first wait is still seen.
        Target::Schedules(persona_id) => {
            let room_events = log.subscribe(&StreamId::Room);
            let shown =
                schedules::read(log, &persona_id).map_err(|unreadable| match unreadable {
                    schedules::Unreadable::NoTeammate(error) => {
                        Refused::because(UNKNOWN_TEAMMATE, error)
                    }
                    schedules::Unreadable::Failed(error) => Refused::because(UNREADABLE, error),
                })?;
            reply(sender, id, Ok(Value::Null));
            if !send(sender, json!({ "sub": id, "snapshot": shown })) {
                return Ok(());
            }
            let view = schedules::view(
                id,
                persona_id,
                log.clone(),
                room_events,
                shown,
                sender.clone(),
            );
            subscriptions.insert(id, tokio::spawn(view));
            return Ok(());
        }
        // As the schedules view: read before the acknowledgement, with the
        // changes it follows subscribed to first.
        Target::Inbox(persona_id) => {
            let infos = room.subscribe_info();
            let shown = super::inbox::read(log, &persona_id)
                .map_err(|error| Refused::because(UNKNOWN_TEAMMATE, error))?;
            reply(sender, id, Ok(Value::Null));
            if !send(sender, json!({ "sub": id, "snapshot": shown })) {
                return Ok(());
            }
            let view =
                super::inbox::view(id, persona_id, log.clone(), infos, shown, sender.clone());
            subscriptions.insert(id, tokio::spawn(view));
            return Ok(());
        }
        Target::Loops(persona_id) => {
            let loop_events = log.subscribe(&StreamId::Loops(persona_id.clone()));
            let room_events = log.subscribe(&StreamId::Room);
            let shown =
                super::loops::read(log, &persona_id).map_err(|unreadable| match unreadable {
                    super::loops::Unreadable::NoTeammate(error) => {
                        Refused::because(UNKNOWN_TEAMMATE, error)
                    }
                    super::loops::Unreadable::Failed(error) => Refused::because(UNREADABLE, error),
                })?;
            reply(sender, id, Ok(Value::Null));
            if !send(sender, json!({ "sub": id, "snapshot": shown })) {
                return Ok(());
            }
            let view = super::loops::view(
                id,
                persona_id,
                log.clone(),
                loop_events,
                room_events,
                shown,
                sender.clone(),
            );
            subscriptions.insert(id, tokio::spawn(view));
            return Ok(());
        }
        Target::View(ViewName::ComputerAccess) => {
            let mut activity = parts
                .remote
                .upgrade()
                .ok_or_else(|| "Computer access is unavailable.".to_owned())?
                .watch_access();
            reply(sender, id, Ok(Value::Null));
            let out = sender.clone();
            subscriptions.insert(
                id,
                tokio::spawn(async move {
                    loop {
                        let snapshot = activity.borrow_and_update().clone();
                        if remote_work
                            && !out
                                .work_owner
                                .as_ref()
                                .is_some_and(crate::remote::Phone::owns_work)
                        {
                            out.cancel.cancel();
                            break;
                        }
                        if !send(&out, json!({"sub":id, "snapshot":snapshot}))
                            || activity.changed().await.is_err()
                        {
                            break;
                        }
                    }
                }),
            );
            return Ok(());
        }
        Target::View(ViewName::DeskAsks) => {
            // The seat is one of the person's that may answer: while it
            // watches, this desk counts someone as there to answer.
            let (mut asks, answering) = parts
                .remote
                .upgrade()
                .ok_or_else(|| "Computer access is unavailable.".to_owned())?
                .answer_asks();
            reply(sender, id, Ok(Value::Null));
            let out = sender.clone();
            subscriptions.insert(
                id,
                tokio::spawn(async move {
                    let _answering = answering;
                    loop {
                        let snapshot = asks.borrow_and_update().clone();
                        if remote_work
                            && !out
                                .work_owner
                                .as_ref()
                                .is_some_and(crate::remote::Phone::owns_work)
                        {
                            out.cancel.cancel();
                            break;
                        }
                        if !send(&out, json!({"sub":id, "snapshot":snapshot}))
                            || asks.changed().await.is_err()
                        {
                            break;
                        }
                    }
                }),
            );
            return Ok(());
        }
        Target::View(ViewName::DeskAnswers) => {
            let mut answered = parts
                .remote
                .upgrade()
                .ok_or_else(|| "Computer access is unavailable.".to_owned())?
                .watch_answered();
            reply(sender, id, Ok(Value::Null));
            let out = sender.clone();
            subscriptions.insert(
                id,
                tokio::spawn(async move {
                    loop {
                        let snapshot = answered.borrow_and_update().clone();
                        if remote_work
                            && !out
                                .work_owner
                                .as_ref()
                                .is_some_and(crate::remote::Phone::owns_work)
                        {
                            out.cancel.cancel();
                            break;
                        }
                        if !send(&out, json!({"sub":id, "snapshot":snapshot}))
                            || answered.changed().await.is_err()
                        {
                            break;
                        }
                    }
                }),
            );
            return Ok(());
        }
        Target::View(ViewName::SpaceMembers) => {
            let remote = parts
                .remote
                .upgrade()
                .ok_or_else(|| "Space members are unavailable.".to_owned())?;
            let mut changed = remote.watch_members();
            let weak = parts.remote.clone();
            reply(sender, id, Ok(Value::Null));
            let out = sender.clone();
            subscriptions.insert(
                id,
                tokio::spawn(async move {
                    loop {
                        let _ = changed.borrow_and_update();
                        let Some(remote) = weak.upgrade() else {
                            break;
                        };
                        let snapshot = remote.space_members_served();
                        drop(remote);
                        if !send(&out, json!({"sub": id, "snapshot": snapshot}))
                            || changed.changed().await.is_err()
                        {
                            break;
                        }
                    }
                }),
            );
            return Ok(());
        }
        Target::View(ViewName::Roster) => {
            reply(sender, id, Ok(Value::Null));
            let room_events = log.subscribe(&StreamId::Room);
            let infos = room.subscribe_info();
            let view = roster::view(
                id,
                log.clone(),
                room.clone(),
                room_events,
                infos,
                sender.clone(),
            );
            subscriptions.insert(id, tokio::spawn(view));
            return Ok(());
        }
        Target::Room => StreamId::Room,
        Target::Tape(persona_id) => StreamId::Tape(persona_id),
        Target::Thread(key) => StreamId::Pair(key),
        Target::ThreadId(thread) => {
            StreamId::of_thread(&thread).expect("every thread has a stream")
        }
        Target::Run(id) => StreamId::Run(id),
        Target::Side(id) => StreamId::Side(id),
    };

    // A teammate's conversation is read while the room keeps the teammate,
    // on the team or archived, as `file.read` and `thread.page` are: a
    // deleted teammate's tape stays on disk, and no seat opens it. The room
    // is subscribed to before the check, so a delete that lands between the
    // check and the stream's first wait is still seen and ends it.
    let owner = teammate_of(log, &stream).map(|persona_id| Owner {
        room_events: Some(log.subscribe(&StreamId::Room)),
        persona_id,
    });
    if let Some(owner) = &owner {
        super::commands::persona::kept_teammate(log, &owner.persona_id)
            .map_err(|error| Refused::because(UNKNOWN_TEAMMATE, error))?;
    }

    reply(sender, id, Ok(Value::Null));
    // A phone shows the last lines of a thread, as many as it asked for.
    let window = frame
        .get("window")
        .and_then(Value::as_u64)
        .map(|window| (window as usize).clamp(1, PHONE_WINDOW));
    let forward = stream_events(
        id,
        stream,
        owner,
        window,
        seat,
        log.clone(),
        room.clone(),
        sender.clone(),
    );
    subscriptions.insert(id, tokio::spawn(forward));
    Ok(())
}

/// A page of older lines, and the most one may ask for.
const TAPE_PAGE: usize = 400;
const TAPE_PAGE_MAX: usize = 2_000;
/// Context kept above a line a page was asked to reach.
const THROUGH_CONTEXT: usize = 40;

/// The lines of a thread's stream before `before`, oldest first: a page of
/// `limit`, or back to a little above `through` when that line is further up.
/// A `before` the stream does not hold answers an empty page, not an error: the
/// line may have been rewritten out, and the window then simply stops.
pub(super) fn thread_page(
    log: &Log,
    stream: &StreamId,
    before: &str,
    limit: Option<i64>,
    through: Option<&str>,
    threads2: bool,
) -> Value {
    let limit = limit
        .and_then(|limit| usize::try_from(limit).ok())
        .unwrap_or(TAPE_PAGE)
        .clamp(1, TAPE_PAGE_MAX);
    // The page alone, not the whole stream: a long tape is read from the
    // page down, not from its first line.
    let Some((lines, more)) = log.page(stream, before, limit, through, THROUGH_CONTEXT) else {
        return json!({ "events": [], "more": false });
    };
    let page: Vec<Value> = lines
        .into_iter()
        .map(|event| link_as_sent(event, threads2))
        .collect();
    json!({ "events": page, "more": more })
}

/// A page as a desk or owner seat is sent it: within the budget its opening
/// has (see [`desk_budget`]), the newest lines kept, and `more` when lines
/// were left out, since they are still above.
pub(super) fn desk_page(mut page: Value) -> Value {
    if let Some(events) = page.get_mut("events").and_then(Value::as_array_mut) {
        let (kept, cut) = desk_budget(std::mem::take(events));
        *events = kept;
        if cut {
            page["more"] = Value::Bool(true);
        }
    }
    page
}

/// The teammate whose conversation a stream is: a tape is its own, and a
/// side thread, a run, a job and a call are the one their link names. None
/// for a stream that is no one teammate's — the room, a pair (two teammates
/// share it, and either may be on a linked desk), the voice dispatcher's
/// tape (the desk's, never a teammate's), or a thread with no link naming
/// its teammate, such as a run written before links said whose it was.
pub(super) fn teammate_of(log: &Log, stream: &StreamId) -> Option<String> {
    let linked = |thread: ThreadId| log.thread_link(&thread)?.persona_id;
    let teammate = match stream {
        StreamId::Tape(persona_id) => Some(persona_id.clone()),
        StreamId::Side(key) => linked(ThreadId::side(key)),
        StreamId::Run(key) => linked(ThreadId::run(key)),
        StreamId::Job(key) => linked(ThreadId::job(key)),
        StreamId::Call(key) => linked(ThreadId::call(key)),
        _ => None,
    };
    teammate.filter(|persona_id| persona_id != super::seat::VOICE_DISPATCHER)
}

/// Refuses a read of a stream's lines when the teammate they belong to
/// ([`teammate_of`]) is no longer kept: what a subscription is refused, a
/// page (`thread.page`, `tape.page`) is refused too.
pub(super) fn readable(log: &Log, stream: &StreamId) -> Result<(), String> {
    match teammate_of(log, stream) {
        Some(persona_id) => super::commands::persona::kept_teammate(log, &persona_id).map(drop),
        None => Ok(()),
    }
}

/// Whether the room no longer keeps `persona_id`: deleted, or moved to
/// another desk. An archived teammate is kept.
fn gone(log: &Log, persona_id: &str) -> bool {
    super::commands::persona::kept_teammate(log, persona_id).is_err()
}

/// The teammate a stream's lines belong to, and the room stream that says
/// when it is deleted, subscribed to before the stream was checked.
struct Owner {
    persona_id: String,
    room_events: Option<broadcast::Receiver<Value>>,
}

impl Owner {
    /// Whether a room event can have taken this teammate off the room.
    fn concerns(&self, event: &Value) -> bool {
        concerns(&self.persona_id, event)
    }

    /// Whether the teammate is gone, by what the room stream has already
    /// said: every room event waiting is read, without waiting for more,
    /// and the room is asked only when one concerns this teammate or some
    /// were missed. So a line or a word already queued behind a delete is
    /// never sent ahead of it. Costs a `try_recv` per line forwarded, and a
    /// read of the room's cached fold only when its record moved.
    fn revoked(&mut self, log: &Log) -> bool {
        use broadcast::error::TryRecvError;
        let Some(room_events) = self.room_events.as_mut() else {
            return false;
        };
        let mut moved = false;
        loop {
            match room_events.try_recv() {
                Ok(event) => moved |= concerns(&self.persona_id, &event),
                Err(TryRecvError::Lagged(_)) => moved = true,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Closed) => {
                    self.room_events = None;
                    moved = true;
                    break;
                }
            }
        }
        moved && gone(log, &self.persona_id)
    }

    /// The same, and the room asked whatever the stream said: after a read
    /// that awaited, before its lines are sent.
    fn revoked_now(&mut self, log: &Log) -> bool {
        self.revoked(log) || gone(log, &self.persona_id)
    }
}

/// Whether a room event is `persona_id`'s own record, rewritten or
/// tombstoned: the only kind that can take it off the room.
fn concerns(persona_id: &str, event: &Value) -> bool {
    event.get("kind").and_then(Value::as_str) == Some("persona")
        && event.get("id").and_then(Value::as_str) == Some(persona_id)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one subscription's task, handed each thing it forwards from"
)]
async fn stream_events(
    id: i64,
    stream: StreamId,
    // The teammate whose conversation this is, and the room stream that
    // says when it is deleted.
    mut owner: Option<Owner>,
    window: Option<usize>,
    seat: Seat,
    log: Log,
    room: Arc<dyn RoomHandle>,
    sender: Outbox,
) {
    let phone = || seat == Seat::Phone || sender.lean();
    // Off the async workers: a window is a short read, but a stream nothing
    // has read since the desk opened is read whole the first time.
    let open = |window| {
        let (log, stream, phone) = (log.clone(), stream.clone(), phone());
        tokio::task::spawn_blocking(move || opening(&log, &stream, phone, window))
    };
    // Ends the subscription with `removed` when its teammate is gone, as the
    // schedules, inbox and loops views end: before anything more of its
    // conversation is sent, and nothing after. Whether it ended. `now` asks
    // the room whatever the room stream said, after a read that awaited.
    let removed = |owner: &mut Option<Owner>, now: bool| {
        let Some(owner) = owner else {
            return false;
        };
        let gone = if now {
            owner.revoked_now(&log)
        } else {
            owner.revoked(&log)
        };
        if gone {
            send(&sender, json!({ "sub": id, "removed": owner.persona_id }));
        }
        gone
    };
    let Ok((initial, mut events)) = open(window).await else {
        return;
    };
    // Deleted while the opening was read: the lines are not sent.
    if removed(&mut owner, true) {
        return;
    }
    let mut deltas = match &stream {
        StreamId::Tape(_) | StreamId::Side(_) | StreamId::Run(_) | StreamId::Job(_) => {
            Some(room.subscribe_deltas())
        }
        _ => None,
    };
    let scope = delta_scope(&stream);
    // A snapshot whose older lines were left out for its budget says so, so
    // the window offers them however few lines it opened with. Only then:
    // every other snapshot is the frame it has always been.
    let snapshot = |events, window| {
        let window = if phone() { window } else { None };
        let (events, more) = snapshot_shaped(events, &stream, phone(), window, sender.threads2());
        let mut frame = json!({ "sub": id, "snapshot": events });
        if more {
            frame["more"] = Value::Bool(true);
        }
        frame
    };
    if !send(&sender, snapshot(initial, window)) {
        return;
    }

    loop {
        let delta = async {
            match deltas.as_mut() {
                Some(deltas) => deltas.recv().await,
                None => std::future::pending().await,
            }
        };
        let room_event = async {
            match owner.as_mut().and_then(|owner| owner.room_events.as_mut()) {
                Some(room_events) => room_events.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => {
                    if removed(&mut owner, false) {
                        return;
                    }
                    let event = if stream == StreamId::Room { crate::mcp::public_room_event(event) } else { link_as_sent(event, sender.threads2()) };
                    let tool = event["kind"] == "tool";
                    let frame = json!({ "sub": id, "event": if phone() { phone_event(event) } else { event } });
                    let sent = if tool {
                        sender.send_droppable(frame.to_string()).is_ok()
                    } else {
                        send(&sender, frame)
                    };
                    if !sent {
                        return;
                    }
                }
                // Too far behind to be told what it missed, so it is told
                // the current window instead. A phone replaces its snapshot,
                // so recover its full window, not a small background seed.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    if removed(&mut owner, true) {
                        return;
                    }
                    let Ok((current, following)) = open(None).await else {
                        return;
                    };
                    #[cfg(test)]
                    hold::wait(log.root()).await;
                    // Deleted while the window was read again: not sent.
                    if removed(&mut owner, true) {
                        return;
                    }
                    events = following;
                    if !send(&sender, snapshot(current, None)) {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => return,
            },
            delta = delta => match delta {
                // The phone draws words; a download ring is the desk's.
                Ok(StreamDelta::ComputerPull { .. }) if phone() => {}
                Ok(delta) => {
                    if removed(&mut owner, false) {
                        return;
                    }
                    let heard = scope.as_ref().and_then(|scope| delta_for(delta, scope, sender.threads2()));
                    if let Some(heard) = heard
                        && sender
                            .send_droppable(json!({ "sub": id, "ephemeral": heard }).to_string())
                            .is_err()
                    {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                // Nothing to recover: a delta nobody saw is a few characters
                // the durable line will carry anyway.
                Err(broadcast::error::RecvError::Closed) => deltas = None,
            },
            // Only this teammate's record can take it off the room, and a
            // room event nobody could read might have been its tombstone.
            room_event = room_event => match room_event {
                Ok(event) => {
                    if owner.as_ref().is_some_and(|owner| owner.concerns(&event))
                        && removed(&mut owner, true)
                    {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    if removed(&mut owner, true) {
                        return;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => {
                    if let Some(owner) = owner.as_mut() {
                        owner.room_events = None;
                    }
                }
            },
        }
    }
}

/// The lines a seat opens a stream with, and the events after them. The log
/// is asked for those lines alone, not the whole stream: a long tape's window
/// costs the window, and appends do not wait behind a read of everything
/// before it.
fn opening(
    log: &Log,
    stream: &StreamId,
    phone: bool,
    window: Option<usize>,
) -> (Vec<Value>, broadcast::Receiver<Value>) {
    match opening_start(stream, phone, window) {
        Some(start) => log.snapshot_tail(stream, start),
        None => log.snapshot(stream),
    }
}

/// The thread whose words a stream's subscription hears live: a tape is the
/// teammate's DM, a side thread, a run and a job their own. None for a stream
/// that has no live words.
fn delta_scope(stream: &StreamId) -> Option<ThreadId> {
    match stream {
        StreamId::Tape(persona_id) => Some(ThreadId::dm(persona_id)),
        StreamId::Side(side_id) => Some(ThreadId::side(side_id)),
        StreamId::Run(run_id) => Some(ThreadId::run(run_id)),
        StreamId::Job(job_id) => Some(ThreadId::job(job_id)),
        _ => None,
    }
}

/// A delta as this subscription's client is sent it, or none when it is not
/// this thread's. A client that declared `threads2` is sent a `ThreadDelta`;
/// one that did not is sent the shape its kind has always had, and for a kind
/// that never had one, nothing. Never the other way round, so a side thread's
/// words cannot land in the teammate's main conversation.
fn delta_for(delta: StreamDelta, scope: &ThreadId, threads2: bool) -> Option<StreamDelta> {
    match delta {
        StreamDelta::ThreadDelta {
            thread,
            message_id,
            kind,
            text,
        } if thread == *scope => {
            if threads2 {
                return Some(StreamDelta::ThreadDelta {
                    thread,
                    message_id,
                    kind,
                    text,
                });
            }
            let text_kind = kind == DeltaKind::Text;
            match (thread.kind, text_kind) {
                (ThreadKind::Dm, true) => Some(StreamDelta::AgentDelta {
                    persona_id: thread.key,
                    message_id,
                    text,
                }),
                (ThreadKind::Dm, false) => Some(StreamDelta::ThoughtDelta {
                    persona_id: thread.key,
                    message_id,
                    text,
                }),
                (ThreadKind::Side, true) => Some(StreamDelta::SideAgentDelta {
                    side_id: thread.key,
                    message_id,
                    text,
                }),
                (ThreadKind::Side, false) => Some(StreamDelta::SideThoughtDelta {
                    side_id: thread.key,
                    message_id,
                    text,
                }),
                _ => None,
            }
        }
        StreamDelta::ComputerPull { ref persona_id, .. }
            if scope.kind == ThreadKind::Dm && *persona_id == scope.key =>
        {
            Some(delta)
        }
        // The older shapes are what a `ThreadDelta` is sent as. The room
        // broadcasts only the one, so none of them is a thread's to forward.
        _ => None,
    }
}

/// A test's hold on a stream between reading its recovered window and
/// sending it, so a delete can land exactly there.
#[cfg(test)]
pub(super) mod hold {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, PoisonError};
    use tokio::sync::Notify;

    /// `reached` is told when a stream on that data directory has read its
    /// recovered window; the stream then waits for `resume`.
    #[derive(Clone, Default)]
    pub(in crate::wire) struct Hold {
        pub reached: Arc<Notify>,
        pub resume: Arc<Notify>,
    }

    static HOLDS: Mutex<Option<HashMap<PathBuf, Hold>>> = Mutex::new(None);

    pub(in crate::wire) fn set(root: &Path) -> Hold {
        let hold = Hold::default();
        HOLDS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert(root.to_path_buf(), hold.clone());
        hold
    }

    pub(in crate::wire) async fn wait(root: &Path) {
        let hold = HOLDS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|holds| holds.get(root).cloned());
        if let Some(hold) = hold {
            hold.reached.notify_one();
            hold.resume.notified().await;
        }
    }
}
