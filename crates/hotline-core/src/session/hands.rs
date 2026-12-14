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
    ) -> Result<Value, String> {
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
        let value = if let Some((desk, grant)) = input.destination() {
            call.execute(&input, desk, grant).await?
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
            json!({"desks":available,"note":"Only currently available projects shared with you. If a desk is absent, stop and tell the person."})
        };
        lease.check()?;
        if call.stop.is_cancelled() {
            return Err(DENIED.into());
        }
        Ok(value)
    }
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
        let until = if matches!(input, Input::List {}) {
            Duration::from_secs(3)
        } else {
            Duration::from_secs(75)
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

    async fn discover(&self, desk: &linked::Record) -> Option<Value> {
        let input = Input::List {};
        let result = self
            .request(&input, &desk.desk_id, &input.operation(self.turn))
            .await
            .ok()?;
        let meta = &result["_meta"];
        let grant = meta["grant"].as_str().filter(|s| hands::uuid(s))?;
        let policy: DeskPolicy = serde_json::from_value(meta["policy"].clone()).ok()?;
        let project = linked::plain(meta["project"].as_str()?, 96);
        let actions = result["tools"]
            .as_array()?
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .filter(|name| matches!(*name, "ls" | "read" | "search" | "edit" | "status"))
            .take(5)
            .collect::<Vec<_>>();
        if actions.is_empty() {
            return None;
        }
        Some(
            json!({"desk":desk.desk_id,"name":desk.shown(),"grant":grant,"project":project,"policy":policy,"actions":actions}),
        )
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
                "{e} Operation {id}. Check status on the same desk. Never repeat an uncertain edit."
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
        } else {
            let receipt: crate::tools::desk::Receipt =
                serde_json::from_value(result).map_err(|_| INVALID)?;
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
            json!({"desk":desk,"operation":id,"path":receipt.path,"action":input.name(),"text":receipt.text})
        };
        journal.finish(&id, "done")?;
        Ok(value)
    }
}
