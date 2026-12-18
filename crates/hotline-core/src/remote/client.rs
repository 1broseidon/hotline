//! A desk is authenticated by its pinned Noise identity, independently of TLS.
//! Secrets never belong in the shell's desk registry or the loopback window.
use super::{PairKind, PairingPayload, channel::Channel, sealed};
pub use crate::contract::PairedRelay;
use crate::contract::{LinkReach, SpaceMemberRecord};
use crate::credentials::{NativeStore, SecretStore};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, client::TlsStream, rustls};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, protocol::WebSocketConfig},
};

type Socket = WebSocketStream<TlsStream<TcpStream>>;
pub(super) type Connection = Channel<TlsStream<TcpStream>>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedDesk {
    pub desk_id: String,
    pub name: String,
    pub url: String,
    pub desk_key: String,
    /// The desk's address on its relay, tried when its own does not answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    /// The person's public address for the desk, tried after its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public: Option<String>,
    /// The person declined keeping this server as a relay only (ADR 0006
    /// § Migration), so it is not offered again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relay_declined: bool,
}

/// The relay server as the sealed dialer reaches it: its own address, then its
/// public one. A relay is not reached through another relay.
impl From<&PairedRelay> for PairedDesk {
    fn from(relay: &PairedRelay) -> Self {
        Self {
            desk_id: relay.desk_id.clone(),
            name: relay.name.clone(),
            url: relay.url.clone(),
            desk_key: relay.desk_key.clone(),
            relay: None,
            public: relay.public.clone(),
            relay_declined: false,
        }
    }
}

/// What a claimed invitation made of this computer: a device of a desk, or
/// a stand-in on a server's relay.
#[derive(Debug)]
pub enum Paired {
    Desk(PairedDesk),
    Relay(PairedRelay),
}

#[derive(Serialize, Deserialize)]
struct Identity {
    private: [u8; 32],
    desk: [u8; 32],
}

/// The private key this computer's own desk opens a member desk of its
/// Space with, by that desk's key, or none when it may not.
pub(super) type MemberIdentity = Arc<dyn Fn(&str) -> Option<[u8; 32]> + Send + Sync>;

/// What takes the removals of this computer's own desk that a member desk,
/// by its key, handed back as it refused that key.
pub(super) type ToldRemoved = Arc<dyn Fn(&str, Vec<SpaceMemberRecord>) + Send + Sync>;

/// Injectable storage keeps harnesses and client-only shells independent of a room.
#[derive(Clone)]
pub struct Client {
    store: Arc<dyn SecretStore>,
    /// Set only on the client a window's bridge dials with
    /// (`Remote::window_client`): every other client opens a desk under a
    /// pairing or not at all.
    member: Option<(MemberIdentity, ToldRemoved)>,
    /// Set by [`Self::member_row`]: the desk is opened because it is a
    /// member of this desk's Space, never under a saved pairing.
    member_row: bool,
    routes: Option<std::sync::Weak<super::Remote>>,
}
impl Default for Client {
    fn default() -> Self {
        Self::new(Arc::new(NativeStore))
    }
}

/// What claiming an invitation made of this computer, and for a desktop
/// invitation the code both computers show until the desk confirms it.
#[derive(Debug)]
pub struct Invited {
    pub paired: Paired,
    pub code: Option<String>,
}

/// What a desktop is told of a phone's invitation, before it is spent.
pub const PHONE_INVITATION: &str = "Needs a desktop invitation.";
/// What a desktop is told of a desk invitation pasted to operate a desk.
pub const DESK_INVITATION: &str = "That invitation links desks.";
/// What a claim is told when the desk's invitation is of another kind.
const OTHER_KIND: &str = "That invitation is another kind.";

/// Claims an invitation as this computer: a desk's, or a relay's.
pub async fn pair(payload: &PairingPayload, device_name: &str) -> Result<Paired, String> {
    Ok(invited(payload, device_name).await?.paired)
}

/// [`pair`], with the code a desktop invitation shows: the window's own
/// claim. A desk's invitation from under the version floor (task-606) is
/// refused before it is spent, so the older desk keeps no grant for it; a
/// relay's is claimed as before.
pub async fn invited(payload: &PairingPayload, device_name: &str) -> Result<Invited, String> {
    refuse_under_floor(payload)?;
    Client::default().claim(payload, device_name).await
}

/// Refuses the invitation of a desk under the version floor, which a window
/// from 0.53 on neither opens nor pairs with. A relay's is not a desk's.
pub fn refuse_under_floor(payload: &PairingPayload) -> Result<(), String> {
    if payload.role != crate::contract::DeviceRole::Relay
        && !super::floor::current(payload.generation.map(u64::from))
    {
        return Err(super::floor::UPDATE_THAT_DESK.into());
    }
    Ok(())
}

impl Client {
    pub fn new(store: Arc<dyn SecretStore>) -> Self {
        Self {
            store,
            member: None,
            member_row: false,
            routes: None,
        }
    }

    /// The client of a window's bridge: a paired desk's, or with
    /// [`Self::member_row`] a member desk's of this computer's desk's Space.
    pub(super) fn for_window(
        store: Arc<dyn SecretStore>,
        member: MemberIdentity,
        told_removed: ToldRemoved,
        routes: std::sync::Weak<super::Remote>,
    ) -> Self {
        Self {
            store,
            member: Some((member, told_removed)),
            member_row: false,
            routes: Some(routes),
        }
    }

    /// This client for a desk the window lists because the Space's member
    /// list names it, not because this computer paired with it: it opens
    /// that desk under this desk's member key only. A pairing key saved for
    /// the same desk (one an unfinished claim left, say) is never used, so
    /// it can neither block the member's dial nor stand in for it. Without
    /// it, the client opens a desk under its pairing key only, and a window
    /// whose key for it is missing takes the desk as unpaired.
    pub fn member_row(mut self) -> Self {
        self.member_row = true;
        self
    }

    /// The public key this computer's window is paired with the desk
    /// `desk_key` under, if it is: what that desk's grant for it names.
    pub(super) fn window_key(&self, desk_key: &str) -> Option<String> {
        use snow::resolvers::CryptoResolver;
        let desk = decode_key(desk_key).ok()?;
        let bytes = self.store.get(&identity_slot(desk_key)).ok()??;
        let identity = read_identity(&bytes, &desk).ok()?;
        let mut dh =
            snow::resolvers::DefaultResolver.resolve_dh(&snow::params::DHChoice::Curve25519)?;
        dh.set(&identity.private);
        Some(URL_SAFE_NO_PAD.encode(dh.pubkey()))
    }

    /// Finish setup for an existing teammate link. The invitation carries a
    /// Noise key but no desk id. Check the link's pin before touching the
    /// key store or spending the invitation, then check the sealed reply's
    /// id and the still-current link before the window saves or confirms it.
    pub async fn claim_linked_desktop(
        &self,
        log: &crate::log::Log,
        expected_desk_id: &str,
        payload: &PairingPayload,
        device_name: &str,
    ) -> Result<Invited, String> {
        refuse_under_floor(payload)?;
        if payload.kind != Some(PairKind::Desktop)
            || payload.role != crate::contract::DeviceRole::Owner
        {
            return Err(PHONE_INVITATION.into());
        }
        let matches_link = || {
            crate::linked::confirmed_record(log, expected_desk_id)
                .is_some_and(|link| link.key.as_deref() == Some(payload.desk_key.as_str()))
        };
        const MISMATCH: &str = "Use a desktop invitation from the linked desk you selected.";
        if !matches_link() {
            return Err(MISMATCH.into());
        }
        let invited = self.claim(payload, device_name).await?;
        if !matches!(&invited.paired, Paired::Desk(desk) if desk.desk_id == expected_desk_id)
            || !matches_link()
        {
            return Err(MISMATCH.into());
        }
        Ok(invited)
    }

    /// Claims a desk's invitation. A relay's is refused before it is spent.
    pub async fn pair(
        &self,
        payload: &PairingPayload,
        device_name: &str,
    ) -> Result<PairedDesk, String> {
        if payload.role == crate::contract::DeviceRole::Relay {
            return Err("This invitation is for using the server as a relay.".into());
        }
        match self.claim(payload, device_name).await?.paired {
            Paired::Desk(desk) => Ok(desk),
            Paired::Relay(_) => Err("The desk granted a different pairing role.".into()),
        }
    }

    /// Claims a relay's invitation. Any other is refused before it is spent.
    pub async fn pair_relay(
        &self,
        payload: &PairingPayload,
        device_name: &str,
    ) -> Result<PairedRelay, String> {
        if payload.role != crate::contract::DeviceRole::Relay {
            return Err("This invitation is not for a relay.".into());
        }
        match self.claim(payload, device_name).await?.paired {
            Paired::Relay(relay) => Ok(relay),
            Paired::Desk(_) => Err("The desk granted a different pairing role.".into()),
        }
    }

    pub(super) async fn claim(
        &self,
        payload: &PairingPayload,
        device_name: &str,
    ) -> Result<Invited, String> {
        // A phone's or a desk's invitation is refused before it is spent:
        // this computer claims as a desktop or a relay stand-in only.
        match payload.kind {
            Some(PairKind::Phone) => return Err(PHONE_INVITATION.into()),
            Some(PairKind::Desk) => return Err(DESK_INVITATION.into()),
            Some(PairKind::Desktop) | None => {}
        }
        let desk = checked(payload, device_name)?;
        let slot = identity_slot(&payload.desk_key);
        let identity = {
            // SecretStore exposes individual operations, not compare-and-set.
            // Keep concurrent first claims in this client process on one key.
            static FIRST_KEY: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _guard = super::lock(&FIRST_KEY);
            if let Some(bytes) = self.store.get(&slot).map_err(storage)? {
                read_identity(&bytes, &desk)?
            } else {
                let (private, _) = sealed::keypair()?;
                let identity = Identity { private, desk };
                // Persist before consuming the single-use invitation. A dropped
                // reply can then be recovered by pairing the same device again.
                self.store
                    .set(&slot, &serde_json::to_vec(&identity).map_err(storage)?)
                    .map_err(storage)?;
                identity
            }
        };
        let claim = claim_body(payload, device_name);
        let (_, reply, hash) =
            handshake_first(addresses(payload), "v2/pair", &identity, &claim).await?;
        let reply: Value = serde_json::from_slice(&reply)
            .map_err(|_| "The desk sent an invalid pairing reply.")?;
        match reply["refused"].as_str() {
            Some("relay") => {
                return Err("This invitation is for using the server as a relay.".into());
            }
            Some("device") => return Err("This invitation is not for a relay.".into()),
            Some(_) => return Err(OTHER_KIND.into()),
            None => {}
        }
        let code = (payload.kind == Some(PairKind::Desktop)).then(|| sealed::pair_code(&hash));
        let desk_id = reply["deskId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("Update the desk to support desktop pairing.")?;
        if reply["role"] != serde_json::to_value(payload.role).map_err(storage)? {
            return Err("The desk granted a different pairing role.".into());
        }
        let name = reply["deskName"].as_str().unwrap_or(&payload.name).into();
        if payload.role == crate::contract::DeviceRole::Relay {
            return Ok(Invited {
                paired: Paired::Relay(PairedRelay {
                    desk_id: desk_id.into(),
                    name,
                    url: payload.url.clone(),
                    desk_key: payload.desk_key.clone(),
                    public: payload.public.clone(),
                }),
                code,
            });
        }
        Ok(Invited {
            paired: Paired::Desk(PairedDesk {
                desk_id: desk_id.into(),
                name,
                url: payload.url.clone(),
                desk_key: payload.desk_key.clone(),
                relay: payload.relay.clone(),
                public: payload.public.clone(),
                relay_declined: false,
            }),
            code,
        })
    }

    /// Moves this device's owner grant on `desk` to a relay grant, over its
    /// own wire (ADR 0006 § Migration), and answers the server as a relay.
    /// The server ends this device's sessions as it moves the grant, which
    /// may cut the answer off; then a `/v2` refused for its role is the
    /// answer, since only the move makes an owner key refused there.
    pub async fn become_relay(&self, desk: &PairedDesk) -> Result<PairedRelay, String> {
        let mut wire = self
            .open(desk, None)
            .await
            .map_err(|error| error.to_string())?;
        let hello = match tokio::time::timeout(Duration::from_secs(5), wire.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => serde_json::from_str::<Value>(&text).ok(),
            _ => None,
        }
        .ok_or("The server did not say hello.")?;
        let serves = serves(&hello);
        if !serves.iter().any(|capability| capability == "relay") {
            return Err("That server does not run a relay.".into());
        }
        let command = json!({"id": 1, "cmd": "remote.become_relay", "params": {}});
        wire.send(Message::text(command.to_string()))
            .await
            .map_err(|_| "The server disconnected.")?;
        let answer = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(Ok(message)) = wire.next().await {
                if let Message::Text(text) = message
                    && let Ok(reply) = serde_json::from_str::<Value>(&text)
                    && reply["id"] == 1
                {
                    return Some(reply);
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        drop(wire);
        match answer {
            Some(reply) if reply["ok"] == true => {}
            Some(reply) => {
                return Err(reply["error"]
                    .as_str()
                    .unwrap_or("The server refused that.")
                    .into());
            }
            None => match self.open(desk, None).await {
                Err(OpenError::NotPermitted) => {}
                _ => {
                    return Err(
                        "The server did not say whether it kept this computer as a relay. Try again."
                            .into(),
                    );
                }
            },
        }
        Ok(PairedRelay {
            desk_id: desk.desk_id.clone(),
            name: desk.name.clone(),
            url: desk.url.clone(),
            desk_key: desk.desk_key.clone(),
            public: desk.public.clone(),
        })
    }

    /// The desk's wire, or with `screen` one teammate's computer or
    /// browser screen, bound to that teammate inside the Noise payload.
    pub(super) async fn open(
        &self,
        desk: &PairedDesk,
        screen: Option<(super::bridge::Viewer, &str, Option<&str>)>,
    ) -> Result<Connection, OpenError> {
        let (path, payload) = match screen {
            Some((viewer, id, site)) => {
                if id.is_empty()
                    || !id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return Err("Invalid teammate ID.".into());
                }
                let named = viewer.name();
                // A site rides in the authenticated payload, never the path
                // a proxy or relay could rewrite.
                let payload = match site {
                    Some(site) => json!({"purpose":named,"personaId":id,"site":site}),
                    None => json!({"purpose":named,"personaId":id}),
                };
                (format!("v2/{named}/{id}/ws"), payload.to_string())
            }
            None => ("v2".into(), String::new()),
        };
        let Some(remote) = &self.routes else {
            return self.sealed(desk, &path, &payload).await;
        };
        let remote = remote.upgrade().ok_or("This window closed.")?;
        let cancel = super::lock(&remote.state).link_route.clone();
        let Some(route) = remote.member_route(&desk.desk_key) else {
            // Never open a scoped URL from a stale shell pairing.
            if [Some(&desk.url), desk.public.as_ref(), desk.relay.as_ref()]
                .into_iter()
                .flatten()
                .any(|s| s.contains("/s/") && relay_desk_id(s).is_some())
            {
                return Err("Reopen the Space to check this route.".into());
            }
            return self.sealed(desk, &path, &payload).await;
        };
        let mut target = desk.clone();
        let mut direct = [Some(desk.url.clone()), desk.public.clone()]
            .into_iter()
            .flatten()
            .filter(|v| relay_desk_id(v).is_none());
        let base = route
            .as_ref()
            .filter(|v| relay_desk_id(v).is_none())
            .cloned();
        target.relay = route.filter(|v| relay_desk_id(v).is_some());
        target.url = direct
            .next()
            .or_else(|| base.clone())
            .or_else(|| target.relay.clone())
            .ok_or("Unavailable. Open this desk on its own network, or pair it again.")?;
        target.public = direct.next().or(base).filter(|v| *v != target.url);
        target.relay = target.relay.filter(|v| *v != target.url);
        tokio::select! {
            biased;
            ()=cancel.cancelled()=>Err("The Space changed its route.".into()),
            result=self.sealed(&target,&path,&payload)=>result.map(|wire|wire.until_cancelled(cancel.clone())),
        }
    }

    /// A registration uses the desk's admitted Noise identity, including
    /// when it has a separate owner pairing with the same server.
    pub(super) async fn register_space(
        desk: &PairedDesk,
        private: [u8; 32],
        name: &str,
        capability: Option<&str>,
    ) -> Result<Connection, OpenError> {
        let identity = Identity {
            private,
            desk: decode_key(&desk.desk_key)?,
        };
        let (path, payload) = if let Some(ticket) = capability {
            (
                "v2/relay/accept",
                json!({"purpose":"space-accept-v1","registration":name,"capability":ticket}),
            )
        } else {
            (
                "v2/relay",
                json!({"purpose":"space-relay-v1","deskId":name}),
            )
        };
        sealed_as(desk, &identity, path, &payload.to_string()).await
    }

    /// Stands in for this computer's own desk, `desk_id`, on `desk`'s relay.
    pub(super) async fn host_relay(
        &self,
        desk: &PairedDesk,
        desk_id: &str,
    ) -> Result<Connection, OpenError> {
        let payload = json!({"purpose":"relay","deskId":desk_id}).to_string();
        self.sealed(desk, "v2/relay", &payload).await
    }

    pub(super) async fn accept_relay(
        &self,
        desk: &PairedDesk,
        capability: &str,
    ) -> Result<Socket, OpenError> {
        let payload = json!({"purpose":"relay-accept","capability":capability}).to_string();
        Ok(self
            .sealed(desk, "v2/relay/accept", &payload)
            .await?
            .into_socket())
    }

    /// Opens `desk`'s link door as this computer's own desk, `desk_id`, with
    /// that desk's identity key (ADR 0003). The other desk's link record
    /// trusts that key, not this device's: a link is between two desks.
    ///
    /// Answers the channel and the generation the other desk said (task-606,
    /// version floor). A desk from 0.53 on lets a dial in with its
    /// generation as the handshake's answer, sealed by its pinned key, and
    /// this desk says its own as the channel's first frame; a desk before
    /// lets it in with an empty answer, so none. A desk of this one's
    /// `generation` under the floor dials as 0.52 did, and takes any answer
    /// but an empty one as a refusal.
    pub(super) async fn link(
        &self,
        desk: &PairedDesk,
        private: &[u8; 32],
        desk_id: &str,
        generation: u32,
    ) -> Result<(Connection, Option<u64>), OpenError> {
        let identity = Identity {
            private: *private,
            desk: decode_key(&desk.desk_key)?,
        };
        let payload = json!({"purpose":"link","deskId":desk_id}).to_string();
        let addresses = [
            Some(desk.url.as_str()),
            desk.public.as_deref(),
            desk.relay.as_deref(),
        ];
        let (mut channel, response, _) =
            handshake_first(addresses, "v2/link", &identity, &payload).await?;
        refused(&response)?;
        if response.is_empty() {
            return Ok((channel, None));
        }
        let said = (generation >= super::floor::FLOOR)
            .then(|| serde_json::from_slice::<Value>(&response).ok())
            .flatten()
            .as_ref()
            .and_then(super::floor::said)
            .ok_or("The desk refused this session.")?;
        // Said before anything else crosses: the other desk lets the
        // channel stand only once it has heard it.
        channel
            .send(Message::text(json!({"generation": generation}).to_string()))
            .await
            .map_err(|_| OpenError::Unreachable("The desk disconnected.".into()))?;
        Ok((channel, Some(said)))
    }

    /// Claims a desk invitation as this computer's own desk, `desk_id`,
    /// under that desk's identity key `private` (the key `link` dials with),
    /// pinned to the inviting desk's key, at `at`: those of the invitation's
    /// addresses this desk may dial ([`invitation_at`]), never the others.
    /// Answers that desk's id, its name and the code both desks show until
    /// it confirms.
    pub(super) async fn claim_link(
        payload: &PairingPayload,
        at: &LinkReach,
        private: &[u8; 32],
        desk_id: &str,
        name: &str,
        endpoints: &LinkReach,
    ) -> Result<(String, String, String), String> {
        if payload.kind != Some(PairKind::Desk) {
            return Err("That is not a desk invitation.".into());
        }
        let identity = Identity {
            private: *private,
            desk: checked(payload, name)?,
        };
        let claim = json!({
            "secret": payload.secret,
            "name": name.trim(),
            "purpose": "link",
            "deskId": desk_id,
            "endpoints": endpoints,
        })
        .to_string();
        let at = [at.url.as_deref(), at.public.as_deref(), at.relay.as_deref()];
        let (_, reply, hash) = handshake_first(at, "v2/pair", &identity, &claim).await?;
        let reply: Value = serde_json::from_slice(&reply)
            .map_err(|_| "The desk sent an invalid pairing reply.")?;
        match reply["refused"].as_str() {
            Some("linked") => return Err(super::v2::UNLINK_FIRST.into()),
            Some("full") => return Err("That desk has too many links.".into()),
            Some(_) => return Err(OTHER_KIND.into()),
            None => {}
        }
        let their_id = reply["deskId"]
            .as_str()
            .filter(|id| crate::linked::valid_desk_id(id))
            .ok_or("The desk sent an invalid pairing reply.")?;
        let their_name = crate::linked::plain(reply["name"].as_str().unwrap_or(""), 80);
        let their_name = if their_name.is_empty() {
            crate::linked::plain(&payload.name, 80)
        } else {
            their_name
        };
        Ok((their_id.into(), their_name, sealed::pair_code(&hash)))
    }

    async fn sealed(
        &self,
        desk: &PairedDesk,
        path: &str,
        payload: &str,
    ) -> Result<Connection, OpenError> {
        let key = decode_key(&desk.desk_key)?;
        const MISSING: &str = "This desk's device key is missing. Pair this device again.";
        // The two rows are exclusive. A paired row is opened under its
        // pairing key alone, and a member row under this desk's member key
        // alone: neither ever stands in for the other.
        let opened = if self.member_row {
            // A desk of this desk's Space, under this desk's key, asked
            // for at each dial. A saved pairing key is not looked at.
            let (member, told_removed) = self.member.as_ref().ok_or(MISSING)?;
            let identity = Identity {
                private: member(&desk.desk_key).ok_or(MISSING)?,
                desk: key,
            };
            let opened = sealed_as(desk, &identity, path, payload).await;
            // Refused with this desk's own removal from the Space: its
            // list takes it, and the desk leaves.
            if let Err(OpenError::Removed(records)) = &opened {
                told_removed(&desk.desk_key, records.clone());
            }
            // Refused with no removal, the desk may only not have heard of
            // this desk's admission yet: dialled again.
            match opened {
                Err(OpenError::Revoked) => Err(OpenError::NotAdmitted),
                other => other,
            }
        } else {
            match self
                .store
                .get(&identity_slot(&desk.desk_key))
                .map_err(storage)?
            {
                Some(bytes) => sealed_as(desk, &read_identity(&bytes, &key)?, path, payload).await,
                // A window's paired row with no key saved for it is
                // unpaired, as a revoked one is: paired again, never
                // opened under the member key.
                None if self.member.is_some() => Err(OpenError::Revoked),
                None => Err(MISSING.into()),
            }
        };
        // To a window either is the same refusal: this key opens nothing.
        opened.map_err(|error| match error {
            OpenError::Removed(_) => OpenError::Revoked,
            other => other,
        })
    }
}

/// A sealed socket to `desk` under `identity`, through its public address
/// and then its relay when its own address does not answer.
async fn sealed_as(
    desk: &PairedDesk,
    identity: &Identity,
    path: &str,
    payload: &str,
) -> Result<Connection, OpenError> {
    let addresses = [
        Some(desk.url.as_str()),
        desk.public.as_deref(),
        desk.relay.as_deref(),
    ];
    let (channel, response, _) = handshake_first(addresses, path, identity, payload).await?;
    refused(&response)?;
    if !response.is_empty() {
        return Err("The desk refused this session.".into());
    }
    Ok(channel)
}

/// The refusals a desk's answer to a sealed handshake names.
fn refused(response: &[u8]) -> Result<(), OpenError> {
    // handshake() returns this payload only after Noise verifies the
    // pinned responder. Network/TLS/unauthenticated failures cannot revoke.
    if response == sealed::DEVICE_REJECTED {
        return Err(OpenError::Revoked);
    }
    // The same refusal from a desk whose Space's list holds this key
    // removed: it hands the removals back (`Remote::refusal`).
    if let Ok(said) = serde_json::from_slice::<Value>(response)
        && said["error"] == "device_not_authorized"
    {
        return Err(
            match serde_json::from_value::<Vec<SpaceMemberRecord>>(said["removed"].clone()) {
                Ok(records) if !records.is_empty() => OpenError::Removed(records),
                _ => OpenError::Revoked,
            },
        );
    }
    // Known, and waiting on the person's yes there: kept, and tried again.
    if response == sealed::UNCONFIRMED {
        return Err(OpenError::Unconfirmed);
    }
    // The key is known and its grant stands; this door is not its role's.
    if response == sealed::ROLE_REFUSED {
        return Err(OpenError::NotPermitted);
    }
    Ok(())
}

#[cfg(test)]
mod discovery_tests {
    use super::*;

    #[test]
    fn relay_addresses_match_the_phones_path_and_security_rules() {
        assert_eq!(
            relay_endpoint(" https://RELAY.example:443/room.v2/relay/desk-1/// "),
            Some("https://relay.example/room.v2/relay/desk-1".into())
        );
        for invalid in [
            "https://desk.example",
            "http://relay.example/relay/desk",
            "https://user@relay.example/relay/desk",
            "https://relay.example/relay/desk?token=t",
            "https://relay.example/relay/desk#fragment",
            "https://relay.example/relay/desk/v2",
            "https://relay.example/relay/desk_1",
            "https://relay.example//relay/desk",
            "https://relay.example/base%20path/relay/desk",
        ] {
            assert_eq!(relay_endpoint(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn discovery_requires_the_expected_v2_team_hello_and_can_clear_a_relay() {
        let mut hello = json!({
            "type":"hello", "protocolVersion":2, "desktopId":"desk", "mode":"team",
            "endpoints":["https://desk.example","https://relay.example/base/relay/desk/"]
        });
        assert_eq!(
            hello_relay(&hello.to_string(), "desk").unwrap().relay,
            Some(Some("https://relay.example/base/relay/desk".into()))
        );
        assert!(hello_relay(&hello.to_string(), "other-desk").is_none());
        for (field, value) in [
            ("protocolVersion", json!(1)),
            ("type", json!("reply")),
            ("mode", json!("computer")),
        ] {
            let mut malformed = hello.clone();
            malformed[field] = value;
            assert!(hello_relay(&malformed.to_string(), "desk").is_none());
        }
        hello["endpoints"] = json!(["https://desk.example"]);
        assert_eq!(
            hello_relay(&hello.to_string(), "desk").unwrap().relay,
            Some(None)
        );
        hello["endpoints"] = json!([]);
        assert_eq!(
            hello_relay(&hello.to_string(), "desk").unwrap().relay,
            Some(None)
        );
    }

    #[test]
    fn malformed_or_missing_endpoints_do_not_clear_a_known_relay() {
        let mut hello = json!({
            "type":"hello", "protocolVersion":2, "desktopId":"desk", "mode":"team"
        });
        assert!(
            hello_relay(&hello.to_string(), "desk")
                .unwrap()
                .relay
                .is_none()
        );
        for endpoints in [
            json!(null),
            json!("https://relay.example/relay/desk"),
            json!([null]),
            json!(["https://desk.example", 42]),
            json!(["http://relay.example/relay/desk"]),
            json!(["https://relay.example/relay/desk?token=secret"]),
        ] {
            hello["endpoints"] = endpoints;
            assert!(
                hello_relay(&hello.to_string(), "desk")
                    .unwrap()
                    .relay
                    .is_none()
            );
        }
    }
}

#[derive(Debug)]
pub(super) enum OpenError {
    Unreachable(String),
    Revoked,
    /// Refused as [`Self::Revoked`] by a desk whose Space's member list
    /// holds the dialling key removed, with the removals of that key. Only
    /// a dial under this computer's own desk key is ever answered so.
    Removed(Vec<SpaceMemberRecord>),
    /// The grant stands but does not open this door: a relay grant at the
    /// wire. Never a reason to forget a pairing.
    NotPermitted,
    /// A desktop's pairing or a desk's link the desk has not confirmed yet.
    Unconfirmed,
    /// A member desk refused this desk's member key without saying it was
    /// removed: it may not have heard of the admission yet, so the window
    /// dials it again, slowly. Only a member row's dial is answered so.
    NotAdmitted,
}
impl From<String> for OpenError {
    fn from(message: String) -> Self {
        Self::Unreachable(message)
    }
}
impl From<&str> for OpenError {
    fn from(message: &str) -> Self {
        Self::Unreachable(message.into())
    }
}
impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable(message) => f.write_str(message),
            Self::Revoked | Self::Removed(_) => {
                f.write_str("This device is no longer authorized. Pair it again.")
            }
            Self::NotPermitted => {
                f.write_str("This computer is paired with that server only to use its relay.")
            }
            Self::Unconfirmed => f.write_str(UNCONFIRMED),
            Self::NotAdmitted => f.write_str(NOT_ADMITTED),
        }
    }
}

/// The capabilities a pair answer or a hello says the server runs.
fn serves(said: &Value) -> Vec<String> {
    said["serves"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

/// What a computer shows while the desk it claimed waits on the person's yes.
pub const UNCONFIRMED: &str = "Confirm on the other computer.";
/// What a window shows while a member desk has not heard this desk joined.
pub const NOT_ADMITTED: &str =
    "That desk has not heard this desk joined the Space yet. Trying again.";

/// The checks every claim makes before it is spent: the invitation's
/// version, time, desk key, address and secret, and the name it is
/// claimed under. Answers the desk key to pin.
fn checked(payload: &PairingPayload, device_name: &str) -> Result<[u8; 32], String> {
    if payload.version != 2 {
        return Err("This pairing invitation needs a newer Hotline.".into());
    }
    if payload.expires_at <= super::now() {
        return Err("This pairing invitation has expired. Open a new one on the desk.".into());
    }
    if device_name.trim().is_empty() || device_name.len() > 80 {
        return Err("Choose a device name of 1–80 bytes.".into());
    }
    let desk = decode_key(&payload.desk_key)?;
    endpoint(&payload.url, "v2/pair")?;
    if URL_SAFE_NO_PAD
        .decode(&payload.secret)
        .map_or(true, |s| s.len() != 32)
    {
        return Err("Invalid pairing secret.".into());
    }
    Ok(desk)
}

/// Where an invitation's desk is tried, in order: its own address, its
/// public one, its relay.
fn addresses(payload: &PairingPayload) -> [Option<&str>; 3] {
    [
        Some(payload.url.as_str()),
        payload.public.as_deref(),
        payload.relay.as_deref(),
    ]
}

/// What a desktop claims `payload` with. A field beyond the secret and the
/// name goes only to a desk that will read it: `purpose` for a relay
/// invitation, `kind` for one that named its kind. A desk from before kinds
/// never issues one, and refuses a claim with a field it does not know.
pub(super) fn claim_body(payload: &PairingPayload, device_name: &str) -> String {
    let mut claim = json!({"secret":payload.secret,"name":device_name.trim()});
    if payload.role == crate::contract::DeviceRole::Relay {
        claim["purpose"] = json!("relay");
    }
    if payload.kind == Some(PairKind::Desktop) {
        claim["kind"] = json!("desktop");
    }
    claim.to_string()
}

/// A claim of `payload` with any `claim` body, under the static key
/// `private`, as a client of any version might send it: the desk's answer,
/// as it was sealed, and the code it shows.
#[cfg(test)]
pub(super) async fn claim_as(
    payload: &PairingPayload,
    private: &[u8; 32],
    claim: &Value,
) -> Result<(Vec<u8>, String), String> {
    let identity = Identity {
        private: *private,
        desk: decode_key(&payload.desk_key)?,
    };
    let (_, reply, hash) =
        handshake_first(addresses(payload), "v2/pair", &identity, &claim.to_string()).await?;
    Ok((reply, sealed::pair_code(&hash)))
}

/// What `desk`'s device door (`/v2`) answers `private` with: empty when it
/// seats it.
#[cfg(test)]
pub(super) async fn door_as(desk: &PairedDesk, private: &[u8; 32]) -> Result<Vec<u8>, String> {
    let identity = Identity {
        private: *private,
        desk: decode_key(&desk.desk_key)?,
    };
    let (_, reply, _) = handshake(&desk.url, "v2", &identity, "").await?;
    Ok(reply)
}

/// `desk`'s wire as its device door seats `private`: a phone's one key, on
/// a desk it never paired with.
#[cfg(test)]
pub(super) async fn open_as(
    desk: &PairedDesk,
    private: &[u8; 32],
) -> Result<Connection, OpenError> {
    let identity = Identity {
        private: *private,
        desk: decode_key(&desk.desk_key)?,
    };
    sealed_as(desk, &identity, "v2", "").await
}

fn storage(error: impl std::fmt::Display) -> String {
    format!("Could not access this device's secret store: {error}")
}
fn identity_slot(key: &str) -> String {
    format!("remote-client-{}", super::hash(key))
}
fn read_identity(bytes: &[u8], desk: &[u8; 32]) -> Result<Identity, String> {
    let identity: Identity = serde_json::from_slice(bytes)
        .map_err(|_| "The saved device identity is unreadable. Restore its secret store.")?;
    if &identity.desk != desk {
        return Err("The saved desk identity does not match. Pair again explicitly.".into());
    }
    Ok(identity)
}
fn decode_key(key: &str) -> Result<[u8; 32], String> {
    URL_SAFE_NO_PAD
        .decode(key)
        .ok()
        .and_then(|k| k.try_into().ok())
        .ok_or("Invalid desk identity key.".into())
}
/// What of `reach`, where the linked desk `desk_id` says it can be dialled
/// back, this desk may dial (security review R1): checked as it arrives and
/// again before each dial, so a record kept from before cannot pass it. None
/// when nothing is left. Hints, never identity: the dial is sealed to the
/// pinned key, and nothing it is answered goes back to the desk that named
/// the address. Each slot keeps the shape every desk address is held to
/// ([`endpoint`], at most 512 characters) and never names this desk's own
/// machine or no machine at all: loopback (kept only when this desk's own
/// listener is loopback, `loopback`, which only a test rig's is), link-local,
/// unspecified, multicast or broadcast, or `localhost` by name. Its relay is
/// that desk's own relay address; its own listener is a bare IP address,
/// as `near_endpoint` offers it. Nothing is resolved here or at the dial.
pub(crate) fn dial_back_at(reach: LinkReach, desk_id: &str, loopback: bool) -> Option<LinkReach> {
    held_to(reach, desk_id, loopback, true)
}

/// [`dial_back_at`], for where a desk invitation says the desk that made it
/// is, on the desk that claims it (task-606 review R2): the claim and every
/// dial of the link go only where this leaves. The invitation's own address
/// is held to the machine rule alone, not to a bare IP: the person pasted
/// it, and a served desk's is its public address, a host name that may
/// carry a path.
pub(crate) fn invitation_at(reach: LinkReach, desk_id: &str, loopback: bool) -> Option<LinkReach> {
    held_to(reach, desk_id, loopback, false)
}

/// The desk id a relay address names, `/relay/<desk id>`, if it is one.
pub(crate) fn relay_desk_id(raw: &str) -> Option<String> {
    Some(relay_endpoint(raw)?.rsplit('/').next()?.to_string())
}

fn held_to(reach: LinkReach, desk_id: &str, loopback: bool, bare: bool) -> Option<LinkReach> {
    let kept = |raw: Option<String>| -> Option<(String, url::Url)> {
        let raw = raw?;
        if raw.len() > 512 || endpoint(&raw, "v2/link").is_err() {
            return None;
        }
        let url = url::Url::parse(&raw).ok()?;
        let machine = match url.host()? {
            url::Host::Domain(name) => {
                let name = name.trim_end_matches('.').to_ascii_lowercase();
                !(name == "localhost" || name.ends_with(".localhost"))
            }
            url::Host::Ipv4(ip) => dialable(ip.into(), loopback),
            url::Host::Ipv6(ip) => dialable(ip.into(), loopback),
        };
        machine.then_some((raw, url))
    };
    let url = kept(reach.url).and_then(|(raw, url)| {
        let ip = matches!(url.host()?, url::Host::Ipv4(_) | url::Host::Ipv6(_))
            && matches!(url.path(), "" | "/");
        (ip || !bare).then_some(raw)
    });
    let relay = kept(reach.relay).and_then(|(raw, _)| {
        let relay = relay_endpoint(&raw)?;
        (relay.rsplit('/').next() == Some(desk_id)).then_some(relay)
    });
    let public = kept(reach.public).map(|(raw, _)| raw);
    Some(LinkReach { url, public, relay }).filter(LinkReach::any)
}

/// Whether an address is one machine another desk may be at: never no
/// machine (unspecified), many (multicast, broadcast), a link-local one, or
/// this desk's own (loopback, unless `loopback`). An IPv4 address written as
/// IPv6 is held to the IPv4 rules.
fn dialable(ip: std::net::IpAddr, loopback: bool) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_unspecified()
                || ip.is_link_local()
                || ip.is_multicast()
                || ip.is_broadcast()
                || (ip.is_loopback() && !loopback))
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => dialable(ip.into(), loopback),
            None => {
                !(ip.is_unspecified()
                    || ip.is_multicast()
                    || ip.segments()[0] & 0xffc0 == 0xfe80
                    || (ip.is_loopback() && !loopback))
            }
        },
    }
}

fn endpoint(base: &str, path: &str) -> Result<url::Url, String> {
    let mut url = url::Url::parse(base).map_err(|_| "Invalid desk URL.")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("A desk URL must use HTTPS without credentials, query or fragment.".into());
    }
    url.set_path(&format!("{}/{path}", url.path().trim_end_matches('/')));
    Ok(url)
}

/// The same shape accepted by the phone: HTTPS, an optional base path, and
/// `/relay/<deskId>`. Discovery comes from Noise, never from TLS or a redirect.
fn relay_endpoint(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.len() > 512 {
        return None;
    }
    endpoint(raw, "v2").ok()?;
    let url = url::Url::parse(raw).ok()?;
    let path = url.path().trim_end_matches('/');
    let parts: Vec<_> = path.strip_prefix('/')?.split('/').collect();
    let (id, base) = parts.split_last()?;
    let (relay, prefix) = base.split_last()?;
    if *relay != "relay"
        || id.is_empty()
        || id.len() > 64
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || !prefix.iter().all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
        })
    {
        return None;
    }
    Some(format!("{}{path}", url.origin().ascii_serialization()))
}

struct Hello {
    /// None means no valid discovery; Some(None) explicitly clears a relay.
    relay: Option<Option<String>>,
    /// The generation the desk said, if it said one.
    generation: Option<u64>,
}

fn hello_relay(text: &str, desk_id: &str) -> Option<Hello> {
    let hello: Value = serde_json::from_str(text).ok()?;
    if hello["type"] != "hello"
        || hello["protocolVersion"] != 2
        || hello["desktopId"] != desk_id
        || hello["mode"] != "team"
    {
        return None;
    }
    let relay = hello["endpoints"]
        .as_array()
        .filter(|endpoints| {
            endpoints.iter().all(|value| {
                value
                    .as_str()
                    .is_some_and(|url| url.len() <= 512 && endpoint(url.trim(), "v2").is_ok())
            })
        })
        .map(|endpoints| {
            endpoints
                .iter()
                .filter_map(Value::as_str)
                .find_map(relay_endpoint)
        });
    Some(Hello {
        relay,
        generation: super::floor::said(&hello),
    })
}

/// A WebSocket to `base`/`path` over TLS that accepts any certificate: the
/// trust comes from the pinned Noise handshake inside it. Relay capabilities
/// also travel only in an authenticated Noise claim.
pub(super) async fn dial(base: &str, path: &str) -> Result<Socket, String> {
    let url = endpoint(base, path)?;
    let host = url.host_str().ok_or("Invalid desk URL.")?;
    let stream = TcpStream::connect((
        host.trim_matches(['[', ']']),
        url.port_or_known_default().unwrap_or(443),
    ))
    .await
    .map_err(|_| "The desk is unreachable.")?;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|_| "TLS is unavailable.")?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(NoiseIdentity(provider)))
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.trim_matches(['[', ']']).to_owned())
        .map_err(|_| "Invalid desk hostname.")?;
    let stream = TlsConnector::from(Arc::new(config))
        .connect(name, stream)
        .await
        .map_err(|_| "Could not open TLS to the desk.")?;
    let mut target = url.clone();
    target.set_scheme("wss").map_err(|()| "Invalid desk URL.")?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(65535))
        .max_frame_size(Some(65535));
    let (socket, _) =
        tokio_tungstenite::client_async_with_config(target.as_str(), stream, Some(config))
            .await
            .map_err(|_| "The desk refused the connection.")?;
    Ok(socket)
}

/// The first of `addresses` that completes a handshake, in order; the last
/// failure when none does.
async fn handshake_first(
    addresses: [Option<&str>; 3],
    path: &str,
    identity: &Identity,
    payload: &str,
) -> Result<(Connection, Vec<u8>, Vec<u8>), String> {
    let mut failure = String::new();
    for base in addresses.into_iter().flatten() {
        match handshake(base, path, identity, payload).await {
            Ok(opened) => return Ok(opened),
            Err(error) => failure = error,
        }
    }
    Err(failure)
}

/// What [`claim_found`] says when no address of the found desk opened.
pub(super) const UNREACHABLE: &str = "The desk is unreachable.";
/// What it says when the found desk opened but never answered.
pub(super) const SILENT: &str = "The desk did not answer within ten seconds.";

/// A found desk's claim (discovery, D.3), under `private`, pinned to the
/// found desk's `key`, at its addresses `at` only: the first that opens a
/// socket gets the claim, and no other is tried after it, whatever happens
/// next. One claim per press. Answers the desk's sealed answer and the
/// address that took it.
pub(super) async fn claim_found(
    at: &[String],
    private: &[u8; 32],
    key: &[u8; 32],
    claim: &str,
) -> Result<(Vec<u8>, String), String> {
    let identity = Identity {
        private: *private,
        desk: *key,
    };
    for base in at {
        let Ok(Ok(socket)) =
            tokio::time::timeout(Duration::from_secs(10), dial(base, "v2/pair")).await
        else {
            continue;
        };
        let (_, reply, _) = tokio::time::timeout(
            Duration::from_secs(10),
            sealed_over(socket, &identity, claim),
        )
        .await
        .map_err(|_| SILENT.to_string())??;
        return Ok((reply, base.clone()));
    }
    Err(UNREACHABLE.into())
}

/// One sealed handshake: the channel, the desk's answer, and the
/// handshake's hash, the same on both ends once both messages have passed.
async fn handshake(
    base: &str,
    path: &str,
    identity: &Identity,
    payload: &str,
) -> Result<(Connection, Vec<u8>, Vec<u8>), String> {
    tokio::time::timeout(Duration::from_secs(10), async {
        let socket = dial(base, path).await?;
        sealed_over(socket, identity, payload).await
    })
    .await
    .map_err(|_| "The desk did not answer within ten seconds.".to_string())?
}

/// Both Noise messages over `socket`, under `identity`.
async fn sealed_over(
    mut socket: Socket,
    identity: &Identity,
    payload: &str,
) -> Result<(Connection, Vec<u8>, Vec<u8>), String> {
    {
        let mut noise = sealed::initiator(&identity.private, &identity.desk)?;
        // A refusal may carry this desk's removal from a Space, which is
        // larger than any other answer: one Noise message at most.
        let mut buffer = vec![0; 65535];
        let n = noise
            .write_message(payload.as_bytes(), &mut buffer)
            .map_err(|_| "Could not seal the handshake.")?;
        socket
            .send(Message::Binary(buffer[..n].to_vec().into()))
            .await
            .map_err(|_| "The desk disconnected.")?;
        let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
            return Err("The desk did not authenticate this device.".into());
        };
        let n = noise
            .read_message(&bytes, &mut buffer)
            .map_err(|_| "The desk identity did not match its pinned key.")?;
        let reply = buffer[..n].to_vec();
        let hash = noise.get_handshake_hash().to_vec();
        let transport = noise
            .into_transport_mode()
            .map_err(|_| "The sealed handshake did not finish.")?;
        Ok((Channel::new(socket, transport), reply, hash))
    }
}

// TLS still verifies possession of the certificate key. The pinned Noise key,
// checked before any application frame, supplies server authentication. This
// supports self-signed desks and TLS proxies without trusting their plaintext.
#[derive(Debug)]
struct NoiseIdentity(Arc<rustls::crypto::CryptoProvider>);
impl rustls::client::danger::ServerCertVerifier for NoiseIdentity {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        signature: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            signature,
            &self.0.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Connecting,
    Open,
    Unreachable,
    Revoked,
    /// The desk said, in its sealed hello, that it is under the version
    /// floor (task-606): it is kept, opened for nothing, and looked at
    /// again every few minutes, so it opens once it is updated.
    Outdated,
    /// A member desk refused this desk's member key without saying it was
    /// removed: it has not admitted this desk, or not heard that it was,
    /// yet. Not final: it is dialled again on a slow schedule, and opens
    /// once it has heard (`OpenError::NotAdmitted`).
    #[serde(rename = "notAdmitted")]
    NotAdmitted,
}

/// A stamp is assigned when the pinned hello is authenticated, before any
/// bounded incoming queue or local writer can delay its bridge's publication.
#[derive(Clone)]
pub(super) struct Discovery {
    pub(super) sequence: u64,
    pub(super) relay: Option<String>,
}

/// Bounded queues apply backpressure. Only subscriptions survive a reconnect,
/// and one asked for while the desk is away waits for it; commands interrupted
/// by a disconnect get an uncertain-outcome error.
pub struct Session {
    pub outgoing: tokio::sync::mpsc::Sender<String>,
    pub incoming: tokio::sync::mpsc::Receiver<String>,
    pub state: tokio::sync::watch::Receiver<State>,
    /// The desk's latest relay, learned only from a pinned, authenticated hello.
    pub relay: tokio::sync::watch::Receiver<Option<String>>,
    pub(super) discovery: tokio::sync::watch::Receiver<Option<Discovery>>,
    cancel: tokio_util::sync::CancellationToken,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
/// What a reconnected socket is told before the app speaks again: the seat's
/// `client.hello`, and only once the desk has answered it, the subscriptions.
/// False when the socket failed or the desk did not answer in time.
///
/// `awaited` is a hello the app sent while the desk was away and is still
/// waiting on: its answer is passed on, as the answer to that question, and
/// `awaited` is cleared then, so it is never answered twice whatever fails
/// after it.
pub(super) async fn replay<S, E>(
    socket: &mut S,
    hello: Option<&(i64, String)>,
    awaited: &mut bool,
    subscriptions: &std::collections::BTreeMap<i64, String>,
    incoming: &tokio::sync::mpsc::Sender<String>,
) -> bool
where
    S: futures_util::Stream<Item = Result<Message, E>> + futures_util::Sink<Message> + Unpin,
{
    if let Some((id, frame)) = hello {
        if socket.send(Message::text(frame)).await.is_err() {
            return false;
        }
        // The answer is the desk's, to a question the app asked long ago:
        // it settles the seat's modes and is not passed on, unless the app
        // asked it while the desk was away and waits on it still.
        let answered = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                if serde_json::from_str::<Value>(&text).is_ok_and(|v| v["id"].as_i64() == Some(*id))
                {
                    if !*awaited {
                        return true;
                    }
                    *awaited = false;
                    return incoming.send(text.to_string()).await.is_ok();
                }
                if incoming.send(text.to_string()).await.is_err() {
                    return false;
                }
            }
            false
        })
        .await;
        if answered != Ok(true) {
            return false;
        }
    }
    for frame in subscriptions.values() {
        if socket.send(Message::text(frame)).await.is_err() {
            return false;
        }
    }
    true
}
/// What the app is told of the commands it was waiting on when the desk
/// dropped: each failed, as it may or may not have run, except its hello.
/// A hello caught by the drop is held, as one sent while the desk was away
/// is, and answered when the desk returns: failed, the window redialled
/// from the start of its waits (security review L3). Answers the frames to
/// send and whether the hello now waits.
pub(super) fn settle_at_drop(
    pending: std::collections::BTreeSet<i64>,
    hello: Option<&(i64, String)>,
) -> (Vec<String>, bool) {
    let hello = hello.map(|(id, _)| *id);
    let waits = hello.is_some_and(|id| pending.contains(&id));
    let failed = pending
        .into_iter()
        .filter(|id| Some(*id) != hello)
        .map(|id| json!({"id":id,"ok":false,"error":"The desk disconnected. This action may have completed; check before trying again."}).to_string())
        .collect();
    (failed, waits)
}
impl Client {
    pub fn connect(&self, desk: &PairedDesk) -> Session {
        let (send, outgoing) = tokio::sync::mpsc::channel(64);
        let (incoming, receive) = tokio::sync::mpsc::channel(64);
        let (state, watch) = tokio::sync::watch::channel(State::Connecting);
        let (relay, endpoints) = tokio::sync::watch::channel(desk.relay.clone());
        let (discovery, discovered) = tokio::sync::watch::channel(None);
        let cancel = tokio_util::sync::CancellationToken::new();
        let client = self.clone();
        let desk = desk.clone();
        let stopped = cancel.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = stopped.cancelled() => {},
                () = client.reconnect(desk, outgoing, incoming, state, relay, discovery) => {},
            }
        });
        Session {
            outgoing: send,
            incoming: receive,
            state: watch,
            relay: endpoints,
            discovery: discovered,
            cancel,
        }
    }

    async fn reconnect(
        &self,
        mut desk: PairedDesk,
        mut outgoing: tokio::sync::mpsc::Receiver<String>,
        incoming: tokio::sync::mpsc::Sender<String>,
        state: tokio::sync::watch::Sender<State>,
        relay: tokio::sync::watch::Sender<Option<String>>,
        discovery: tokio::sync::watch::Sender<Option<Discovery>>,
    ) {
        let mut subscriptions = std::collections::BTreeMap::<i64, String>::new();
        // The last `client.hello` the app sent: it decides what shape the desk
        // streams in, so every new socket is told it before anything is replayed.
        let mut hello_frame: Option<(i64, String)> = None;
        // A hello the app sent while the desk was away. It is held, not
        // refused: a window told "unreachable" took it for a core too old to
        // talk to, closed the socket and opened another at once, and every
        // new socket was a new session dialling from the start of its
        // schedule, a few times a second for as long as the desk was gone.
        let mut awaited = false;
        let mut backoff = super::backoff::Backoff::default();
        // A member desk's refusals in a row, each waited out longer.
        let mut refusals = super::backoff::Refusals::default();
        loop {
            // Connecting is said for the first dial and after the desk
            // dropped; a desk already unreachable, or refusing this one for
            // now, stays so while it is dialled again, rather than
            // flickering with every try.
            state.send_if_modified(|now| {
                let moved = !matches!(
                    *now,
                    State::Unreachable | State::Connecting | State::NotAdmitted
                );
                if moved {
                    *now = State::Connecting;
                }
                moved
            });
            let opened = match self.open(&desk, None).await {
                Err(OpenError::Revoked) => {
                    state.send_replace(State::Revoked);
                    return;
                }
                other => other,
            };
            let not_admitted = matches!(opened, Err(OpenError::NotAdmitted));
            if !not_admitted {
                refusals = super::backoff::Refusals::default();
            }
            let mut outdated = false;
            if let Ok(mut socket) = opened {
                let hello = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
                let hello = match hello {
                    Ok(Some(Ok(Message::Text(text)))) => {
                        hello_relay(&text, &desk.desk_id).map(|hello| (text, hello))
                    }
                    _ => None,
                };
                // A desk under the version floor (task-606), as its sealed
                // hello says: not opened for the window, and kept.
                if let Some((_, said)) = &hello
                    && !super::floor::current(said.generation)
                {
                    outdated = true;
                    let _ = socket.close().await;
                    state.send_replace(State::Outdated);
                }
                if !outdated && let Some((text, hello)) = hello {
                    // This frame has passed the pinned Noise handshake and
                    // record authentication. Keep it for this session's next
                    // reconnect as well as for the shell's persistent registry.
                    if let Some(discovered) = hello.relay {
                        static SEQUENCE: std::sync::atomic::AtomicU64 =
                            std::sync::atomic::AtomicU64::new(1);
                        let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        desk.relay.clone_from(&discovered);
                        relay.send_if_modified(|known| {
                            if *known == discovered {
                                false
                            } else {
                                known.clone_from(&discovered);
                                true
                            }
                        });
                        discovery.send_replace(Some(Discovery {
                            sequence,
                            relay: discovered,
                        }));
                    }
                    state.send_replace(State::Open);
                    // A link to this desk waiting out its slow redial dials now.
                    super::backoff::reached(&desk.desk_id);
                    let stood_from = tokio::time::Instant::now();
                    if incoming.send(text.to_string()).await.is_err() {
                        return;
                    }
                    let replayed = replay(
                        &mut socket,
                        hello_frame.as_ref(),
                        &mut awaited,
                        &subscriptions,
                        &incoming,
                    )
                    .await;
                    let mut pending = std::collections::BTreeSet::new();
                    // The subscriptions the desk has opened on this socket.
                    // A refusal forgets a subscription only when its id is not
                    // among them: a second ask under an id the desk has open
                    // is refused as already open, and the first stays open
                    // and is asked for again on the next socket (task-581).
                    let mut opened = std::collections::BTreeSet::new();
                    loop {
                        if !replayed {
                            break;
                        }
                        tokio::select! {
                            frame = outgoing.recv() => {
                                let Some(frame) = frame else { return; };
                                if let Ok(value) = serde_json::from_str::<Value>(&frame) {
                                    if let Some(id) = value["id"].as_i64() {
                                        if value["cmd"] == "client.hello" { hello_frame = Some((id, frame.clone())); }
                                        if value.get("sub").is_some() { subscriptions.insert(id, frame.clone()); }
                                        if value.get("sub").is_none() { pending.insert(id); }
                                    }
                                    if let Some(id) = value["unsub"].as_i64() { subscriptions.remove(&id); opened.remove(&id); }
                                }
                                if socket.send(Message::text(frame)).await.is_err() { break; }
                            }
                            frame = socket.next() => {
                                let Some(Ok(Message::Text(text))) = frame else { break; };
                                if let Ok(value) = serde_json::from_str::<Value>(&text)
                                    && let Some(id) = value["id"].as_i64() {
                                        pending.remove(&id);
                                        if subscriptions.contains_key(&id) {
                                            if value["ok"] == true { opened.insert(id); }
                                            else if value["ok"] == false && !opened.contains(&id) { subscriptions.remove(&id); }
                                        }
                                    }
                                if incoming.send(text.to_string()).await.is_err() { return; }
                            }
                        }
                    }
                    let (failed, hello_waits) = settle_at_drop(pending, hello_frame.as_ref());
                    awaited |= hello_waits;
                    for frame in failed {
                        if incoming.send(frame).await.is_err() {
                            return;
                        }
                    }
                    // Only a connection that stood a while starts the schedule
                    // over: one that said hello and dropped keeps its place.
                    backoff.closed_after(stood_from.elapsed());
                }
            }
            if !outdated {
                let said = if not_admitted {
                    State::NotAdmitted
                } else {
                    State::Unreachable
                };
                state.send_if_modified(|now| {
                    let moved = *now != said;
                    *now = said;
                    moved
                });
            }
            // A desk under the floor is looked at again on the slow schedule
            // only: it is there, and dialling it fast would change nothing.
            // A member desk that has not heard of this desk's admission is
            // dialled on its own slower schedule.
            let wait = if outdated {
                super::backoff::Backoff::outdated()
            } else if not_admitted {
                refusals.refused()
            } else {
                backoff.failed()
            };
            let sleep = tokio::time::sleep(wait);
            tokio::pin!(sleep);
            loop {
                tokio::select! {
                    () = &mut sleep => break,
                    frame = outgoing.recv() => {
                        let Some(frame) = frame else { return; };
                        if let Ok(value) = serde_json::from_str::<Value>(&frame) {
                            if let Some(id) = value["unsub"].as_i64() { subscriptions.remove(&id); }
                            // A subscription waits for the desk, like those it
                            // already holds: it is asked for when the desk
                            // returns, and answered with its snapshot then. Only
                            // a command is told now that the desk is away.
                            let watch = value.get("sub").is_some();
                            if let Some(id) = value["id"].as_i64() {
                                if watch {
                                    subscriptions.insert(id, frame);
                                } else if value["cmd"] == "client.hello" {
                                    // Answered by the desk when it returns.
                                    hello_frame = Some((id, frame));
                                    awaited = true;
                                } else {
                                    let error = if outdated { super::floor::UPDATE_THAT_DESK } else if not_admitted { NOT_ADMITTED } else { "The desk is unreachable. Try again when it reconnects." };
                                    if incoming.send(json!({"id":id,"ok":false,"error":error}).to_string()).await.is_err() { return; }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
