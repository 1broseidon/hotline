//! Teammates on linked desks, as this room meets them (ADR 0003).
//!
//! A teammate on a linked desk is never in this room's roster. It is a
//! participant: a persona made up on the spot from what the link knows, with
//! its `node` set, its id node-qualified (`deskId/personaId`) and nothing
//! granted, so every rule that reads a persona reads one that has no reach,
//! no tools and no standing grant of its own here.
//!
//! Teammates reach each other through their inbox (`session/inbox.rs`),
//! across a link too (`inbox/across.rs`): an item, a receipt and a fetch of
//! a piece of an item's file (`inbox/fetch.rs`) cross as
//! `federation.deliver` kinds. A request or an aside a linked desk sends
//! here is refused at the door, so nothing from a linked desk waits on a
//! card but an inbox item. What else crosses is the roster, and the answer
//! to a request an older version forwarded before the inbox. Each side's
//! "Allow cross-desk communications" switch shuts all of it in both
//! directions while either is off (`links/comms.rs`).

use super::{Room, lock, now_ms};
use crate::contract::Persona;
use crate::contract::{LinkReach, LinkSide, LinkedDelivery, LinkedTeammate, Profile};
use crate::linked::{self, CallError, Known, Record};

mod comms;
use crate::room;
pub(super) use comms::Shut;
use serde_json::{Value, json};
use std::sync::Arc;

/// The most of an answer that crosses back over a link, in characters and
/// in bytes as JSON escapes it, so its frame fits in the link's 1 MiB.
const REPLY_MAX: usize = 200_000;
/// What a linked desk is told when it sends this desk a request or an aside.
const INBOX_ONLY: &str =
    "This desk's teammates are reached through their inbox, by an item: nothing was delivered.";
const REPLY_BYTES: usize = 768 * 1024;

/// An answer cut to what crosses a link, on the side that sends it as on the
/// side that takes it: an answer too large for a frame would otherwise be
/// sent again every time the channel came back.
pub(super) fn crossing(reply: &str) -> String {
    let mut bytes = 0;
    reply
        .chars()
        .take(REPLY_MAX)
        .take_while(|c| {
            bytes += match c {
                '"' | '\\' => 2,
                c if c.is_control() => 6,
                c => c.len_utf8(),
            };
            bytes <= REPLY_BYTES
        })
        .collect()
}

/// What a linked teammate is shown as wherever it is not obvious that it
/// lives elsewhere: its name and its desk's.
pub(super) fn shown(persona: &Persona) -> String {
    match &persona.node {
        Some(node) => format!("{} on {}", persona.name, node.name),
        None => persona.name.clone(),
    }
}

/// A teammate on a linked desk, as a persona with nothing granted.
fn linked_persona(record: &Record, persona_id: &str, name: &str) -> Persona {
    serde_json::from_value(json!({
        "node": {"id": record.desk_id, "name": record.shown()},
        "id": linked::qualified(&record.desk_id, persona_id),
        "name": name,
        "goal": "",
        "backendId": "",
        "cwd": "",
        "mcpPolicy": {"mode": "none", "serverIds": []},
        "sessionCheckpoints": [],
        "createdAt": 0,
        "updatedAt": 0,
    }))
    .expect("a linked teammate is a persona with nothing granted")
}

/// Why a teammate on a linked desk cannot be sent anything now, in words a
/// teammate and a person both read.
pub(super) fn comms_off_words(shut: Shut, desk: &str) -> String {
    match shut {
        Shut::Here => format!("Cross-desk communications with {desk} are off on this desk."),
        Shut::There => format!("{desk} has cross-desk communications with this desk turned off."),
    }
}

/// What a linked desk is told while this desk is held after a restore.
const HELD_HERE: &str = "That desk has just restored a backup and is waiting for its person to look before anything moves.";

impl Room {
    pub(crate) fn links(&self) -> Arc<linked::Links> {
        self.links.clone()
    }

    /// A qualified id belongs to this team only through a confirmed link.
    /// In particular an inbox can outlive its desk record after a restore.
    /// Read the room once per pass through the queue, and not at all for
    /// local mail. This is a view, not authority to send (`deliver_over`).
    pub(super) fn awaiting_space(&self) -> impl Fn(&str) -> bool {
        let confirmed = std::cell::OnceCell::new();
        move |id| {
            let Some((desk, _)) = linked::split(id) else {
                return false;
            };
            let desks = confirmed.get_or_init(|| {
                let space = crate::spaces::current(&self.log);
                linked::records(&self.log)
                    .into_iter()
                    .filter(|record| record.confirmed_in(space.as_ref()))
                    .map(|record| record.desk_id)
                    .collect::<std::collections::HashSet<_>>()
            });
            !desks.contains(desk)
        }
    }

    /// Every teammate on every linked desk, live where the link is open and
    /// as last heard of where it is not, each with its desk's record. Where
    /// either side has "Allow cross-desk communications" off, each is the
    /// name it last had, `off`, with why as its activity: listed, as a desk
    /// out of reach lists its teammates, and offered to nobody.
    fn linked_teammates(&self) -> Vec<(Record, LinkedTeammate)> {
        let mut teammates = Vec::new();
        // The switch retains cached names. An unconfirmed Space must not
        // expose even those, or a live roster left over on a closing channel.
        let space = crate::spaces::current(&self.log);
        for record in linked::records(&self.log) {
            if !record.confirmed_in(space.as_ref()) {
                continue;
            }
            let last_heard = |state: &str, activity: Option<String>| {
                record
                    .teammates
                    .iter()
                    .map(|known| LinkedTeammate {
                        persona_id: known.persona_id.clone(),
                        name: known.name.clone(),
                        state: state.into(),
                        activity: activity.clone(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>()
            };
            let rows = match self.shut_by(&record) {
                Some(shut) => last_heard("off", Some(comms_off_words(shut, &record.shown()))),
                None => self
                    .links
                    .roster(&record.desk_id)
                    .unwrap_or_else(|| last_heard("offline", None)),
            };
            teammates.extend(rows.into_iter().map(|row| (record.clone(), row)));
        }
        teammates
    }

    /// `list_teammates`'s rows for teammates on linked desks: a local row's
    /// fields, the id node-qualified, and the desk's name as one more field.
    pub(crate) fn linked_rows(&self) -> Vec<Value> {
        self.linked_teammates()
            .into_iter()
            .map(|(record, mut row)| {
                row.persona_id = linked::qualified(&record.desk_id, &row.persona_id);
                let mut row = json!(row);
                row["desk"] = json!(record.shown());
                row
            })
            .collect()
    }

    /// This desk's teammates, as a linked desk is shown them, cut to what it
    /// keeps so the roster fits in one of the link's frames. A row is what
    /// its teammate's record, session and tape make it, with a profile the
    /// room's settings also feed; the profile is cheap and read every time,
    /// so the row is made again only when one of those has moved.
    ///
    /// Held after a restore of a file this desk did not make, it publishes
    /// nobody: the restored teammates' names and goals are the file's words,
    /// and they go to linked desks only once the person lets them work. To
    /// `desk_id` it publishes nobody either while either side of "Allow cross
    /// desk communications" is off: nothing of this desk goes to that desk
    /// then, and nothing of it would be read there. Nor to a desk this one
    /// is not linked with: a channel can outlive its link for a moment (an
    /// unlink between the record's check and the channel's token, or
    /// between the record going and the channel being told), and is shown
    /// nobody then (security review L4).
    pub(crate) fn federation_roster_entries(&self, desk_id: &str) -> Vec<LinkedTeammate> {
        let Some(record) = linked::confirmed_record(&self.log, desk_id) else {
            return Vec::new();
        };
        if self.held_after_restore() || self.shut_by(&record).is_some() {
            return Vec::new();
        }
        let roster = room::roster(&self.log);
        let settings = room::settings(&self.log);
        let profiles: Vec<(&Persona, Profile)> = roster
            .iter()
            .map(|persona| {
                (
                    persona,
                    crate::mcp::server::profile(self, persona, &settings),
                )
            })
            .collect();
        let made_from = profiles
            .iter()
            .map(|(persona, profile)| {
                let made_from = format!(
                    "{}:{:?}:{}:{:?}",
                    persona.updated_at,
                    self.info(&persona.id).state,
                    crate::store::previews::tape_size(self.log.root(), &persona.id),
                    profile,
                );
                (persona.id.clone(), made_from)
            })
            .collect();
        linked::plausible(self.links.rows(made_from, |id| {
            let (persona, profile) = profiles.iter().find(|(persona, _)| persona.id == id)?;
            Some(crate::mcp::server::roster_row(
                self,
                (*persona).clone(),
                profile.clone(),
            ))
        }))
    }

    /// A linked desk published its teammates, and with them what it takes
    /// (`features`), kept only as far as this desk knows the words, and its
    /// side of the switch (`comms`). Their ids and names are kept on the
    /// link's record when they change, so a message can still be addressed
    /// to one while that desk is away. The record is written only while the
    /// link exists: a roster that lands as the link ends must not bring it
    /// back. While this side of "Allow cross-desk communications" is off its
    /// teammates are not read at all, only what it takes and its side.
    pub(crate) fn federation_roster(
        &self,
        desk_id: &str,
        teammates: Vec<LinkedTeammate>,
        features: Vec<String>,
        comms: Option<LinkSide>,
    ) -> Result<(), String> {
        let record = linked::confirmed_record(&self.log, desk_id)
            .ok_or("This desk is not linked with that one.")?;
        let features: Vec<String> = features
            .into_iter()
            .filter(|said| linked::FEATURES.contains(&said.as_str()))
            .collect();
        // A side is said only under the word that says this desk reads it.
        let comms = comms.filter(|_| features.iter().any(|said| said == linked::COMMS));
        let opened = self.links.roster(desk_id).is_none();
        // Its person said no to this desk's open ask, just now: this side
        // goes back off (`links/comms.rs`, `declined_there`). Only while this
        // desk's ask is open there (`ask_open`, set when that desk answered
        // it `asked`), so a desk never asked cannot turn this side off by
        // what it says, and a no already standing never turns off a side the
        // person here turned on since. Any other side settles the ask.
        let said_no = record.ask_open && comms == Some(LinkSide::Declined) && !record.paused;
        if said_no && let Some(room) = self.this() {
            let desk_id = desk_id.to_string();
            tokio::spawn(async move { room.declined_there(&desk_id).await });
        }
        if record.ask_open && comms != Some(LinkSide::Asked) {
            linked::update(&self.log, desk_id, |record| {
                std::mem::replace(&mut record.ask_open, false)
            })?;
        }
        if record.paused {
            let moved = self.links.set_roster(desk_id, Vec::new(), features, comms);
            self.roster_heard(desk_id, opened || moved, moved);
            return Ok(());
        }
        let teammates = linked::plausible(teammates);
        let known: Vec<Known> = teammates
            .iter()
            .map(|teammate| Known {
                persona_id: teammate.persona_id.clone(),
                name: teammate.name.clone(),
            })
            .collect();
        if self.links.names_to_write(desk_id, &known) {
            linked::update(&self.log, desk_id, |record| {
                let moved = record.teammates != known;
                record.teammates.clone_from(&known);
                moved
            })?;
            self.links.names_written(desk_id, known);
        }
        let moved = self.links.set_roster(desk_id, teammates, features, comms);
        self.roster_heard(desk_id, opened || moved, moved);
        Ok(())
    }

    /// The desk that made the link with `desk_id` said over the link where
    /// it can be dialled back (task-607, `dialback`): kept on the link's
    /// record as its endpoints, each one only as far as it is an address a
    /// dial back may go to (`client::dial_back_at`), so this
    /// desk dials it too, and the dialler waiting on the link looks again.
    /// Only on the desk that was linked with: the desk that made the link
    /// dials where it is paired. Nowhere at all keeps nothing, and this desk
    /// only waits to be dialled. Dialled at once; written down when it
    /// moved, at most every thirty seconds. Endpoints are hints: the dial is sealed to the key the
    /// record already holds, never one a frame names.
    pub(crate) fn federation_reach(&self, desk_id: &str, reach: LinkReach) -> Result<(), String> {
        let record = linked::confirmed_record(&self.log, desk_id)
            .ok_or("This desk is not linked with that one.")?;
        // Only what this desk may dial is kept (review R1); `dial_target`
        // holds what was kept to the same before each dial.
        let reach = crate::remote::client::dial_back_at(reach, desk_id, self.links.loopback());
        if record.dials {
            return Ok(());
        }
        // Dialled from now on; written down for the next start as often as
        // the record may be.
        let moved = self.links.set_endpoints(desk_id, reach.clone());
        if record.endpoints != reach && self.links.reach_to_write(desk_id) {
            linked::update(&self.log, desk_id, |record| {
                if record.dials || record.endpoints == reach {
                    return false;
                }
                record.endpoints.clone_from(&reach);
                true
            })?;
        }
        if moved {
            self.links.touch(desk_id);
        }
        Ok(())
    }

    /// After a linked desk's roster: the first on a channel, or one whose
    /// side moved, starts what waits to cross (or closes it, or asks); a
    /// side that moved changes what this desk publishes there, so it goes
    /// now.
    fn roster_heard(&self, desk_id: &str, forward: bool, side_moved: bool) {
        if side_moved {
            self.links.nudge(desk_id);
        }
        if forward && let Some(room) = self.this() {
            room.forward_to(desk_id);
        }
    }

    /// One side of an exchange: a teammate of this room, or one on a linked
    /// desk.
    pub(super) fn participant(&self, id: &str) -> Result<Persona, String> {
        let Some((desk_id, persona_id)) = linked::split(id) else {
            return self.persona(id);
        };
        let record = linked::confirmed_record(&self.log, desk_id)
            .ok_or("That teammate's desk is not linked with this one any more.")?;
        let name = self
            .links
            .roster(desk_id)
            .and_then(|roster| {
                roster
                    .into_iter()
                    .find(|teammate| teammate.persona_id == persona_id)
                    .map(|teammate| teammate.name)
            })
            .or_else(|| {
                record
                    .teammates
                    .iter()
                    .find(|known| known.persona_id == persona_id)
                    .map(|known| known.name.clone())
            })
            .ok_or_else(|| format!("There is no such teammate on {}.", record.shown()))?;
        Ok(linked_persona(&record, persona_id, &name))
    }

    /// The teammate a message is addressed to: by id, by name, or as
    /// "Name on Desk" for one on a linked desk. A name two teammates share,
    /// here or on linked desks, is refused with every choice listed. A local
    /// teammate never wins a tie silently.
    pub(super) fn teammate_named(&self, to: &str) -> Result<Persona, String> {
        let wanted = to.trim();
        let local = room::roster(&self.log);
        if let Some(found) = local.iter().find(|persona| persona.id == wanted) {
            return Ok(found.clone());
        }
        if linked::is_linked(wanted) {
            return self.participant(wanted);
        }
        let linked = self.linked_teammates();
        // A desk is named as this desk shows it, or by its own name, which
        // is what it was shown by before it had a short one.
        let desk_named = |node: &crate::contract::PersonaNode, desk: &str| {
            node.name.eq_ignore_ascii_case(desk)
                || linked.iter().any(|(record, _)| {
                    record.desk_id == node.id && record.name.eq_ignore_ascii_case(desk)
                })
        };
        let elsewhere: Vec<Persona> = linked
            .iter()
            .map(|(record, row)| linked_persona(record, &row.persona_id, &row.name))
            .collect();
        let on_desk = wanted.rsplit_once(" on ");
        let mut named: Vec<Persona> = local
            .into_iter()
            .chain(elsewhere)
            .filter(|persona| {
                persona.name.eq_ignore_ascii_case(wanted)
                    || on_desk.is_some_and(|(name, desk)| {
                        persona.name.eq_ignore_ascii_case(name.trim())
                            && persona
                                .node
                                .as_ref()
                                .is_some_and(|node| desk_named(node, desk.trim()))
                    })
            })
            .collect();
        named.dedup_by(|a, b| a.id == b.id);
        match named.len() {
            1 => Ok(named.remove(0)),
            0 => Err(
                match room::archived(&self.log).into_iter().find(|persona| {
                    persona.id == wanted || persona.name.eq_ignore_ascii_case(wanted)
                }) {
                    Some(archived) => format!(
                        "{} is archived, so nothing can be sent to it. The person can restore it. list_teammates says who is here.",
                        archived.name
                    ),
                    None => format!(
                        "There is no teammate called '{wanted}' on this desk or the other desks of your Space. list_teammates says who is here."
                    ),
                },
            ),
            _ => {
                let choices: Vec<String> = named
                    .iter()
                    .map(|persona| match &persona.node {
                        Some(_) => format!("{} (personaId {})", shown(persona), persona.id),
                        None => format!("{} on this desk (personaId {})", persona.name, persona.id),
                    })
                    .collect();
                Err(format!(
                    "{} teammates are called '{wanted}': {}. Name the one you mean by its personaId, \
                     or as Name on Desk for one on a linked desk.",
                    named.len(),
                    choices.join("; ")
                ))
            }
        }
    }

    /// A linked desk's delivery: an item for one of this desk's teammates'
    /// inboxes, a receipt for an item this desk sent there, or the answer
    /// to a request this desk sent before the inbox, which is still
    /// settled. A request and an aside are refused: this desk's teammates
    /// are reached through their inbox (`docs/design/agent-inbox.md`), and
    /// nothing a linked desk sends waits on a card here but an item.
    pub(crate) async fn federation_deliver(
        self: &Arc<Self>,
        desk_id: &str,
        delivery: LinkedDelivery,
    ) -> Result<Value, String> {
        let record = linked::confirmed_record(&self.log, desk_id)
            .ok_or("This desk is not linked with that one.")?;
        // Held after a restore of a file this desk did not make, nothing a
        // linked desk sends moves a restored item, wakes a teammate or takes
        // a restored file's bytes off the desk: an item is answered `later`
        // and kept there, and the rest is refused (`session/restored.rs`).
        if self.held_after_restore() && !matches!(delivery, LinkedDelivery::Item(_)) {
            return Err(HELD_HERE.to_string());
        }
        // This side's switch off takes nothing from that desk: an item meets
        // its `paused` code at the item's door, which an older desk reads.
        if record.paused && !matches!(delivery, LinkedDelivery::Item(_)) {
            return Err(linked::COMMS_OFF.to_string());
        }
        match delivery {
            LinkedDelivery::Request { .. } | LinkedDelivery::Aside { .. } => {
                Err(INBOX_ONLY.to_string())
            }
            LinkedDelivery::Item(item) => self.receive_linked_item(desk_id, item).await,
            LinkedDelivery::Receipt(receipt) => self.linked_receipt(desk_id, &receipt),
            LinkedDelivery::Fetch(fetch) => self.serve_chunk(desk_id, &fetch),
            LinkedDelivery::Result {
                request_id,
                reply,
                failed,
                stopped_by_person,
            } => {
                let reply = crossing(&reply);
                if stopped_by_person {
                    self.stop_linked_request(desk_id, &request_id, reply)?;
                } else {
                    self.settle_linked_request(desk_id, &request_id, reply, failed)?;
                }
                Ok(Value::Null)
            }
        }
    }

    /// Sends the answer to a linked teammate's request back over the link,
    /// marked as the person's when they stopped it. False while the link is
    /// down: the answer waits, saved, and goes when it is up again.
    pub(super) async fn return_linked(
        &self,
        request_id: &str,
        from: &str,
        reply: &str,
        failed: bool,
        stopped_by_person: bool,
    ) -> bool {
        let Some((desk_id, _)) = linked::split(from) else {
            return true;
        };
        // A desk no longer linked has nobody waiting to be told.
        if linked::record(&self.log, desk_id).is_none() {
            return true;
        }
        let delivery = LinkedDelivery::Result {
            request_id: request_id.to_string(),
            reply: crossing(reply),
            failed,
            stopped_by_person,
        };
        match self.deliver_over(desk_id, &delivery).await {
            Ok(_) => true,
            // Either side's switch off: it waits, saved, as for a link down.
            Err(CallError::Offline | CallError::Off) => false,
            Err(CallError::Refused(error)) if error == linked::COMMS_OFF => false,
            // The other desk has nothing waiting for it any more: the
            // person there stopped it, or the link was made again since.
            Err(CallError::Refused(error)) => {
                eprintln!("[link] an answer for {from} was refused: {error}");
                true
            }
        }
    }

    /// A restore can leave mail and grants without their link record. The
    /// first binding is where every kind of link would make them live again.
    /// Serialize with unlink and competing dials: a reconnect must never
    /// close mail that belongs to an already bound link.
    pub(crate) async fn bind_link(
        &self,
        desk_id: &str,
        key: &str,
        space: &crate::spaces::Space,
        ended: &tokio_util::sync::CancellationToken,
    ) -> Result<(), String> {
        let _door = self.linked_door.lock().await;
        let record = linked::record(&self.log, desk_id).ok_or(linked::RELINK)?;
        if !ended.is_cancelled()
            && record.key.as_deref() == Some(key)
            && matches!(&record.space, Some(linked::SpaceBinding::Chosen { id }) if id == &space.id)
        {
            if !self.close_linked_inbox(desk_id, &record.shown()) {
                return Err("Could not close old messages from this desk.".into());
            }
            self.forget_linked_grants(desk_id).await?;
        }
        linked::bind(&self.log, desk_id, key, space, ended)
    }

    /// Ends a link on this desk, whichever side ended it. The record goes
    /// and with it every linked teammate of that desk; messages waiting to
    /// or from them fail with a sentence; approvals waiting for them are
    /// withdrawn, work running for them is stopped, and the standing grants
    /// the person gave them here end too: a link made again later starts
    /// from nothing.
    pub(crate) async fn unlinked(self: &Arc<Self>, desk_id: &str) -> Result<(), String> {
        self.unlinked_if(desk_id, |_| true).await.map(drop)
    }

    /// [`Room::unlinked`], only if `ends` says so of the link's record as it
    /// is behind the door the end goes through, so a record made again while
    /// this waited is kept (`RoomHandle::unlinked_if_still`). Answers whether
    /// the link was ended.
    pub(crate) async fn unlinked_if(
        self: &Arc<Self>,
        desk_id: &str,
        ends: impl FnOnce(Option<&Record>) -> bool,
    ) -> Result<bool, String> {
        // An item at the door is settled first, so none checked before the
        // link ended is kept after it.
        let door = self.linked_door.lock().await;
        let record = linked::record(&self.log, desk_id);
        if !ends(record.as_ref()) {
            return Ok(false);
        }
        // While the record is here the teammates of that desk still have
        // names, for the sentences their senders are told.
        let name = record
            .as_ref()
            .map_or_else(|| "another desk".to_string(), Record::shown);
        self.stop_linked_exchanges(desk_id, &name);
        self.close_linked_inbox(desk_id, &name);
        // Every lease a teammate of that desk was holding here — a
        // collaboration card's, a session grant's — ends, and its epoch goes
        // with it: one ended stays shut, so a link made again in this run of
        // the desk starts its teammates afresh, as a restart does. Each is
        // invalidated, not only taken out of the map, and before the grants
        // are forgotten: an Always answered on an old card, racing this
        // unlink, is checked against its card's leases under the policy
        // lock (`session/asking.rs`), so it is refused rather than written
        // after the forget below. Do not tidy the invalidate away.
        let theirs: Vec<_> = {
            let mut capabilities = lock(&self.capabilities);
            let ids: Vec<String> = capabilities
                .keys()
                .filter(|id| linked::split(id).is_some_and(|(desk, _)| desk == desk_id))
                .cloned()
                .collect();
            ids.iter()
                .filter_map(|id| capabilities.remove(id))
                .collect()
        };
        for epoch in theirs {
            epoch.invalidate();
        }
        self.settle_invalid_collaboration();
        // Its grants go while the record and the door are still held, so a
        // link made again can never meet an old Always: one accepted while
        // this waited for the policy lock would have found no record and
        // been saved beside grants not yet forgotten.
        //
        // The record goes only once every grant has: an end that could not
        // read the room whole or write one grant's end keeps it, says why,
        // and is tried again. A record kept under an earlier admission is
        // still refused at the door and in a dial, and each refusal ends it
        // again (`Remote::end_stale_link`), so the desk admitted again never
        // gets a fresh record beside an Always the end did not take away.
        let forgotten = self.forget_linked_grants(desk_id).await;
        if forgotten.is_ok()
            && let Some(old) = &record
        {
            linked::remove_still(&self.log, old)?;
        }
        // A teammate's `send` to that desk while this waited for the policy
        // lock still found the record and was kept waiting: with the record
        // gone none can be, so what was kept closes now, as the rest did.
        // The first close stays before the wait: a held item's task must
        // find its item closed before the old Always is forgotten.
        self.close_linked_outbox(desk_id, &name);
        self.links.forget(desk_id);
        drop(door);
        forgotten.map(|()| true)
    }

    /// Holds the door every end of a link goes through, as an end that is
    /// slow or never finishes would.
    #[cfg(test)]
    pub(crate) async fn hold_linked_door(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.linked_door.lock().await
    }

    /// Takes away every Always a teammate of that desk held here, and any
    /// one of this desk's held for one of theirs, from the room read whole:
    /// a room that cannot be read whole is an error, never a partial forget.
    async fn forget_linked_grants(&self, desk_id: &str) -> Result<(), String> {
        let _held = self.policy_updates.lock().await;
        super::consent::forget_where(&self.log, |id| {
            linked::split(id).is_some_and(|(desk, _)| desk == desk_id)
        })
    }
}

#[cfg(test)]
mod tests;
