//! Home-side adapter. The session supplies the actor and original line.
//! The destination is explicit. No tool here can fall back to local files.
use super::Room;
use crate::{
    contract::{DeskPolicy, LinkSide},
    driver::CapabilityLease,
    hands::{
        self, DENIED, INVALID, Input, OFFLINE,
        journal::{Journal, Record},
    },
    linked::{self, CallError},
};
use base64::{Engine, engine::general_purpose::STANDARD};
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

    pub(crate) async fn desk_tool(
        &self,
        who: &str,
        lease: &CapabilityLease,
        args: &Value,
    ) -> Result<(Value, Option<String>), String> {
        lease.check()?;
        let (turn, stop) = self.desk_turn(who)?;
        if self.held_after_restore() || !hands::uuid(&turn) {
            return Err(DENIED.into());
        }
        let input: Input = serde_json::from_value(args.clone()).map_err(|_| INVALID)?;
        input.validate()?;
        let call = UserCall {
            room: self,
            who,
            turn: &turn,
            lease,
            stop,
        };
        let mut preview = None;
        let value = if let Some((desk, grant)) = input.destination() {
            let mut answer = call.execute(&input, desk, grant).await?;
            if matches!(input, Input::Preview { .. }) {
                let data = answer["jpeg"].take();
                let bytes = STANDARD
                    .decode(data.as_str().ok_or(INVALID)?)
                    .map_err(|_| INVALID)?;
                if bytes.len() > 600 * 1024 || !bytes.starts_with(&[0xff, 0xd8, 0xff]) {
                    return Err(INVALID.into());
                }
                let permit = crate::images::DECODERS
                    .acquire()
                    .await
                    .map_err(|_| INVALID)?;
                let jpeg = tokio::task::spawn_blocking(move || crate::images::normalize(&bytes))
                    .await
                    .map_err(|_| INVALID)?
                    .map_err(|_| INVALID)?;
                drop(permit);
                lease.check()?;
                if call.stop.is_cancelled() {
                    return Err(DENIED.into());
                }
                preview = Some(STANDARD.encode(&jpeg));
                self.send_file(
                    who,
                    super::files::Source::DeskPreview {
                        jpeg,
                        turn: turn.clone(),
                    },
                    "SwiftUI preview · iPhone simulator",
                    Some(lease.clone()),
                    &crate::contract::ThreadId::dm(who),
                )
                .await?;
                answer.as_object_mut().ok_or(INVALID)?.remove("jpeg");
                answer["postedToChat"] = json!(true);
            }
            answer
        } else {
            let space = crate::spaces::stored(&self.log)?.ok_or(OFFLINE)?;
            let desks = linked::records(&self.log);
            let queries = desks
                .iter()
                .filter(|d| d.confirmed_in(Some(&space)))
                .map(|d| call.discover(d));
            let available = join_all(queries)
                .await
                .into_iter()
                .flatten()
                .collect::<Vec<_>>();
            json!({"desks":available,"note":"Only what is available to you now. If a desk is absent, stop and tell the person."})
        };
        lease.check()?;
        if call.stop.is_cancelled() {
            return Err(DENIED.into());
        }
        Ok((value, preview))
    }
}

/// The actions this version knows, of the names a desk listed.
fn known(names: &Value) -> Vec<&str> {
    names
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool.as_str().or_else(|| tool["name"].as_str()))
        .filter(|name| {
            matches!(
                *name,
                "run" | "ls" | "read" | "search" | "edit" | "status" | "preview"
            )
        })
        .take(7)
        .collect()
}

struct UserCall<'a> {
    room: &'a Room,
    who: &'a str,
    turn: &'a str,
    lease: &'a CapabilityLease,
    stop: CancellationToken,
}

impl UserCall<'_> {
    async fn request(&self, input: &Input, desk: &str, id: &str) -> Result<Value, String> {
        if self.stop.is_cancelled() {
            return Err(DENIED.into());
        }
        self.lease.check()?;
        let generation = self.room.live_desk(desk).ok_or(OFFLINE)?;
        // A desk that has not said it takes a command is never sent one.
        if matches!(input, Input::Run { .. })
            && self.room.links.takes(desk, linked::DESK_WORK) != Some(true)
        {
            return Err(OFFLINE.into());
        }
        let until = match input {
            Input::List {} => Duration::from_secs(3),
            // The five minutes its card may wait, then the command's two.
            Input::Preview { .. } | Input::Run { .. } => Duration::from_secs(440),
            // A file action may wait on the same card.
            _ => Duration::from_secs(330),
        };
        let rpc =
            self.room
                .links
                .desk_request(desk, generation, self.who, self.turn, input.rpc(id));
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
            CallError::Refused(reason) if reason == hands::preview::UNSUPPORTED => {
                hands::preview::UNSUPPORTED
            }
            CallError::Refused(reason) if reason == hands::preview::UNAVAILABLE => {
                hands::preview::UNAVAILABLE
            }
            CallError::Refused(reason) if reason == hands::WORK_OFF => hands::WORK_OFF,
            CallError::Refused(reason) if reason == hands::WORK_DENIED => hands::WORK_DENIED,
            CallError::Refused(reason) if reason == hands::WORK_LEFT => hands::WORK_LEFT,
            CallError::Refused(reason) if reason == hands::WORK_COOLING => hands::WORK_COOLING,
            CallError::Refused(reason) if reason == hands::WORK_OWN_FILES => hands::WORK_OWN_FILES,
            CallError::Refused(reason) if reason == hands::COMMAND_TOO_LONG => {
                hands::COMMAND_TOO_LONG
            }
            CallError::Refused(reason) if reason == hands::WORK_UNANSWERED => {
                hands::WORK_UNANSWERED
            }
            CallError::Refused(_) => {
                "The desk refused the operation. Check its access settings and request status."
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
        let input = Input::List {};
        let mut delay = [40, 80, 160, 320].into_iter();
        loop {
            let changes = links.changes(desk);
            let next = changes.notified();
            let generation = links.live_generation(desk);
            if generation.is_some() && links.takes(desk, linked::DESK_MCP).is_some() {
                match self
                    .request(&input, desk, &input.operation(self.turn))
                    .await
                {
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

    /// What one desk offers this teammate: a shared project folder, the
    /// whole computer, or both. Each is built from fixed names and ids, so
    /// nothing a desk wrote reaches the agent as an instruction.
    async fn discover(&self, desk: &linked::Record) -> Vec<Value> {
        let listed = tokio::time::timeout(Duration::from_secs(3), self.listing(&desk.desk_id));
        let Ok(Some(result)) = listed.await else {
            return Vec::new();
        };
        let meta = &result["_meta"];
        let mut offered = Vec::new();
        let project = || {
            let grant = meta["grant"].as_str().filter(|s| hands::uuid(s))?;
            let policy: DeskPolicy = serde_json::from_value(meta["policy"].clone()).ok()?;
            let project = linked::plain(meta["project"].as_str()?, 96);
            let actions = known(&result["tools"]);
            (!actions.is_empty() && !actions.contains(&"run")).then(|| {
                json!({"desk":desk.desk_id,"name":desk.shown(),"grant":grant,"project":project,"policy":policy,"actions":actions})
            })
        };
        offered.extend(project());
        let computer = || {
            if self.room.links.takes(&desk.desk_id, linked::DESK_WORK) != Some(true) {
                return None;
            }
            let grant = meta["work"]["grant"].as_str().filter(|s| hands::uuid(s))?;
            let actions = known(&meta["work"]["tools"]);
            actions.contains(&"run").then(|| {
                json!({"desk":desk.desk_id,"name":desk.shown(),"grant":grant,"computer":true,"actions":actions})
            })
        };
        offered.extend(computer());
        offered
    }

    async fn execute(&self, input: &Input, desk: &str, grant: &str) -> Result<Value, String> {
        let id = input.operation(self.turn);
        let journal = Journal::open(self.room.log.root())?;
        journal
            .reserve(&Record {
                id: &id,
                grant,
                peer: desk,
                teammate: self.who,
                turn: self.turn,
                action: input.name(),
                incoming: false,
            })
            .map_err(|e| format!("{e} Operation {id}."))?;
        let mut response = self.request(input, desk, &id).await.map_err(|e| {
            format!(
                "{e} Operation {id}. Check status on the same desk. Never repeat an uncertain edit or command."
            )
        })?;
        let result = response["structuredContent"].take();
        let value = if let Input::Status { operation, .. } = input {
            let state = result["state"]
                .as_str()
                .filter(|s| {
                    matches!(
                        *s,
                        "uncertain" | "running" | "done" | "denied" | "cancelled" | "failed"
                    )
                })
                .ok_or(INVALID)?;
            if result["operation"] != *operation {
                return Err(INVALID.into());
            }
            journal.reconcile(operation, desk, self.who, grant, state)?;
            json!({"desk":desk,"operation":operation,"state":state})
        } else if let Input::Preview { path, .. } = input {
            if result["target"]["desk"] != desk
                || result["target"]["grant"] != grant
                || result["path"] != *path
                || !result["jpeg"].is_string()
            {
                return Err(INVALID.into());
            }
            json!({"desk":desk,"operation":id,"path":path,"action":"preview","jpeg":result["jpeg"]})
        } else {
            let receipt: crate::tools::desk::Receipt =
                serde_json::from_value(result).map_err(|_| INVALID)?;
            let ran = matches!(input, Input::Run { .. });
            if receipt.target.desk != desk
                || receipt.target.grant != grant
                || receipt.path != input.path()
                || receipt
                    .text
                    .as_ref()
                    .is_some_and(|text| text.len() > 64 * 1024)
                || receipt.text.is_none() != matches!(input, Input::Edit { .. })
            {
                return Err(INVALID.into());
            }
            if ran {
                json!({"desk":desk,"operation":id,"action":"run","output":receipt.text})
            } else {
                json!({"desk":desk,"operation":id,"path":receipt.path,"action":input.name(),"text":receipt.text})
            }
        };
        journal.finish(&id, "done")?;
        Ok(value)
    }
}
