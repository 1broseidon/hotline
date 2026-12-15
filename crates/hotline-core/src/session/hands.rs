//! Home-side adapter. The session supplies the actor and original line.
//! The destination is explicit. No tool here can fall back to local files.
use super::Room;
use crate::{
    contract::{LinkSide, Reach},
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
        let link = linked::confirmed_record(&self.log, desk)?;
        let generation = self.links.live_generation(desk)?;
        let root = self.links.members_root(desk)?;
        let members =
            crate::members::members(&self.log, &crate::remote::members::verify).ok()??;
        let member = members.trusts(link.key.as_deref()?)?;
        if member.subject.id != desk
            || members.root() != root
            || !members.comms
            || self.link_side(desk) != Some(LinkSide::On)
            || self.links.theirs(desk) != Some(LinkSide::On)
            || self.links.takes(desk, linked::DESK_MCP) != Some(true)
        {
            return None;
        }
        Some(generation)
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

const NO_DESK: &str = "No desk in this Space has that name. Use desk_list for the names, then stop and tell the person if it is not there.";
const TWO_DESKS: &str = "Two desks in this Space have that name. Ask the person to rename one in Settings, under Devices.";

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
        let generation = self.room.live_desk(desk).ok_or(OFFLINE)?;
        // A desk that has not said it takes these tools is never sent one.
        if self.room.links.takes(desk, linked::DESK_WORK) != Some(true) {
            return Err(OFFLINE.into());
        }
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
            result=tokio::time::timeout(until,rpc)=>result.map_err(|_|OFFLINE)?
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
            CallError::Refused(reason) if reason == hands::WORK_OFF => hands::WORK_OFF,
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
    async fn listing(&self, desk: &str) -> Option<Value> {
        let links = &self.room.links;
        let mut delay = [40, 80, 160, 320].into_iter();
        loop {
            let changes = links.changes(desk);
            let next = changes.notified();
            let generation = links.live_generation(desk);
            if generation.is_some() && links.takes(desk, linked::DESK_MCP).is_some() {
                let id = uuid::Uuid::new_v4().to_string();
                let Ok(reach) = self.reach_for(desk) else {
                    return None;
                };
                let rpc = hands::list_rpc(&id, reach);
                let asked = self.request(rpc, Duration::from_secs(3), desk, &id);
                match asked.await {
                    Ok(result) => return Some(result),
                    Err(e) if e == OFFLINE && links.live_generation(desk) != generation => {}
                    Err(_) => return None,
                }
            }
            if !self.lease.is_current() {
                return None;
            }
            let pause = delay.next()?;
            tokio::select! {
                ()=self.stop.cancelled()=>return None,
                ()=next=>{},
                ()=tokio::time::sleep(Duration::from_millis(pause))=>{
                    links.live_generation(desk)?;
                }
            }
        }
    }

    /// One desk of the Space as `desk_list` says it: whether this teammate
    /// can work there now, and why not. Built from fixed words and the
    /// desk's name, so nothing a desk wrote reaches the agent as an
    /// instruction.
    async fn discover(&self, desk: &linked::Record) -> Value {
        let links = &self.room.links;
        let id = &desk.desk_id;
        // A desk that has just woken is asked once it has said what it takes.
        let listed = tokio::time::timeout(Duration::from_secs(3), self.listing(id)).await;
        let why = if let Ok(Some(result)) = listed {
            let offered = &result["_meta"]["work"]["tools"];
            let has = |tool: &str| {
                offered
                    .as_array()
                    .is_some_and(|names| names.iter().any(|name| name == tool))
            };
            // A desk that cannot keep a shell inside the teammate's folder
            // offers the file tools alone, as the desk's own loop does.
            let files = crate::tools::BUILTIN
                .iter()
                .filter(|tool| **tool != "shell")
                .all(|tool| has(tool));
            if files && has("shell") {
                return json!({"name": desk.shown(), "canWork": true});
            }
            if files && self.reach == Reach::Workspace {
                return json!({"name": desk.shown(), "canWork": true, "note": "desk_shell is not offered on this desk: it cannot keep a shell inside your folder there."});
            }
            "It does not let teammates on other desks work there. The person can change that in Settings, under Devices, on that desk."
        } else if links.live_generation(id).is_none() {
            "It is offline."
        } else if links.takes(id, linked::DESK_WORK) != Some(true) {
            "It needs a Hotline update."
        } else if self.reach_for(id).is_err() {
            "It needs a Hotline update before it can keep your work there in a folder of your own."
        } else if self.room.live_desk(id).is_none() {
            "Cross-desk communications are off between this desk and that one."
        } else {
            "It did not answer."
        };
        json!({"name": desk.shown(), "canWork": false, "why": why})
    }

    /// Runs one call on `desk` and answers what the tool said there. The
    /// call is sent once and never replayed.
    async fn execute(&self, call: &Call, desk: &str) -> Result<String, String> {
        // Refused before anything is recorded: nothing was sent.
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
