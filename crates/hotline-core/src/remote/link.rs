//! The channel between two linked desks (ADR 0003).
//!
//! The desk that made a link dials the other one's `/v2/link`, directly or
//! through its relay, with its own desk identity: the key the other desk's
//! link record names, never a device key, so a link is a grant of its own,
//! narrower than the owner pairing it was made over. Once the two Noise
//! messages have passed, the channel is symmetric. Either side sends
//! `{id, cmd, params}` and answers the other's by id; a linked desk's
//! commands are answered by `wire::federation` under `Seat::Link`, which
//! permits its roster, its messages and nothing else.
//!
//! The channel is durable by being dialed again: a dial that fails waits
//! with jittered backoff and tries again, for as long as the link exists,
//! every five minutes once the other desk has been away five (`backoff.rs`).
//! Messages meanwhile wait in each desk's exchange queue. An authenticated
//! refusal from the other desk means it ended the link, and this side ends
//! it too.
use super::client::{Client, OpenError};
use super::server::Seat;
use super::*;
use crate::contract::LinkedTeammate;
use crate::linked::{self, Call, CallError, DeskLink, Record};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

/// How often each side looks at its own roster, and publishes it if it moved.
const ROSTER_EVERY: Duration = Duration::from_secs(2);
/// A quiet channel is pinged this often, and given up after three.
const PING_EVERY: Duration = Duration::from_secs(25);
/// The handshake, and each step of making or ending a link, is bounded.
const STEP_WITHIN: Duration = Duration::from_secs(10);
/// The largest frame either desk reads or sends over a link, as for a phone.
/// A roster of 200 rows, a whole message or a whole answer fits in it.
const FRAME_MAX: usize = 1024 * 1024;

impl Remote {
    fn link_registry(&self) -> Result<Arc<linked::Links>, String> {
        self.agents()?
            .parts
            .links
            .clone()
            .ok_or_else(|| "This desk cannot link with another.".to_string())
    }

    /// Every desk this one is linked with, and how each link is doing.
    pub fn desk_links(&self) -> Result<Vec<DeskLink>, String> {
        let links = self.link_registry()?;
        Ok(linked::records(&self.agents()?.log)
            .into_iter()
            .map(|record| {
                let (state, error) = links.state(&record.desk_id);
                let teammates = links.roster(&record.desk_id).unwrap_or_else(|| {
                    record
                        .teammates
                        .iter()
                        .map(|known| LinkedTeammate {
                            persona_id: known.persona_id.clone(),
                            name: known.name.clone(),
                            state: "offline".into(),
                            ..Default::default()
                        })
                        .collect()
                });
                DeskLink {
                    own_name: (record.shown() != record.name).then(|| record.name.clone()),
                    name: record.shown(),
                    their_side: links.theirs(&record.desk_id),
                    this_desk_id: self.status_desktop_id(),
                    asking: record.asking,
                    asked: record.asked_at.is_some(),
                    desk_id: record.desk_id,
                    dials: record.dials,
                    state,
                    error,
                    teammates,
                    takes_messages: !record.paused,
                }
            })
            .collect())
    }

    fn desk_link(&self, desk_id: &str) -> Result<DeskLink, String> {
        self.desk_links()?
            .into_iter()
            .find(|link| link.desk_id == desk_id)
            .ok_or_else(|| "This desk is not linked with that one.".to_string())
    }

    /// Links this desk with `desk_id`, a desk this computer is paired with as
    /// an owner. The other desk records the link over that owner seat, both
    /// sides keep it as a room event, and this side dials from then on.
    pub async fn link(self: &Arc<Self>, desk_id: &str) -> Result<DeskLink, String> {
        let links = self.link_registry()?;
        let log = &self.agents()?.log;
        if linked::record(log, desk_id).is_some() {
            return self.desk_link(desk_id);
        }
        let me = self.status_desktop_id();
        if desk_id == me {
            return Err("A desk cannot link with itself.".into());
        }
        let desk = relay::paired(&self.root)
            .into_iter()
            .find(|desk| desk.desk_id == desk_id)
            .ok_or("Connect to that desk first, then link with it.")?;
        let (_, public) = self.noise_keys()?;
        let mut owner = Client::new(self.store.clone())
            .open(&desk, None)
            .await
            .map_err(|error| error.to_string())?;
        let ask = json!({"id": 1, "cmd": "desks.link_accept", "params": {
            "deskId": me, "name": desktop_name(), "key": URL_SAFE_NO_PAD.encode(public),
        }});
        tokio::time::timeout(STEP_WITHIN, owner.send(Message::text(ask.to_string())))
            .await
            .ok()
            .and_then(Result::ok)
            .ok_or("The desk disconnected.")?;
        let answer = tokio::time::timeout(STEP_WITHIN, async {
            while let Some(Ok(message)) = owner.next().await {
                if let Message::Text(text) = message
                    && let Ok(frame) = serde_json::from_str::<Value>(&text)
                    && frame["id"] == 1
                {
                    return Some(frame);
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        let _ = tokio::time::timeout(STEP_WITHIN, owner.close()).await;
        // An ask that reached the other desk and went unanswered may have
        // been accepted there, so the link is kept and dialed: the other
        // desk's key either opens the channel, or refuses this desk's,
        // which ends the link here as any refusal does.
        let mut name = linked::plain(&desk.name, 80);
        if let Some(answer) = answer {
            if answer["ok"] != true {
                return Err(refusal(&answer));
            }
            if answer["result"]["deskId"] != desk_id {
                return Err("That desk answered as another desk.".into());
            }
            let named = linked::plain(answer["result"]["name"].as_str().unwrap_or(""), 80);
            if !named.is_empty() {
                name = named;
            }
        }
        linked::save(
            log,
            &Record {
                desk_id: desk_id.to_string(),
                name,
                dials: true,
                key: None,
                teammates: Vec::new(),
                paused: false,
                called: None,
                whole: false,
                asked_at: None,
                declined_at: None,
                asking: false,
                ask_open: false,
            },
        )?;
        // A link made again after an unlink starts from nothing.
        links.forget(desk_id);
        self.dial(desk_id.to_string());
        self.desk_link(desk_id)
    }

    /// The other half of [`Self::link`]: trust `key`, the other desk's own
    /// identity, for `/v2/link`. Asked over an owner seat here, so it is the
    /// owner's decision on this desk too.
    pub async fn accept_link(&self, desk_id: &str, name: &str, key: &str) -> Result<Value, String> {
        let Agents { log, room, .. } = self.agents()?;
        let name = linked::plain(name, 80);
        if !linked::valid_desk_id(desk_id) || desk_id == self.status_desktop_id() {
            return Err("That is not another desk's id.".into());
        }
        if name.is_empty() || name.chars().count() > 80 {
            return Err("Name the desk in 1–80 characters.".into());
        }
        if URL_SAFE_NO_PAD
            .decode(key)
            .map_or(true, |key| key.len() != 32)
        {
            return Err("That is not a desk identity key.".into());
        }
        if linked::record(log, desk_id).is_some_and(|record| record.dials) {
            return Err("This desk already links with that one from here.".into());
        }
        // A link accepted again — the other desk ended it while this one
        // could not hear, and linked again — ends the old one first, with
        // everything it held, so the new one starts from nothing.
        if linked::record(log, desk_id).is_some() {
            room.unlinked(desk_id).await?;
        }
        // Nor does anything a frame of an earlier link left behind here.
        if let Ok(links) = self.link_registry() {
            links.forget(desk_id);
        }
        linked::save(
            log,
            &Record {
                desk_id: desk_id.to_string(),
                name,
                dials: false,
                key: Some(key.to_string()),
                teammates: Vec::new(),
                paused: false,
                called: None,
                whole: false,
                asked_at: None,
                declined_at: None,
                asking: false,
                ask_open: false,
            },
        )?;
        Ok(json!({"deskId": self.status_desktop_id(), "name": desktop_name()}))
    }

    /// Ends a link: the other desk is told when it can be, and this one
    /// ends it now whatever the other says.
    pub async fn unlink(self: &Arc<Self>, desk_id: &str) -> Result<(), String> {
        let links = self.link_registry()?;
        let Agents { log, room, .. } = self.agents()?;
        let record =
            linked::record(log, desk_id).ok_or("This desk is not linked with that one.")?;
        if links.is_open(desk_id) {
            let _ = tokio::time::timeout(
                STEP_WITHIN,
                links.call(desk_id, "federation.unlink", json!({})),
            )
            .await;
        } else if record.dials {
            // The other desk only hears from this one by being dialed, so
            // one last dial says goodbye. If it is away it will refuse this
            // desk's key when it next answers, and is told then: no, it
            // keeps a link that never dials again, and the person ends it
            // there too.
            let _ = tokio::time::timeout(STEP_WITHIN * 2, self.say_goodbye(desk_id)).await;
        }
        room.unlinked(desk_id).await
    }

    /// This desk's side of a link's "Allow cross-desk communications"
    /// (`inbox/across.rs`, `session/links/comms.rs`).
    pub async fn take_messages(&self, desk_id: &str, on: bool, quiet: bool) -> Result<(), String> {
        let Agents { room, .. } = self.agents()?;
        room.take_messages(desk_id, on, quiet).await
    }

    /// The person's answer to a linked desk's ask to turn this side on.
    pub async fn answer_comms(&self, desk_id: &str, allow: bool) -> Result<(), String> {
        let Agents { room, .. } = self.agents()?;
        room.answer_comms(desk_id, allow).await
    }

    /// The person's own name for a linked desk here (`linked::rename`).
    pub fn rename_link(&self, desk_id: &str, name: &str) -> Result<DeskLink, String> {
        linked::rename(&self.agents()?.log, desk_id, name, &desktop_name())?;
        self.desk_link(desk_id)
    }

    async fn say_goodbye(&self, desk_id: &str) -> Result<(), OpenError> {
        let mut channel = self.open_link(desk_id).await?;
        let goodbye = json!({"id": 1, "cmd": "federation.unlink", "params": {}});
        channel
            .send(Message::text(goodbye.to_string()))
            .await
            .map_err(|_| OpenError::Unreachable("The desk disconnected.".into()))?;
        while let Some(Ok(message)) = channel.next().await {
            // Its answer, not its own first command, which may share the id.
            if let Message::Text(text) = message
                && serde_json::from_str::<Value>(&text)
                    .is_ok_and(|frame| frame["id"] == 1 && frame.get("ok").is_some())
            {
                break;
            }
        }
        let _ = channel.close().await;
        Ok(())
    }

    /// Dials every link this desk made. Called once the desk is up.
    pub(super) fn restore_links(self: &Arc<Self>) {
        let Ok(agents) = self.agents() else {
            return;
        };
        for record in linked::records(&agents.log) {
            if record.dials {
                self.dial(record.desk_id);
            }
        }
    }

    async fn open_link(&self, desk_id: &str) -> Result<client::Connection, OpenError> {
        let desk = relay::paired(&self.root)
            .into_iter()
            .find(|desk| desk.desk_id == desk_id)
            .ok_or("This computer no longer pairs with that desk. Connect to it again.")?;
        let (private, _) = self.noise_keys()?;
        Client::new(self.store.clone())
            .link(&desk, &private, &self.status_desktop_id())
            .await
    }

    /// Keeps dialing a link this desk made, for as long as it exists.
    fn dial(self: &Arc<Self>, desk_id: String) {
        let Ok(links) = self.link_registry() else {
            return;
        };
        // One dialer per link, however many times it is asked for.
        let Some(cancel) = links.dialer(&desk_id) else {
            return;
        };
        let remote = self.clone();
        tokio::spawn(async move {
            let Ok(Agents { log, room, .. }) = remote.agents() else {
                return;
            };
            let mut backoff = super::backoff::Backoff::default();
            loop {
                if !linked::record(log, &desk_id).is_some_and(|record| record.dials) {
                    return;
                }
                let opened = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return,
                    opened = remote.open_link(&desk_id) => opened,
                };
                match opened {
                    // Unlinked while this dial was opening: the channel is
                    // dropped unused, and nothing of the link is made again.
                    Ok(_) if cancel.is_cancelled() => return,
                    Ok(channel) => {
                        let opened = tokio::time::Instant::now();
                        session(remote.clone(), channel, desk_id.clone(), cancel.clone()).await;
                        // A channel that stood a while starts the backoff over;
                        // one closed at once is a desk refusing, and waits longer.
                        backoff.closed_after(opened.elapsed());
                    }
                    // Only the pinned desk can say this, and it says it when
                    // its link record is gone: it ended the link.
                    // Ending it here can fail, writing the room stream; the
                    // loop goes on, and the next refusal tries again.
                    Err(OpenError::Revoked) => {
                        if cancel.is_cancelled() {
                            return;
                        }
                        match room.unlinked(&desk_id).await {
                            Ok(()) => return,
                            Err(error) => {
                                eprintln!("[link] {desk_id} could not be ended here: {error}");
                                links.closed(
                                    &desk_id,
                                    None,
                                    Some(format!(
                                        "That desk ended the link, and this desk could not end it too: {error}"
                                    )),
                                );
                            }
                        }
                    }
                    Err(error) => {
                        links.closed(&desk_id, None, Some(error.to_string()));
                    }
                }
                // Waits out the schedule, or until this computer's owner
                // session reaches that desk, which says it is back.
                let mut reach = super::backoff::Reach::watch();
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = tokio::time::sleep(backoff.failed()) => {}
                    () = reach.reached(&desk_id) => {}
                }
            }
        });
    }

    /// The token a dialing desk's channel runs under, if `public` is the key
    /// this desk's link record for `desk_id` trusts.
    fn authenticate_link(&self, desk_id: &str, public: &[u8]) -> Option<CancellationToken> {
        if lock(&self.state).endpoints.is_empty() {
            return None;
        }
        let public = URL_SAFE_NO_PAD.encode(public);
        let Agents { log, parts, .. } = self.agents().ok()?;
        linked::record(log, desk_id)
            .filter(|record| !record.dials && record.key.as_deref() == Some(public.as_str()))?;
        Some(parts.links.as_ref()?.token(desk_id).child_token())
    }
}

/// What a desk's refusal to link says to the person. A desk from before
/// links cannot read the command, and answers with every one it can.
pub(super) fn refusal(answer: &Value) -> String {
    let error = answer["error"]
        .as_str()
        .unwrap_or("That desk would not link.");
    if error.contains("unknown variant `desks.link_accept`") {
        return "Update that desk to link with it.".into();
    }
    error.to_string()
}

/// `/v2/link` on the desk being dialed: both Noise messages, then the
/// channel, for a desk whose key this desk's link record names. Any other
/// key is told so under this desk's identity, which is how the dialer learns
/// the link has ended.
pub(super) async fn answer<S>(remote: Arc<Remote>, mut socket: WebSocketStream<S>, seat: Seat)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Binding {
        purpose: String,
        desk_id: String,
    }
    let cancel = lock(&remote.state).cancel.clone();
    let deadline = tokio::time::Instant::now() + STEP_WITHIN;
    let handshake = async {
        let (private, _) = remote.noise_keys().ok()?;
        let mut noise = sealed::responder(&private).ok()?;
        let Message::Binary(first) = socket.next().await?.ok()? else {
            return None;
        };
        if first.len() > 4096 {
            return None;
        }
        let mut payload = [0u8; 4096];
        let size = noise.read_message(&first, &mut payload).ok()?;
        let binding: Binding = serde_json::from_slice(&payload[..size]).ok()?;
        if binding.purpose != "link" || !linked::valid_desk_id(&binding.desk_id) {
            return None;
        }
        let public = noise.get_remote_static()?.to_vec();
        let link = remote.authenticate_link(&binding.desk_id, &public);
        // Turning Remote off refuses every key; that is not the link ending.
        if link.is_none() && cancel.is_cancelled() {
            return None;
        }
        // A relay grant is told its role does not open this door, so its
        // desktop does not take a working relay pairing for a revoked one.
        let relay_grant = || {
            remote
                .authenticate_v2(&public)
                .is_some_and(|phone| phone.role == DeviceRole::Relay)
        };
        let answer = if link.is_some() {
            Vec::new()
        } else if relay_grant() {
            sealed::ROLE_REFUSED.to_vec()
        } else {
            sealed::DEVICE_REJECTED.to_vec()
        };
        let mut response = [0u8; 4096];
        let size = noise.write_message(&answer, &mut response).ok()?;
        socket
            .send(Message::Binary(response[..size].to_vec().into()))
            .await
            .ok()?;
        let link = link?;
        let state = noise.into_transport_mode().ok()?;
        // A linked desk takes an authenticated seat like a device does, under
        // a name no device can have, so the same limits bound it.
        let admitted = format!("link:{}", binding.desk_id);
        let seated = match &seat {
            Seat::Direct(slot) => {
                if !slot.authenticate(&admitted) {
                    return None;
                }
                None
            }
            Seat::Relayed { .. } => Some(remote.admission.seat(&admitted)?),
        };
        Some((
            super::channel::Channel::new(socket, state),
            binding.desk_id,
            link,
            seated,
        ))
    };
    let established = tokio::select! {
        biased;
        () = cancel.cancelled() => return,
        () = seat.expired(deadline) => return,
        result = handshake => result,
    };
    let Some((channel, desk_id, link, _seated)) = established else {
        return;
    };
    // Remote going off, or the relay that carried this, ends it too.
    let ended = link.clone();
    let relayed = match &seat {
        Seat::Relayed { cancel, .. } => cancel.clone(),
        Seat::Direct(_) => CancellationToken::new(),
    };
    let watch = tokio::spawn(async move {
        tokio::select! {
            () = cancel.cancelled() => {},
            () = relayed.cancelled() => {},
            () = ended.cancelled() => {},
        }
        ended.cancel();
    });
    session(remote, channel, desk_id, link).await;
    watch.abort();
    drop(seat);
}

/// One open channel between two linked desks, from either end, until it
/// closes or the link ends.
async fn session<S>(
    remote: Arc<Remote>,
    channel: super::channel::Channel<S>,
    desk_id: String,
    cancel: CancellationToken,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let Ok(Agents { room, parts, .. }) = remote.agents() else {
        return;
    };
    let Some(links) = parts.links.clone() else {
        return;
    };
    let room = room.clone();
    let mut channel = channel.limited(FRAME_MAX);
    let mut throttled = false;
    let (calls, mut waiting) = mpsc::channel::<Call>(32);
    // A link ended while this channel was opening is not registered again.
    let Some(generation) = links.opened_while(&desk_id, &cancel, calls) else {
        return;
    };
    let mut answers: HashMap<i64, oneshot::Sender<Result<Value, CallError>>> = HashMap::new();
    let mut next = 0i64;
    let mut published: Option<(Vec<LinkedTeammate>, Option<crate::contract::LinkSide>)> = None;
    let mut roster = tokio::time::interval(ROSTER_EVERY);
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.tick().await;
    let mut heard = tokio::time::Instant::now();
    // The roster goes before anything else that crosses: a message names its
    // sender, and the other desk takes only senders it has been shown. It is
    // the channel's hello too: its `features` say what this desk takes, and
    // `comms` this desk's side of the link's switch. While either side is
    // off it names nobody.
    let nudge = links.nudger(&desk_id);
    let mut publish = |next: &mut i64| {
        let now = (
            room.federation_roster_entries(&desk_id),
            room.link_side(&desk_id),
        );
        if published.as_ref() == Some(&now) {
            return None;
        }
        *next += 1;
        let mut params = json!({"teammates": now.0, "features": linked::FEATURES});
        if let Some(side) = now.1 {
            params["comms"] = json!(side);
        }
        let frame = json!({"id": *next, "cmd": "federation.roster", "params": params});
        published = Some(now);
        Some(frame)
    };
    let why = loop {
        let mut frames = Vec::new();
        tokio::select! {
            biased;
            () = cancel.cancelled() => break None,
            _ = roster.tick() => frames.extend(publish(&mut next)),
            () = nudge.notified() => frames.extend(publish(&mut next)),
            call = waiting.recv() => {
                let Some(call) = call else { break None };
                frames.extend(publish(&mut next));
                next += 1;
                answers.insert(next, call.answer);
                frames.push(json!({"id": next, "cmd": call.cmd, "params": call.params}));
            }
            _ = ping.tick() => {
                if heard.elapsed() > PING_EVERY * 3 {
                    break Some("The other desk stopped answering.".to_string());
                }
                next += 1;
                frames.push(json!({"id": next, "cmd": "ping"}));
            }
            message = channel.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    // A desk sending faster than its budget is read more
                    // slowly, which holds it back through the socket.
                    if let Some(wait) = links.frame_wait(&desk_id) {
                        if !throttled {
                            eprintln!(
                                "[link] {desk_id} is sending more than {} frames a second; reading it no faster",
                                linked::FRAMES_EVERY_SECOND
                            );
                            throttled = true;
                        }
                        tokio::select! {
                            () = cancel.cancelled() => break None,
                            () = tokio::time::sleep(wait) => {}
                        }
                    } else {
                        throttled = false;
                    }
                    heard = tokio::time::Instant::now();
                    let Ok(received) = serde_json::from_str::<Value>(&text) else { continue };
                    if received.get("ok").is_none() {
                        frames.extend(crate::wire::federation(&received, &desk_id, &room).await);
                    } else if let Some(answer) = received["id"].as_i64().and_then(|id| answers.remove(&id)) {
                        let _ = answer.send(if received["ok"] == true {
                            Ok(received.get("result").cloned().unwrap_or(Value::Null))
                        } else {
                            Err(CallError::Refused(
                                received["error"].as_str().unwrap_or("The other desk refused.").to_string(),
                            ))
                        });
                    }
                }
                Some(Ok(Message::Close(_))) | None => break Some("The other desk closed the link's channel.".to_string()),
                Some(Ok(_)) => {}
                Some(Err(_)) => break Some("The link's channel failed.".to_string()),
            },
        }
        let mut stalled = false;
        for frame in frames {
            let sent =
                tokio::time::timeout(STEP_WITHIN, channel.send(Message::text(frame.to_string())))
                    .await;
            if !matches!(sent, Ok(Ok(()))) {
                stalled = true;
                break;
            }
        }
        if stalled {
            break Some("The other desk stopped reading.".to_string());
        }
    };
    links.closed(&desk_id, Some(generation), why);
    for (_, answer) in answers {
        let _ = answer.send(Err(CallError::Offline));
    }
    let _ = tokio::time::timeout(STEP_WITHIN, channel.close()).await;
}
