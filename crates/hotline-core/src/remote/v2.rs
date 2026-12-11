//! Pairing is an explicit, single-use capability, never an empty-room bootstrap.
//!
//! What an invitation is for (`PairKind`) is chosen where it is made and kept
//! on its window here; a claim's own word for it only catches an honest
//! mismatch. A desktop or desk invitation is approved twice on the desk that
//! made it: by making it, and by the person confirming who claimed it, with
//! the same six digits on both computers (`sealed::pair_code`). Until then
//! what the claim made opens nothing — a desktop's grant waits apart from
//! the grants, a link record is marked unconfirmed — and it is deleted if
//! nobody answers within five minutes.
use super::*;
use crate::contract::{LinkReach, PairKind, PairingClaim};
use crate::linked::{self, Record};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

/// How long the claim of a desktop or desk invitation waits for the person
/// here to say yes before what it made is deleted.
pub(super) const CONFIRM_WITHIN_MS: i64 = 5 * 60_000;
/// How long a link waits unconfirmed when no code for it can be shown here
/// any more: one this desk claimed, which its first dial confirms, or one
/// whose invitation's window is gone. A minute past the other desk's wait,
/// so a yes given at its last moment is still heard by a dial.
pub(super) const CLAIMED_LINK_WAITS_MS: i64 = CONFIRM_WITHIN_MS + 60_000;
/// The most desks one desk links with.
pub(super) const LINKS_MAX: usize = 16;
/// What a link claim is told when its desk id or its key is already another
/// link's here.
pub(super) const UNLINK_FIRST: &str = "Unlink that desk first.";

pub(super) struct Window {
    id: String,
    secret: String,
    role: DeviceRole,
    /// What the person made it for; none from a caller from before kinds,
    /// which is a phone's as far as a claim is concerned.
    kind: Option<PairKind>,
    pub(super) expires_at: i64,
    result: Option<RemoteDevice>,
    /// What a claim of a desktop or desk invitation made, waiting on the
    /// person here. Its window is spent while it waits.
    claim: Option<Pending>,
}
struct Pending {
    name: String,
    kind: PairKind,
    /// Set once the claim's answer is sealed: the handshake's hash is whole
    /// only then.
    code: Option<String>,
    claimed_at: i64,
    made: Made,
}
enum Made {
    /// A desktop's grant, in `Saved::unconfirmed`, and the grant of the
    /// same key it replaced, given back if the person says no.
    Grant {
        device: String,
        replaced: Option<(Grant, bool)>,
    },
    /// A link record for `desk_id`, and what it becomes on yes. `fresh`:
    /// it was written unconfirmed, with no addresses, so it dials nothing
    /// here until then. Otherwise the desk was linked here already under
    /// the same key, nothing is written before yes, and it keeps working.
    Link {
        desk_id: String,
        update: Record,
        fresh: bool,
    },
}
#[derive(Serialize, Deserialize)]
struct Keys {
    private: [u8; 32],
    public: [u8; 32],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Claim {
    secret: String,
    name: String,
    /// `"relay"` from a desktop pairing only to use this server's relay, or
    /// `"link"` from a desk claiming a desk invitation. A relay window
    /// admits only a relay claim, a desk window only a link claim.
    #[serde(default)]
    purpose: Option<String>,
    /// `"desktop"` from a desktop claiming a desktop invitation. A client
    /// sends it, and the link fields, only when the invitation named a
    /// kind: a desk from before kinds refuses a claim with any of them.
    #[serde(default)]
    kind: Option<String>,
    /// A link claim's own desk id.
    #[serde(default)]
    desk_id: Option<String>,
    /// Where the claiming desk can be dialled: hints, never identity.
    #[serde(default)]
    endpoints: Option<LinkReach>,
}
/// What a claim with the right secret comes to.
pub(super) enum Claimed {
    Granted(DeviceRole, Undo),
    /// A desk invitation's claim: a link record and nothing else.
    Linked(Undo),
    /// The claim does not match the window's kind or role, or names a desk
    /// this one cannot link with: nothing is stored, and the window stays
    /// open. The word is what this invitation is for, or `linked`.
    Refused(&'static str),
}

/// What returns a claim whose answer never reached the claimant: the window
/// it spent, the device added and the grant it replaced, or the link record
/// written, and the invitation's secret.
pub(super) struct Undo {
    window: String,
    device: Option<String>,
    replaced: Option<(Grant, bool)>,
    link: Option<String>,
    secret: String,
}

impl Remote {
    /// Takes back what `claim_v2` made, because the Noise reply that
    /// confirms it could not be sent: the claimant does not know it is
    /// paired and will claim again with the same invitation.
    pub(super) fn unclaim_v2(&self, undo: Undo) {
        let mut s = lock(&self.state);
        let mut saved = s.saved.clone();
        if let Some(device) = &undo.device {
            saved.grants.retain(|g| &g.device.id != device);
            saved.relay_grants.retain(|g| &g.device.id != device);
            saved.unconfirmed.retain(|(g, _)| &g.device.id != device);
        }
        if let Some((grant, relay)) = &undo.replaced {
            if *relay {
                saved.relay_grants.push(grant.clone());
            } else {
                saved.grants.push(grant.clone());
            }
        }
        // Authority closes first: the device's sockets end whether or not the file is written.
        if let Some(device) = &undo.device
            && let Some(cancel) = s.devices.remove(device)
        {
            cancel.cancel();
        }
        if let Some((grant, _)) = &undo.replaced {
            let cancel = s.cancel.child_token();
            s.devices.insert(grant.device.id.clone(), cancel);
        }
        if let Err(e) = self.save(&saved) {
            eprintln!("[remote] could not take back an unanswered pairing: {e}");
        }
        s.saved = saved;
        if let Some(desk_id) = &undo.link
            && let Ok(agents) = self.agents()
            && let Err(e) = linked::remove(&agents.log, desk_id)
        {
            eprintln!("[remote] could not take back an unanswered link: {e}");
        }
        if let Some(window) = s.sealed_pairing.as_mut()
            && window.id == undo.window
        {
            window.result = None;
            window.claim = None;
            window.secret = undo.secret;
        }
    }

    /// The claim `undo` stands for was answered under the handshake `hash`:
    /// the code both computers show from now on.
    pub(super) fn sealed_claim(&self, undo: &Undo, hash: &[u8]) {
        let mut s = lock(&self.state);
        if let Some(window) = s.sealed_pairing.as_mut()
            && window.id == undo.window
            && let Some(claim) = window.claim.as_mut()
        {
            claim.code = Some(sealed::pair_code(hash));
        }
    }

    pub(super) fn noise_keys(&self) -> Result<([u8; 32], [u8; 32]), String> {
        // Serialize first-use creation with grant changes. Never replace an
        // unreadable identity: that could make an existing pairing trust a new desk.
        let s = lock(&self.state);
        if let Some(bytes) = self.noise_identity.read().map_err(message)? {
            let keys: Keys = serde_json::from_slice(&bytes).map_err(message)?;
            return Ok((keys.private, keys.public));
        }
        // A desk this one linked with trusts the key too, and would refuse a
        // new one as the link ending.
        let linked = self
            .agents()
            .is_ok_and(|agents| !crate::linked::records(&agents.log).is_empty());
        if linked || s.saved.all_grants().any(|g| g.device.public_key.is_some()) {
            return Err(
                "The sealed identity is missing; restore its secret store before enabling Remote."
                    .into(),
            );
        }
        let (private, public) = sealed::keypair()?;
        self.noise_identity
            .write(&serde_json::to_vec(&Keys { private, public }).map_err(message)?)
            .map_err(message)?;
        Ok((private, public))
    }

    pub fn devices(&self) -> Vec<RemoteDevice> {
        lock(&self.state)
            .saved
            .all_grants()
            .map(|g| g.device.clone())
            .collect()
    }

    /// `remote.pairing`, from the wire or a relay-only server's door: start
    /// an invitation, or poll or cancel one by its id. With no role named it
    /// is for the role this server's capabilities make the usual one: owner
    /// where it runs agents, relay where it runs only a relay.
    pub fn pairing(
        &self,
        role: Option<DeviceRole>,
        kind: Option<PairKind>,
        id: Option<String>,
        cancel: bool,
    ) -> Result<Value, String> {
        let Some(id) = id else {
            if cancel {
                return Err("Name the pairing invitation to cancel.".into());
            }
            let usual = if self.agents.is_some() {
                DeviceRole::Owner
            } else {
                DeviceRole::Relay
            };
            return Ok(json!(self.pairing_as(role.unwrap_or(usual), kind)?));
        };
        if role.is_some() || kind.is_some() {
            return Err("A pairing role is chosen when the invitation is created.".into());
        }
        if cancel {
            self.cancel_pairing(&id)?;
            return Ok(Value::Null);
        }
        if self
            .pairing_kind(&id)?
            .is_some_and(|kind| kind != PairKind::Phone)
        {
            return Ok(json!(self.pairing_claim(&id)?));
        }
        Ok(json!(self.pairing_result(&id)?))
    }

    /// An invitation as before kinds: no kind in it, and a phone's to claim.
    pub fn pairing_v2(&self, role: DeviceRole) -> Result<SealedPairing, String> {
        self.pairing_as(role, None)
    }

    /// An invitation for `kind`: a phone (with no kind, as before kinds), a
    /// desktop, which operates this desk as an owner, or a desk to link
    /// with, which is given no device grant at all. Only a phone's has a QR.
    pub fn pairing_as(
        &self,
        role: DeviceRole,
        kind: Option<PairKind>,
    ) -> Result<SealedPairing, String> {
        match kind {
            Some(_) if role == DeviceRole::Relay => {
                return Err("A relay invitation has no kind.".into());
            }
            Some(PairKind::Desktop) if role != DeviceRole::Owner => {
                return Err("A desktop pairs as owner.".into());
            }
            Some(PairKind::Desk) if self.link_registry().is_err() => {
                return Err("This desk cannot link.".into());
            }
            _ => {}
        }
        // A desk invitation makes no grant, so its role is no device's.
        let role = if kind == Some(PairKind::Desk) {
            DeviceRole::Owner
        } else {
            role
        };
        // A desktop's own Remote never hosts a relay, so a relay grant there
        // could do nothing; nor could one on a server that does not relay.
        if role == DeviceRole::Relay && self.served.is_none() {
            return Err("Only a served desk carries a relay.".into());
        }
        if role == DeviceRole::Relay && !self.relays() {
            return Err("This server does not run a relay. Serve it with --capabilities agents,relay to pair one.".into());
        }
        // A relay-only server has no wire, so an owner or companion grant
        // there could do nothing but stand in, which a relay grant does.
        if role != DeviceRole::Relay && self.agents.is_none() {
            return Err("This server runs only a relay, so it pairs a desktop to relay through it and nothing else: phones pair with a server that runs agents.".into());
        }
        let (_, public) = self.noise_keys()?;
        let mut s = lock(&self.state);
        let endpoint = s.endpoints.first().ok_or("Enable remote access first.")?;
        let relay = s.relay.url.clone();
        // A served desk's only address is already its public one.
        let public_address = self
            .public_endpoint_of(&s)
            .filter(|address| address != endpoint);
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).map_err(message)?;
        let secret = URL_SAFE_NO_PAD.encode(secret);
        let payload = PairingPayload {
            version: 2,
            url: endpoint.clone(),
            desk_key: URL_SAFE_NO_PAD.encode(public),
            secret: secret.clone(),
            role,
            expires_at: now() + 120_000,
            name: desktop_name(),
            relay: relay.clone(),
            public: public_address.clone(),
            kind,
        };
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("v", "2")
            .append_pair("k", &URL_SAFE_NO_PAD.encode(public))
            .append_pair("u", endpoint)
            .append_pair("s", &secret)
            .append_pair(
                "r",
                match role {
                    DeviceRole::Owner => "owner",
                    DeviceRole::Companion => "companion",
                    DeviceRole::Relay => "relay",
                },
            )
            .append_pair("e", &payload.expires_at.to_string())
            .append_pair("n", &payload.name);
        if let Some(address) = &public_address {
            query.append_pair("x", address);
        }
        if let Some(relay) = &relay {
            query.append_pair("a", relay);
        }
        let query = query.finish();
        // Only a phone's invitation is a QR, and only it is the short URL a
        // phone's camera reads: a desktop or desk invitation is its link alone.
        let phone = matches!(kind, None | Some(PairKind::Phone));
        let (url, qr_svg) = if phone {
            let url = format!("hotline://pair?{query}");
            let code = qrcode::QrCode::new(url.as_bytes()).map_err(message)?;
            let svg = code
                .render::<qrcode::render::svg::Color>()
                .min_dimensions(280, 280)
                .build();
            (url, svg)
        } else {
            (String::new(), String::new())
        };
        let pairing = SealedPairing {
            link: payload.link()?,
            expires_at: payload.expires_at,
            payload,
            id: Uuid::new_v4().to_string(),
            url,
            qr_svg,
        };
        // A new invitation replaces the last, and a claim still waiting on
        // the person here goes with it, as a no.
        let replaced = s.sealed_pairing.replace(Window {
            id: pairing.id.clone(),
            secret,
            role,
            kind,
            expires_at: pairing.expires_at,
            result: None,
            claim: None,
        });
        drop(s);
        if let Some(Window {
            claim: Some(claim), ..
        }) = replaced
        {
            self.refuse_claim(claim.made);
        }
        Ok(pairing)
    }

    /// The kind the window `id` was made for, while it is open.
    fn pairing_kind(&self, id: &str) -> Result<Option<PairKind>, String> {
        lock(&self.state)
            .sealed_pairing
            .as_ref()
            .filter(|w| w.id == id)
            .map(|w| w.kind)
            .ok_or_else(|| "That pairing window is closed.".to_string())
    }

    /// Who claimed the desktop or desk invitation `id`, and the code, once
    /// its answer is sealed; none before.
    pub fn pairing_claim(&self, id: &str) -> Result<Option<PairingClaim>, String> {
        let s = lock(&self.state);
        let window = s
            .sealed_pairing
            .as_ref()
            .filter(|w| w.id == id)
            .ok_or("That pairing window is closed.")?;
        if let Some(claim) = &window.claim {
            return Ok(claim.code.as_ref().map(|code| PairingClaim {
                name: claim.name.clone(),
                kind: claim.kind,
                code: code.clone(),
            }));
        }
        if window.expires_at <= now() {
            return Err("That pairing window expired.".into());
        }
        Ok(None)
    }

    /// `remote.confirm`: the person's answer to who claimed the desktop or
    /// desk invitation `id`. Yes lets the grant or the link in; no deletes
    /// it, and gives back a grant of the same key it replaced. Either way
    /// the invitation is done.
    pub fn confirm(self: &Arc<Self>, id: &str, yes: bool) -> Result<(), String> {
        let claim = {
            let mut s = lock(&self.state);
            let sealed = s
                .sealed_pairing
                .as_ref()
                .filter(|w| w.id == id)
                .and_then(|w| w.claim.as_ref())
                .is_some_and(|claim| claim.code.is_some());
            if !sealed {
                return Err("Nothing to confirm.".into());
            }
            s.sealed_pairing
                .take()
                .and_then(|w| w.claim)
                .expect("checked above, under this same lock")
        };
        if yes {
            self.accept_claim(claim.made)
        } else {
            self.refuse_claim(claim.made);
            Ok(())
        }
    }

    fn accept_claim(self: &Arc<Self>, made: Made) -> Result<(), String> {
        match made {
            Made::Grant { device, .. } => {
                let mut s = lock(&self.state);
                let mut saved = s.saved.clone();
                let Some(at) = saved
                    .unconfirmed
                    .iter()
                    .position(|(g, _)| g.device.id == device)
                else {
                    return Err("That claim ran out. Pair again.".into());
                };
                let (grant, _) = saved.unconfirmed.remove(at);
                saved.grants.push(grant);
                self.save(&saved)?;
                s.saved = saved;
                let cancel = s.cancel.child_token();
                s.devices.insert(device, cancel);
                Ok(())
            }
            Made::Link {
                desk_id,
                update,
                fresh,
            } => {
                let log = &self.agents()?.log;
                let waiting = linked::record(log, &desk_id).is_some_and(|record| {
                    record.key == update.key && record.unconfirmed.is_some() == fresh
                });
                if !waiting {
                    return Err("That claim ran out. Link again.".into());
                }
                linked::update(log, &desk_id, |record| {
                    record.name = update.name;
                    record.endpoints = update.endpoints;
                    record.unconfirmed = None;
                    true
                })?;
                self.dial_link(desk_id);
                Ok(())
            }
        }
    }

    /// Deletes what an unconfirmed claim made, as the person's no or for
    /// want of an answer, and gives back what it replaced.
    fn refuse_claim(&self, made: Made) {
        match made {
            Made::Grant { device, replaced } => {
                let mut s = lock(&self.state);
                let mut saved = s.saved.clone();
                saved.unconfirmed.retain(|(g, _)| g.device.id != device);
                if let Some((grant, relay)) = &replaced
                    && !saved
                        .all_grants()
                        .any(|g| g.device.public_key == grant.device.public_key)
                {
                    if *relay {
                        saved.relay_grants.push(grant.clone());
                    } else {
                        saved.grants.push(grant.clone());
                    }
                    let cancel = s.cancel.child_token();
                    s.devices.insert(grant.device.id.clone(), cancel);
                }
                if let Err(e) = self.save(&saved) {
                    eprintln!("[remote] could not delete an unconfirmed pairing: {e}");
                }
                s.saved = saved;
            }
            Made::Link {
                desk_id,
                fresh: true,
                ..
            } => self.drop_unconfirmed_link(&desk_id),
            Made::Link { fresh: false, .. } => {}
        }
    }

    /// Removes the link with `desk_id` if it is still unconfirmed.
    pub(super) fn drop_unconfirmed_link(&self, desk_id: &str) {
        let Ok(agents) = self.agents() else {
            return;
        };
        if linked::record(&agents.log, desk_id).is_some_and(|record| record.unconfirmed.is_some()) {
            if let Err(e) = linked::remove(&agents.log, desk_id) {
                eprintln!("[remote] could not delete an unconfirmed link: {e}");
            }
            if let Ok(links) = self.link_registry() {
                links.forget(desk_id);
            }
        }
    }

    /// Deletes unanswered claims as their time runs out, for as long as
    /// this Remote lives.
    pub(super) fn keep_sweeping(self: &Arc<Self>) {
        let remote = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(15));
            loop {
                every.tick().await;
                let Some(remote) = remote.upgrade() else {
                    return;
                };
                remote.sweep_unconfirmed(now());
            }
        });
    }

    /// Deletes every claim nobody confirmed in time (`now`): the one the
    /// open window holds after [`CONFIRM_WITHIN_MS`], and any other
    /// unconfirmed grant or link — a window replaced, a desk restarted, a
    /// link this desk claimed whose dial was never let in — after
    /// [`CLAIMED_LINK_WAITS_MS`].
    pub fn sweep_unconfirmed(&self, now: i64) {
        let (lapsed, current) = {
            let mut s = lock(&self.state);
            let lapsed = s
                .sealed_pairing
                .as_ref()
                .and_then(|w| w.claim.as_ref())
                .is_some_and(|claim| claim.claimed_at + CONFIRM_WITHIN_MS <= now);
            let lapsed = if lapsed {
                s.sealed_pairing.take().and_then(|w| w.claim)
            } else {
                None
            };
            let current = s
                .sealed_pairing
                .as_ref()
                .and_then(|w| w.claim.as_ref())
                .map(|claim| match &claim.made {
                    Made::Grant { device, .. } => device.clone(),
                    Made::Link { desk_id, .. } => desk_id.clone(),
                });
            (lapsed, current)
        };
        if let Some(claim) = lapsed {
            self.refuse_claim(claim.made);
        }
        let stale = |at: i64| at + CLAIMED_LINK_WAITS_MS <= now;
        {
            let mut s = lock(&self.state);
            let mut saved = s.saved.clone();
            let before = saved.unconfirmed.len();
            saved
                .unconfirmed
                .retain(|(g, at)| Some(&g.device.id) == current.as_ref() || !stale(*at));
            if saved.unconfirmed.len() != before {
                if let Err(e) = self.save(&saved) {
                    eprintln!("[remote] could not delete an unconfirmed pairing: {e}");
                }
                s.saved = saved;
            }
        }
        if let Ok(agents) = self.agents() {
            for record in linked::records(&agents.log) {
                if record.unconfirmed.is_some_and(stale)
                    && Some(&record.desk_id) != current.as_ref()
                {
                    self.drop_unconfirmed_link(&record.desk_id);
                }
            }
        }
    }

    pub fn pairing_result(&self, id: &str) -> Result<Option<RemoteDevice>, String> {
        let s = lock(&self.state);
        let window = s
            .sealed_pairing
            .as_ref()
            .filter(|w| w.id == id)
            .ok_or("That pairing window is closed.")?;
        if let Some(device) = &window.result {
            return Ok(Some(device.clone()));
        }
        if window.expires_at <= now() {
            return Err("That pairing window expired.".into());
        }
        Ok(None)
    }

    /// Closes the window `id`. A claim on it still waiting on the person
    /// here is refused with it: nobody is left to show its code to.
    pub fn cancel_pairing(&self, id: &str) -> Result<(), String> {
        let claim = {
            let mut s = lock(&self.state);
            if s.sealed_pairing.as_ref().is_some_and(|w| w.id == id) {
                s.sealed_pairing.take().and_then(|w| w.claim)
            } else {
                None
            }
        };
        if let Some(claim) = claim {
            self.refuse_claim(claim.made);
        }
        Ok(())
    }

    pub(super) fn pairing_open(&self) -> bool {
        let s = lock(&self.state);
        !s.endpoints.is_empty()
            && s.sealed_pairing
                .as_ref()
                .is_some_and(|w| w.expires_at > now() && w.result.is_none() && w.claim.is_none())
    }

    /// Whether `public` holds a desktop grant that waits on the person's
    /// yes here: such a key is told so, and tries again.
    pub(super) fn unconfirmed_key(&self, public: &[u8]) -> bool {
        let public = URL_SAFE_NO_PAD.encode(public);
        lock(&self.state)
            .saved
            .unconfirmed
            .iter()
            .any(|(g, _)| g.device.public_key.as_deref() == Some(public.as_str()))
    }

    pub(super) fn claim_v2(&self, public: &[u8], payload: &[u8]) -> Result<Claimed, String> {
        let claim: Claim = serde_json::from_slice(payload).map_err(|_| "Invalid pairing claim.")?;
        if public.len() != 32 || claim.name.trim().is_empty() || claim.name.len() > 80 {
            return Err("Invalid pairing claim.".into());
        }
        let relay_claim = claim.purpose.as_deref() == Some("relay");
        let link_claim = claim.purpose.as_deref() == Some("link");
        if claim.purpose.is_some() && !relay_claim && !link_claim {
            return Err("Invalid pairing claim.".into());
        }
        // A link claim is checked against this desk's own key, read before
        // the state is held (`noise_keys` holds it too).
        let own_key = if link_claim {
            Some(self.noise_keys()?.1)
        } else {
            None
        };
        let mut s = lock(&self.state);
        Self::throttle(&mut s)?;
        let window = s.sealed_pairing.as_ref().ok_or("Pairing is closed.")?;
        if s.endpoints.is_empty()
            || window.expires_at <= now()
            || window.result.is_some()
            || window.claim.is_some()
            || !crate::wire::same_secret(&window.secret, &claim.secret)
        {
            return Err("Pairing is closed.".into());
        }
        let (role, kind) = (window.role, window.kind);
        // The throttle above has already counted this claim. A claim's own
        // word only catches an honest mismatch: what is saved is the
        // window's kind.
        let device_fields = claim.desk_id.is_some() || claim.endpoints.is_some();
        match (role, kind) {
            (DeviceRole::Relay, _) => {
                if !relay_claim || claim.kind.is_some() || device_fields {
                    return Ok(Claimed::Refused("relay"));
                }
            }
            (_, None | Some(PairKind::Phone)) => {
                if relay_claim && kind.is_none() {
                    return Ok(Claimed::Refused("device"));
                }
                if claim.purpose.is_some() || claim.kind.is_some() || device_fields {
                    return Ok(Claimed::Refused("phone"));
                }
            }
            (_, Some(PairKind::Desktop)) => {
                if claim.purpose.is_some()
                    || claim.kind.as_deref() != Some("desktop")
                    || device_fields
                {
                    return Ok(Claimed::Refused("desktop"));
                }
            }
            (_, Some(PairKind::Desk)) => {
                if !link_claim || claim.kind.is_some() {
                    return Ok(Claimed::Refused("link"));
                }
                let own_key = own_key.expect("read above for a link claim");
                return self.claim_link(s, public, &own_key, claim);
            }
        }
        let public_key = URL_SAFE_NO_PAD.encode(public);
        // Re-pairing the same key explicitly replaces its grant, in either
        // list, and revokes its old sockets. A name alone never identifies or
        // replaces a device. One still waiting on the person's yes goes too.
        let old_id = s
            .saved
            .all_grants()
            .find(|g| g.device.public_key.as_deref() == Some(&public_key))
            .map(|g| g.device.id.clone());
        let replaced = s
            .saved
            .grants
            .iter()
            .find(|g| Some(&g.device.id) == old_id.as_ref())
            .map(|g| (g.clone(), false))
            .or_else(|| {
                s.saved
                    .relay_grants
                    .iter()
                    .find(|g| Some(&g.device.id) == old_id.as_ref())
                    .map(|g| (g.clone(), true))
            });
        // Inert bearer records remain revocable but must not block their
        // phones from migrating to a sealed grant.
        let keyed_devices = s
            .saved
            .all_grants()
            .filter(|grant| grant.device.public_key.is_some())
            .count()
            + s.saved.unconfirmed.len();
        if old_id.is_none() && keyed_devices >= 16 {
            return Err("Device limit reached.".into());
        }
        let device = RemoteDevice {
            id: Uuid::new_v4().to_string(),
            name: claim.name.trim().into(),
            paired_at: now(),
            role,
            kind: kind.filter(|kind| *kind != PairKind::Desk),
            public_key: Some(public_key.clone()),
            current: None,
        };
        let mut saved = s.saved.clone();
        saved
            .grants
            .retain(|g| Some(&g.device.id) != old_id.as_ref());
        saved
            .relay_grants
            .retain(|g| Some(&g.device.id) != old_id.as_ref());
        saved
            .unconfirmed
            .retain(|(g, _)| g.device.public_key.as_deref() != Some(&public_key));
        let grant = Grant {
            device: device.clone(),
            push: None,
        };
        // A desktop's grant waits apart until the person here says yes.
        let desktop = kind == Some(PairKind::Desktop);
        if desktop {
            saved.unconfirmed.push((grant, now()));
        } else if role == DeviceRole::Relay {
            saved.relay_grants.push(grant);
        } else {
            saved.grants.push(grant);
        }
        self.save(&saved)?;
        s.saved = saved;
        if let Some(id) = old_id
            && let Some(cancel) = s.devices.remove(&id)
        {
            cancel.cancel();
        }
        if !desktop {
            let cancel = s.cancel.child_token();
            s.devices.insert(device.id.clone(), cancel);
        }
        // Persistence and consumption share this lock. A concurrent claimant
        // can never observe a successful grant without a consumed invitation.
        let window = s
            .sealed_pairing
            .as_mut()
            .expect("the window was checked open above, under this same lock");
        let secret = std::mem::take(&mut window.secret);
        if desktop {
            window.claim = Some(Pending {
                name: device.name.clone(),
                kind: PairKind::Desktop,
                code: None,
                claimed_at: now(),
                made: Made::Grant {
                    device: device.id.clone(),
                    replaced: replaced.clone(),
                },
            });
        }
        let undo = Undo {
            window: window.id.clone(),
            device: Some(device.id.clone()),
            replaced,
            link: None,
            secret,
        };
        window.result = Some(device);
        Ok(Claimed::Granted(role, undo))
    }

    /// A desk invitation's claim (A.4): checked before anything is stored,
    /// then a link record trusting `public` — the static key the handshake
    /// proved, never a field — marked unconfirmed until the person here
    /// says yes. No grant, no device, no seat.
    fn claim_link(
        &self,
        mut s: MutexGuard<'_, Live>,
        public: &[u8],
        own_key: &[u8; 32],
        claim: Claim,
    ) -> Result<Claimed, String> {
        let log = &self.agents()?.log;
        let desk_id = claim.desk_id.unwrap_or_default();
        let name = linked::plain(&claim.name, 80);
        if !linked::valid_desk_id(&desk_id)
            || desk_id == s.saved.desktop_id
            || public == own_key
            || name.is_empty()
        {
            return Err("Invalid pairing claim.".into());
        }
        let endpoints = claim.endpoints.unwrap_or_default();
        if !link_endpoints(&endpoints) {
            return Err("Invalid pairing claim.".into());
        }
        let key = URL_SAFE_NO_PAD.encode(public);
        let records = linked::records(log);
        // One desk id, one key (review R1): across this desk's links, and
        // the desks and relay servers this computer is paired with, so a
        // desk naming the id of one of those under its own key is refused.
        if records.iter().any(|record| {
            (record.desk_id == desk_id) != (record.key.as_deref() == Some(key.as_str()))
        }) || relay::paired_under_another_key(&self.root, &desk_id, &key)
        {
            return Ok(Claimed::Refused("linked"));
        }
        let kept = records.iter().find(|record| record.desk_id == desk_id);
        if kept.is_none() && records.len() >= LINKS_MAX {
            return Ok(Claimed::Refused("full"));
        }
        let update = Record {
            desk_id: desk_id.clone(),
            name: name.clone(),
            dials: false,
            key: Some(key),
            endpoints: endpoints.any().then_some(endpoints),
            teammates: Vec::new(),
            paused: false,
            called: None,
            whole: false,
            asked_at: None,
            declined_at: None,
            asking: false,
            unconfirmed: Some(now()),
            ask_open: false,
        };
        // The same desk under the same key claiming again: its record is
        // refreshed, never doubled. One already confirmed is changed only on
        // the person's yes, and keeps working meanwhile. A new one is kept
        // without the addresses it gave until then: it dials nothing here.
        let fresh = kept.is_none_or(|kept| kept.unconfirmed.is_some());
        if fresh {
            linked::save(
                log,
                &Record {
                    endpoints: None,
                    ..update.clone()
                },
            )?;
            if let Ok(links) = self.link_registry() {
                links.forget(&desk_id);
            }
        }
        let window = s
            .sealed_pairing
            .as_mut()
            .expect("the window was checked open above, under this same lock");
        let secret = std::mem::take(&mut window.secret);
        window.claim = Some(Pending {
            name,
            kind: PairKind::Desk,
            code: None,
            claimed_at: now(),
            made: Made::Link {
                desk_id: desk_id.clone(),
                update,
                fresh,
            },
        });
        Ok(Claimed::Linked(Undo {
            window: window.id.clone(),
            device: None,
            replaced: None,
            link: fresh.then_some(desk_id),
            secret,
        }))
    }

    pub(super) fn authenticate_v2(self: &Arc<Self>, public: &[u8]) -> Option<Phone> {
        let s = lock(&self.state);
        if s.endpoints.is_empty() || public.len() != 32 {
            return None;
        }
        let public = URL_SAFE_NO_PAD.encode(public);
        let grant = s
            .saved
            .all_grants()
            .find(|g| g.device.public_key.as_deref() == Some(&public))?;
        let cancel = s.devices.get(&grant.device.id)?.child_token();
        if cancel.is_cancelled() {
            return None;
        }
        Some(Phone {
            remote: self.clone(),
            id: grant.device.id.clone(),
            role: grant.device.role,
            kind: grant.device.kind,
            cancel,
        })
    }
}

/// Where a desk claiming a link says it can be dialled: at most its own
/// listener, its public address and its relay, each an HTTPS address with no
/// credentials, query or fragment, as a pairing link's are. Hints, never
/// identity: a dial is always the sealed handshake to the pinned key.
pub(super) fn link_endpoints(endpoints: &LinkReach) -> bool {
    [&endpoints.url, &endpoints.public, &endpoints.relay]
        .into_iter()
        .flatten()
        .all(|address| address.len() <= 512 && client::plausible_endpoint(address))
}
