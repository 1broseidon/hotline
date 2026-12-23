//! Home-side adapter. The session supplies the actor and original line.
//! The destination is explicit. No tool here can fall back to local files.
use super::Room;
use crate::{
    contract::{LinkSide, Reach, SpaceMemberKind},
    driver::CapabilityLease,
    hands::{
        self, Call, DENIED, INVALID, OFFLINE,
        journal::{Journal, Record},
    },
    linked::{self, CallError},
};
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

impl Room {
    pub(crate) fn has_space_desks(&self) -> bool {
        crate::spaces::current(&self.log).is_some() && crate::members::digest(&self.log).is_some()
    }

    fn live_desk(&self, desk: &str) -> Option<u64> {
        self.desk_standing(desk)
            .ok()
            .map(|(generation, _)| generation)
    }

    /// Whether `desk` can be asked now, with its live channel's generation
    /// and what kind of member it is, or the one true reason it cannot,
    /// as `desk_list` says it. Asked in this order, so the reason is the
    /// first thing in the way.
    fn desk_standing(&self, desk: &str) -> Result<(u64, SpaceMemberKind), &'static str> {
        let generation = self.links.live_generation(desk).ok_or(WHY_OFFLINE)?;
        let link = linked::confirmed_record(&self.log, desk).ok_or(WHY_NOT_MEMBER)?;
        let members = crate::members::members(&self.log, &crate::remote::members::verify)
            .ok()
            .flatten()
            .ok_or(WHY_NOT_MEMBER)?;
        let member = link
            .key
            .as_deref()
            .and_then(|key| members.trusts(key))
            .filter(|member| member.subject.id == desk)
            .ok_or(WHY_NOT_MEMBER)?;
        if self.links.members_root(desk).as_deref() != Some(members.root()) {
            return Err(WHY_NOT_MEMBER);
        }
        if !members.comms
            || self.link_side(desk) != Some(LinkSide::On)
            || self.links.theirs(desk) != Some(LinkSide::On)
        {
            return Err(WHY_COMMS_OFF);
        }
        if self.links.takes(desk, linked::DESK_MCP) != Some(true)
            || self.links.takes(desk, linked::DESK_WORK) != Some(true)
        {
            return Err(WHY_UPDATE);
        }
        // A server from before servers hosted work refuses every request,
        // so it is not asked: the person updates it.
        if member.kind == SpaceMemberKind::Server
            && self.links.takes(desk, linked::DESK_HOST) != Some(true)
        {
            return Err(WHY_SERVER_UPDATE);
        }
        Ok((generation, member.kind))
    }

    /// How far a teammate's `desk_` tools reach on another desk: its
    /// Whole machine, whichever agent it runs on. Off is its own folder
    /// there.
    pub(crate) fn desk_reach(&self, who: &str) -> Reach {
        self.reach_of(who)
    }

    /// One call of a `desk_` tool: `list`, or one of the seven tools with
    /// the desk it runs on. Answers what the model reads.
    pub(crate) async fn desk_tool(
        &self,
        who: &str,
        lease: &CapabilityLease,
        tool: &str,
        args: &Value,
    ) -> Result<String, String> {
        lease.check()?;
        let (turn, stop) = self.desk_turn(who)?;
        if self.held_after_restore() || !hands::uuid(&turn) {
            return Err(DENIED.into());
        }
        // The teammate's reach as it stands now, for the desk to apply.
        let call = UserCall {
            room: self,
            who,
            turn: &turn,
            lease,
            stop,
            reach: self.reach_of(who),
        };
        let space = crate::spaces::stored(&self.log)?.ok_or(OFFLINE)?;
        let desks: Vec<linked::Record> = linked::records(&self.log)
            .into_iter()
            .filter(|d| d.confirmed_in(Some(&space)))
            .collect();
        let text = if tool == "list" {
            if args.as_object().is_none_or(|args| !args.is_empty()) {
                return Err(INVALID.into());
            }
            let listed = join_all(desks.iter().map(|d| call.discover(d))).await;
            json!({"desks":listed,"note":"Work only on a desk listed with canWork true. For any other, stop and tell the person why."}).to_string()
        } else {
            let mut args = args.as_object().cloned().ok_or(INVALID)?;
            let named = args.remove("desk");
            let named = named.as_ref().and_then(Value::as_str).ok_or(INVALID)?;
            let request = Call::new(tool, &Value::Object(args))?;
            let mut found = desks.iter().filter(|d| {
                d.desk_id == named || d.shown().trim().eq_ignore_ascii_case(named.trim())
            });
            let desk = match (found.next(), found.next()) {
                (Some(desk), None) => desk,
                (None, _) => return Err(NO_DESK.into()),
                _ => return Err(TWO_DESKS.into()),
            };
            call.execute(&request, &desk.desk_id).await?
        };
        lease.check()?;
        if call.stop.is_cancelled() {
            return Err(DENIED.into());
        }
        Ok(text)
    }
}

/// Why `desk_list` says a teammate cannot work on a desk: one fixed,
/// true sentence each, so nothing a desk wrote reaches the agent.
const WHY_OFFLINE: &str = "It is offline.";
const WHY_NOT_MEMBER: &str = "It is not on this Space's list of desks as this desk has it. The person adds it in Settings › Space.";
const WHY_COMMS_OFF: &str = "Cross-desk communications are off between this desk and that one.";
const WHY_UPDATE: &str = "It needs a Hotline update.";
const WHY_SERVER_UPDATE: &str =
    "It is a Hotline Server too old to host teammates' work. It needs a Hotline update.";
const WHY_REACH_UPDATE: &str =
    "It needs a Hotline update before it can keep your work there in a folder of your own.";
const WHY_NEVER: &str = "It does not let teammates on other desks work there. The person can change that in Settings › Space, on that desk's row (Teammates on other desks can work here), from any desktop of the Space or from their phone.";
const WHY_NOBODY: &str = "Nobody who could answer its ask is connected to it now: no window or phone of the person's, and no phone that gets its notifications. Tell the person.";
const WHY_SILENT: &str = "It did not answer.";
const WHY_CHANGED: &str = "The connection changed while checking this desk. Try again.";
/// This teammate's own turn stopped, or its access here ended, while the
/// desk was asked: nothing that desk did.
const WHY_ENDED_HERE: &str =
    "This teammate was stopped, or its access here changed, before that desk answered.";
const WHY_REFUSED: &str = "It turned this teammate away: it does not know this teammate or this desk as one of the Space's right now. Try again in a minute, then tell the person.";
/// The note `desk_list` adds for a desk whose card only a phone's
/// notification would bring the person to.
const NOTE_PUSH: &str = "Nobody of the person's is connected to it now. Its ask goes to their phone and waits up to five minutes for an answer.";

/// A request with no answer by its deadline: the desk may still be
/// there, and may have done what it was asked.
const SILENT: &str =
    "This desk did not answer in time. Do not substitute a local checkout or replay the action.";

const NO_DESK: &str = "No desk in this Space has that name. Use desk_list for the names, then stop and tell the person if it is not there.";
const TWO_DESKS: &str =
    "Two desks in this Space have that name. Ask the person to rename one in Settings › Space.";

struct UserCall<'a> {
    room: &'a Room,
    who: &'a str,
    turn: &'a str,
    lease: &'a CapabilityLease,
    stop: CancellationToken,
    /// The teammate's Whole machine: off is `Workspace`.
    reach: Reach,
}

impl UserCall<'_> {
    /// The reach a request to `desk` says: the teammate's, for a desk that
    /// reads it. A desk too old to read it would reach anywhere, so only a
    /// teammate with Whole machine on is sent to it, saying nothing.
    fn reach_for(&self, desk: &str) -> Result<Option<Reach>, String> {
        if self.room.links.takes(desk, linked::DESK_REACH) == Some(true) {
            Ok(Some(self.reach))
        } else if self.reach == Reach::Machine {
            Ok(None)
        } else {
            Err(hands::WORK_UPDATE.into())
        }
    }

    /// Sends one request to `desk` and waits `until` for its answer.
    async fn request(
        &self,
        rpc: Value,
        until: Duration,
        desk: &str,
        id: &str,
    ) -> Result<Value, String> {
        if self.stop.is_cancelled() {
            return Err(DENIED.into());
        }
        self.lease.check()?;
        // A desk that has not said it takes these tools is never sent one,
        // nor a server that does not say it hosts them.
        let generation = self.room.live_desk(desk).ok_or(OFFLINE)?;
        let rpc = self
            .room
            .links
            .desk_request(desk, generation, self.who, self.turn, rpc);

        let watch = async {
            while self.lease.is_current() {
                tokio::time::sleep(Duration::from_millis(75)).await;
            }
        };
        let response = tokio::select! {
            biased;
            ()=self.stop.cancelled()=>return Err(DENIED.into()),
            ()=watch=>return Err(DENIED.into()),
            result=tokio::time::timeout(until,rpc)=>result.map_err(|_|SILENT)?
        };
        self.lease.check()?;
        if self.room.live_desk(desk) != Some(generation) || self.stop.is_cancelled() {
            return Err(OFFLINE.into());
        }
        let mut answer = response.map_err(|e| match e {
            // Never echo arbitrary error text from a peer as an instruction.
            CallError::Refused(reason) if reason == hands::CHANGE_TOO_LONG => {
                hands::CHANGE_TOO_LONG
            }
            CallError::Refused(reason) if reason == hands::WORK_OFF => hands::WORK_OFF_SHOWN,
            CallError::Refused(reason) if reason == hands::WORK_DENIED => hands::WORK_DENIED,
            CallError::Refused(reason) if reason == hands::WORK_LEFT => hands::WORK_LEFT,
            CallError::Refused(reason) if reason == hands::WORK_COOLING => hands::WORK_COOLING,
            CallError::Refused(reason) if reason == hands::WORK_OWN_FILES => hands::WORK_OWN_FILES,
            CallError::Refused(reason) if reason == hands::WORK_NO_SHELL => hands::WORK_NO_SHELL,
            CallError::Refused(reason) if reason == hands::COMMAND_TOO_LONG => {
                hands::COMMAND_TOO_LONG
            }
            CallError::Refused(reason) if reason == hands::WORK_UNANSWERED => {
                hands::WORK_UNANSWERED
            }
            CallError::Refused(reason) if reason == hands::WORK_NOBODY => hands::WORK_NOBODY,
            CallError::Refused(_) => {
                "The desk refused the operation. Do not repeat it; tell the person."
            }
            _ => OFFLINE,
        })?;
        if answer["id"] != id || answer["jsonrpc"] != "2.0" || !answer["result"].is_object() {
            return Err(INVALID.into());
        }
        Ok(answer["result"].take())
    }

    /// Both desks can dial on wake. A published roster can be replaced
    /// between listing peers and asking for projects. Only discovery may
    /// cross that handover. Each attempt rechecks the current membership.
    /// Answers the desk's listing, or why there is none: [`OFFLINE`] for a
    /// desk that went away, [`SILENT`] for one that did not answer, or the
    /// refusal's sentence.
    async fn listing(&self, desk: &str) -> Result<Value, String> {
        let links = &self.room.links;
        let mut delay = [40, 80, 160, 320].into_iter();
        let mut last = OFFLINE.to_owned();
        loop {
            let changes = links.changes(desk);
            let next = changes.notified();
            let generation = links.live_generation(desk);
            if generation.is_some() && links.takes(desk, linked::DESK_MCP).is_some() {
                let id = uuid::Uuid::new_v4().to_string();
                let reach = self.reach_for(desk)?;
                let rpc = hands::list_rpc(&id, reach);
                let asked = self.request(rpc, Duration::from_secs(3), desk, &id);
                match asked.await {
                    Ok(result) => return Ok(result),
                    Err(e) if e == OFFLINE && links.live_generation(desk) != generation => {
                        last = e;
                    }
                    Err(e) => return Err(e),
                }
            }
            if !self.lease.is_current() {
                return Err(last);
            }
            let Some(pause) = delay.next() else {
                return Err(last);
            };
            tokio::select! {
                ()=self.stop.cancelled()=>return Err(DENIED.into()),
                ()=next=>{},
                ()=tokio::time::sleep(Duration::from_millis(pause))=>{
                    links.live_generation(desk).ok_or(OFFLINE)?;
                }
            }
        }
    }

    /// One desk of the Space as `desk_list` says it: whether this teammate
    /// can work there now, and why not. Built from fixed words and the
    /// desk's name, so nothing a desk wrote reaches the agent as an
    /// instruction. What is in the way before asking is said first; then
    /// the desk is asked, and its answer decides, or its silence.
    async fn discover(&self, desk: &linked::Record) -> Value {
        let id = &desk.desk_id;
        let cannot = |why: &str| json!({"name": desk.shown(), "canWork": false, "why": why});
        if let Err(why) = self.room.desk_standing(id) {
            return cannot(why);
        }
        if self.reach_for(id).is_err() {
            return cannot(WHY_REACH_UPDATE);
        }
        // A desk that has just woken is asked once it has said what it takes.
        let listed = tokio::time::timeout(Duration::from_secs(3), self.listing(id))
            .await
            .unwrap_or_else(|_| Err(SILENT.into()));
        let result = match listed {
            Ok(result) => result,
            Err(error) => {
                let ended_here = self.stop.is_cancelled() || !self.lease.is_current();
                return cannot(why_unlisted(&error, ended_here, || {
                    self.room.desk_standing(id).err()
                }));
            }
        };
        let work = &result["_meta"]["work"];
        let has = |tool: &str| {
            work["tools"]
                .as_array()
                .is_some_and(|names| names.iter().any(|name| name == tool))
        };
        // A desk that cannot keep a shell inside the teammate's folder
        // offers the file tools alone, as the desk's own loop does.
        let files = crate::tools::BUILTIN
            .iter()
            .filter(|tool| **tool != "shell")
            .all(|tool| has(tool));
        if !files || (!has("shell") && self.reach != Reach::Workspace) {
            return cannot(WHY_NEVER);
        }
        // Who could answer its card, as a desk that says `desk-host-v1`
        // tells it; an older desk says nothing, and is asked.
        let mut notes = Vec::new();
        match work["ask"].as_str() {
            Some("nobody") => return cannot(WHY_NOBODY),
            Some("push") => notes.push(NOTE_PUSH),
            _ => {}
        }
        if !has("shell") {
            notes.push("desk_shell is not offered on this desk: it cannot keep a shell inside your folder there.");
        }
        if notes.is_empty() {
            json!({"name": desk.shown(), "canWork": true})
        } else {
            json!({"name": desk.shown(), "canWork": true, "note": notes.join(" ")})
        }
    }

    /// Runs one call on `desk` and answers what the tool said there. The
    /// call is sent once and never replayed.
    async fn execute(&self, call: &Call, desk: &str) -> Result<String, String> {
        // Refused before anything is recorded: nothing was sent.
        if self.room.desk_standing(desk) == Err(WHY_SERVER_UPDATE) {
            return Err(hands::WORK_SERVER_UPDATE.into());
        }
        let reach = self.reach_for(desk)?;
        let id = uuid::Uuid::new_v4().to_string();
        let journal = Journal::open(self.room.log.root())?;
        journal
            .reserve(&Record {
                id: &id,
                grant: desk,
                peer: desk,
                teammate: self.who,
                turn: self.turn,
                action: call.tool,
                incoming: false,
            })
            .map_err(|e| format!("{e} Operation {id}."))?;
        // The five minutes a card may wait, then the work: a command's own
        // time, or a file tool's few seconds.
        let work = if call.tool == "shell" {
            call.seconds()
        } else {
            10
        };
        let until = Duration::from_secs(300 + work + 20);
        let mut response = self.request(call.rpc(&id, reach), until, desk, &id).await.map_err(|e| {
            format!("{e} Operation {id}. It may have run: look before you repeat a command or a change.")
        })?;
        let mut result = response["structuredContent"].take();
        if result["tool"] != call.tool
            || result.as_object().is_none_or(|fields| fields.len() != 2)
            || result.to_string().len() > hands::RESULT_MAX + 1024
        {
            return Err(INVALID.into());
        }
        // The tool's own answer or its own failure, as this desk's loop
        // would read it. It is what the other desk's files and commands
        // said: data, like any file a tool reads.
        if let Some(error) = result["error"].as_str() {
            journal.finish(&id, "failed")?;
            return Err(error.to_owned());
        }
        let output = match result["output"].take() {
            Value::Null => return Err(INVALID.into()),
            Value::String(text) => text,
            other => other.to_string(),
        };
        journal.finish(&id, "done")?;
        Ok(output)
    }
}

/// Why `desk_list` says a desk it asked cannot be worked on, from how the
/// asking ended. `ended_here` is this teammate's own stop or lease, which
/// is never the other desk's doing; `standing` is read only for a desk
/// that went away while it was asked, to say what stands now.
fn why_unlisted(
    error: &str,
    ended_here: bool,
    standing: impl FnOnce() -> Option<&'static str>,
) -> &'static str {
    if ended_here {
        return WHY_ENDED_HERE;
    }
    match error {
        SILENT => WHY_SILENT,
        OFFLINE => standing().unwrap_or(WHY_CHANGED),
        _ => WHY_REFUSED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_way_asking_a_desk_ends_is_said_as_what_happened() {
        let never = || -> Option<&'static str> { panic!("the standing is not read") };
        // Silence, from either deadline, is silence.
        assert_eq!(why_unlisted(SILENT, false, never), WHY_SILENT);
        // Gone while it was asked: what stands now, or that it changed.
        assert_eq!(
            why_unlisted(OFFLINE, false, || Some(WHY_OFFLINE)),
            WHY_OFFLINE
        );
        assert_eq!(why_unlisted(OFFLINE, false, || None), WHY_CHANGED);
        // This desk's own stop or lease is never blamed on the other desk.
        for error in [
            DENIED,
            SILENT,
            OFFLINE,
            "This teammate's capabilities have been revoked.",
        ] {
            assert_eq!(why_unlisted(error, true, never), WHY_ENDED_HERE);
        }
        // Only a refusal from that desk says it turned the teammate away.
        assert_eq!(
            why_unlisted(
                "The desk refused the operation. Do not repeat it; tell the person.",
                false,
                never
            ),
            WHY_REFUSED
        );
    }
}
