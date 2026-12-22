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
    pub(super) space_phone: Option<Arc<SpacePhone>>,
    pub(super) id: String,
    secret: String,
    role: DeviceRole,
    /// What the person made it for; none from a caller from before kinds,
    /// which is a phone's as far as a claim is concerned.
    pub(super) kind: Option<PairKind>,
    pub(super) expires_at: i64,
    pub(super) result: Option<RemoteDevice>,
    /// What a claim of a desktop or desk invitation made, waiting on the
    /// person here. Its window is spent while it waits.
    pub(super) claim: Option<Pending>,
    /// The nonce a found claim's answer reveals (discovery, D.3): 32 fresh
    /// random bytes made with the window, unrelated to the secret, and
    /// committed to by the advertisement.
    pub(super) nb: [u8; 32],
    /// The window's advertisement on the network while it runs (D.1). It
    /// ends, with a goodbye, when it is dropped: by any claim, by the
    /// window being cancelled, replaced, expired or closed with Remote.
    pub(super) advert: Option<Box<dyn found::Advertising>>,
}
pub(super) struct Pending {
    name: String,
    kind: PairKind,
    /// Set once the claim's answer is sealed: the handshake's hash is whole
    /// only then.
    code: Option<String>,
    claimed_at: i64,
    made: Made,
    /// A claim from a desk that found the invitation on the network: what
    /// its code is made of, for the person to type.
    found: Option<FoundClaim>,
}
/// A found claim's half of its code (D.3): the claiming desk's key, as its
/// handshake proved it, this desk's, and both nonces.
struct FoundClaim {
    a: Vec<u8>,
    b: [u8; 32],
    na: [u8; 32],
    nb: [u8; 32],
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
    /// A pasted invitation's secret. A claim carries it or `found`, never
    /// both and never neither.
    #[serde(default)]
    secret: Option<String>,
    /// The claiming desk's nonce, base64url, from a desk that found this
    /// desk's invitation on the network (D.3).
    #[serde(default)]
    found: Option<String>,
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
    /// A desk invitation's claim: a link record and nothing else, and for a
    /// found claim what its answer adds (`found`: the nonce, this desk's
    /// public address and relay).
    Linked(Undo, Option<Value>),
    /// The claim does not match the window's kind or role, or names a desk
    /// this one cannot link with: nothing is stored, and the window stays
    /// open. The word is what this invitation is for, or `linked`.
    Refused(&'static str),
}

/// What returns a claim whose answer never reached the claimant: the window
/// it spent, the device added and the grant it replaced, or the link record
/// written, and the invitation's secret.
pub(super) struct Undo {
    pub(super) space_phone: Option<Arc<SpacePhone>>,
    window: String,
    device: Option<String>,
    replaced: Option<(Grant, bool)>,
    link: Option<String>,
    secret: String,
    /// A found claim: its answer may have revealed the nonce, so the window
    /// is closed, never opened again.
    found: bool,
    /// The key of the phone this claim made a member of the Space.
    member: Option<String>,
}

const DEVICES_MAX: usize = 16;

impl Saved {
    /// Inert bearer records stay revocable but do not block sealed pairing.
    pub(super) fn device_limit_reached(&self) -> bool {
        self.all_grants()
            .filter(|grant| grant.device.public_key.is_some())
            .count()
            + self.unconfirmed.len()
            >= DEVICES_MAX
    }
}

/// Only in memory, and only in the authenticated Noise answer. Invitations
/// never enter the root URL, pairing result, device list or persistent grant.
#[derive(serde::Serialize)]
pub(super) struct SpacePhone {
    pub(super) id: String,
    pub(super) members: Vec<crate::contract::SpacePhoneMember>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) root: bool,
}

/// The desk's private and public Noise keys.
type NoiseKeys = ([u8; 32], [u8; 32]);

/// The sealed identity's keys, or `None` before its first use.
fn stored_noise_keys(
    file: &crate::credentials::CredentialFile,
) -> Result<Option<NoiseKeys>, String> {
    let Some(bytes) = file.read().map_err(message)? else {
        return Ok(None);
    };
    let keys: Keys = serde_json::from_slice(&bytes).map_err(message)?;
    Ok(Some((keys.private, keys.public)))
}

impl Remote {
    /// Takes back what `claim_v2` made, because the Noise reply that
    /// confirms it could not be sent: the claimant does not know it is
    /// paired and will claim again with the same invitation.
    pub(super) fn unclaim_v2(self: &Arc<Self>, undo: Undo) {
        // The phone never heard it joined: its record is answered by a
        // removal, which the next scan's admission names.
        if let Some(key) = &undo.member
            && let Err(e) = self.remove_space_member(key, false)
        {
            eprintln!("[remote] could not take back an unanswered Space pairing: {e}");
        }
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
        // The nonce is revealed once (D.3): a window whose found claim's
        // answer was written never takes another claim.
        if undo.found {
            if s.sealed_pairing
                .as_ref()
                .is_some_and(|w| w.id == undo.window)
            {
                s.sealed_pairing = None;
            }
            drop(s);
            self.found.claim_ended(false, now());
            return;
        }
        if let Some(window) = s.sealed_pairing.as_mut().filter(|w| w.id == undo.window) {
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
            claim.code = Some(match &claim.found {
                // Never the handshake hash, which a machine answering the
                // claim itself could grind (D.3).
                Some(found) => found::code(&found.a, &found.b, &found.na, &found.nb),
                None => sealed::pair_code(hash),
            });
        }
    }

    pub(super) fn noise_keys(&self) -> Result<NoiseKeys, String> {
        // Read with nothing held: the credential store can be slow, and every
        // connection takes the state's lock.
        if let Some(keys) = stored_noise_keys(&self.noise_identity)? {
            return Ok(keys);
        }
        // Serialize first-use creation with grant changes. Never replace an
        // unreadable identity: that could make an existing pairing trust a new desk.
        let s = lock(&self.state);
        if let Some(keys) = stored_noise_keys(&self.noise_identity)? {
            return Ok(keys);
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

    /// The private key a handshake answers or dials with, read off the
    /// runtime's own threads: every connection the desk has shares those, and
    /// a slow credential store held them all up at each new one.
    pub(super) async fn noise_private(&self) -> Result<[u8; 32], String> {
        let file = self.noise_identity.clone();
        let stored = tokio::task::spawn_blocking(move || stored_noise_keys(&file))
            .await
            .map_err(message)??;
        // None yet: made now, as the first use of it.
        stored
            .map_or_else(|| self.noise_keys(), Ok)
            .map(|(private, _)| private)
    }

    /// This desk's public key, as its Space and its links name it.
    pub(super) fn noise_key(&self) -> Result<String, String> {
        if let Some(key) = self.noise_public.get() {
            return Ok(key.clone());
        }
        let key = URL_SAFE_NO_PAD.encode(self.noise_keys()?.1);
        Ok(self.noise_public.get_or_init(|| key).clone())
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
            return Ok(json!(self.close_pairing(&id)));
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
        self.open_pairing(role, kind, None)
    }

    /// Opens a Space phone pairing window on this desk. Member desks are
    /// reached through the signed member list rather than bundled peer URLs;
    /// `members` is accepted for wire compatibility with older windows and
    /// ignored.
    pub(crate) fn space_phone(
        &self,
        id: String,
        desk_id: &str,
        _members: Vec<crate::contract::SpacePhoneMember>,
    ) -> Result<SealedPairing, String> {
        let here = self.status_desktop_id();
        if desk_id != "local" && desk_id != here {
            return Err("The desk changed. Start pairing again.".into());
        }
        let scope = SpacePhone {
            id,
            members: Vec::new(),
            root: desk_id == "local",
        };
        self.open_pairing(
            DeviceRole::Owner,
            Some(PairKind::Phone),
            Some(Arc::new(scope)),
        )
    }

    fn open_pairing(
        &self,
        role: DeviceRole,
        kind: Option<PairKind>,
        space_phone: Option<Arc<SpacePhone>>,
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
        let (window, payload, url) = self.invitation(&s, public, role, kind, space_phone)?;
        // Only a phone's invitation is a QR, and only it is the short URL a
        // phone's camera reads: a desktop or desk invitation is its link alone.
        let qr_svg = if !url.is_empty() {
            let code = qrcode::QrCode::new(url.as_bytes()).map_err(message)?;
            code.render::<qrcode::render::svg::Color>()
                .min_dimensions(280, 280)
                .build()
        } else {
            String::new()
        };
        let pairing = SealedPairing {
            link: payload.link()?,
            expires_at: payload.expires_at,
            payload,
            id: window.id.clone(),
            url,
            qr_svg,
        };
        // A new manual invitation replaces the last, and a claim still
        // waiting on the person here goes with it, as a no.
        let membership = if let Some(scope) = &window.space_phone {
            Some(crate::spaces::hold_membership(
                &self.agents()?.log,
                &scope.id,
            )?)
        } else {
            None
        };
        let replaced = s.sealed_pairing.replace(window);
        drop(membership);
        drop(s);
        self.end_invitation(replaced);
        Ok(pairing)
    }

    /// Build the same short phone URL for a manual QR and a key-bound
    /// admission, without publishing either in the other's window.
    pub(super) fn invitation(
        &self,
        s: &Live,
        public: [u8; 32],
        role: DeviceRole,
        kind: Option<PairKind>,
        space_phone: Option<Arc<SpacePhone>>,
    ) -> Result<(Window, PairingPayload, String), String> {
        let endpoint = s.endpoints.first().ok_or("Enable remote access first.")?;
        let relay = s.relay.url.clone();
        // An invitation has one required address. In relay-only mode the
        // relay fills it too, so no direct endpoint leaves in either slot.
        let (endpoint, public_address) = if kind == Some(PairKind::Desk) && s.saved.links_relay_only
        {
            let at = relay
                .as_ref()
                .filter(|url| client::relay_desk_id(url).as_ref() == Some(&s.saved.desktop_id))
                .ok_or("Wait for the chosen relay to connect before inviting a desk.")?;
            (at, None)
        } else {
            // A served desk's only address is already its public one.
            (
                endpoint,
                self.public_endpoint_of(s)
                    .filter(|address| address != endpoint),
            )
        };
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
            generation: self.floored().then(|| self.generation()),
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
        let url = if matches!(kind, None | Some(PairKind::Phone)) {
            format!("hotline://pair?{query}")
        } else {
            String::new()
        };
        let mut nb = [0u8; 32];
        getrandom::fill(&mut nb).map_err(message)?;
        let window = Window {
            space_phone,
            id: Uuid::new_v4().to_string(),
            secret,
            role,
            kind,
            expires_at: payload.expires_at,
            result: None,
            claim: None,
            nb,
            advert: None,
        };
        Ok((window, payload, url))
    }

    pub(super) fn end_invitation(&self, replaced: Option<Window>) {
        if let Some(Window {
            claim: Some(claim), ..
        }) = replaced
        {
            self.refuse_pending(claim);
        }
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
            // A found claim's code is never said here: the person types the
            // one the other desk shows (D.4), so no window and no seat can
            // read it off this desk.
            return Ok(claim.code.as_ref().map(|code| PairingClaim {
                name: claim.name.clone(),
                kind: claim.kind,
                code: claim.found.is_none().then(|| code.clone()),
                found: claim.found.is_some(),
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
    /// the invitation is done. A found claim's yes needs `code`, the six
    /// digits the claiming desk shows, typed here (D.4): a wrong one deletes
    /// the claim, at the one try. Without one nothing is spent.
    pub fn confirm(
        self: &Arc<Self>,
        id: &str,
        yes: bool,
        code: Option<&str>,
    ) -> Result<(), String> {
        self.confirm_nearby(id, yes, code, false)
    }

    pub(crate) fn confirm_nearby(
        self: &Arc<Self>,
        id: &str,
        yes: bool,
        code: Option<&str>,
        join_space: bool,
    ) -> Result<(), String> {
        let claim = {
            let mut s = lock(&self.state);
            let Some(claim) = s
                .sealed_pairing
                .as_ref()
                .filter(|w| w.id == id)
                .and_then(|w| w.claim.as_ref())
                .filter(|claim| claim.code.is_some())
            else {
                return Err("Nothing to confirm.".into());
            };
            if yes && claim.found.is_some() && code.is_none() {
                return Err("Type the code that desk shows.".into());
            }
            s.sealed_pairing
                .take()
                .and_then(|w| w.claim)
                .expect("checked above, under this same lock")
        };
        if !yes {
            self.refuse_pending(claim);
            return Ok(());
        }
        if claim.found.is_some() {
            let typed: String = code
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let expected = claim.code.clone().unwrap_or_default();
            if !crate::wire::same_secret(&typed, &expected) {
                self.refuse_pending(claim);
                return Err(found::CODE_MISMATCH.into());
            }
            self.found.claim_ended(true, now());
        }
        self.accept_claim(claim.made, join_space && claim.found.is_some())
    }

    /// Deletes what a claim waiting on the person here made, as their no or
    /// for want of an answer; a found one counts towards invitations being
    /// paste only for a while.
    fn refuse_pending(&self, claim: Pending) {
        if claim.found.is_some() {
            self.found.claim_ended(false, now());
        }
        self.refuse_claim(claim.made);
    }

    fn accept_claim(self: &Arc<Self>, made: Made, join_space: bool) -> Result<(), String> {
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
                let mut accepted = false;
                linked::update_pinned(log, &desk_id, update.key.as_deref(), |record| {
                    // Recheck this pending admission under the writer lock. A
                    // later invitation from the same key needs its own approval.
                    if record.key != update.key
                        || record.unconfirmed.is_some() != fresh
                        || (fresh && record.unconfirmed != update.unconfirmed)
                    {
                        return false;
                    }
                    accepted = true;
                    if join_space
                        && fresh
                        && record.unconfirmed.is_some()
                        && let Some(linked::SpaceBinding::Invited { join_space, .. }) =
                            &mut record.space
                    {
                        *join_space = true;
                    }
                    record.name = update.name;
                    record.endpoints = update.endpoints;
                    record.unconfirmed = None;
                    true
                })?;
                if !accepted {
                    return Err("That claim ran out. Link again.".into());
                }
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
                remote.refresh_endpoints();
                remote.sweep_unconfirmed(now());
                remote.sweep_space_grants();
                if let Err(error) = remote.admit_waiting_phones() {
                    eprintln!("[space] a phone did not join: {error}");
                }
                // Retry shutdown after a runtime outage. A stopped handle
                // cannot be reused while waiting for the runtime.
                let _ = remote.stop_unwanted().await;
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
            self.refuse_pending(claim);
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
        self.close_pairing(id);
        Ok(())
    }

    /// Closing Settings can race the phone's scan between polls. Take the
    /// result and close under one lock so the owner knows whether to leave
    /// the member invitations for the phone. Ordinary cancels still return null.
    fn close_pairing(&self, id: &str) -> Option<RemoteDevice> {
        let window = {
            let mut s = lock(&self.state);
            if s.sealed_pairing.as_ref()?.id != id {
                return None;
            }
            s.sealed_pairing.take()?
        };
        if let Some(claim) = window.claim {
            self.refuse_pending(claim);
        }
        window.space_phone.and(window.result)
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

    /// A claim of the open window under the key `public` its handshake
    /// proved. `peer` is where a direct connection came from, as this
    /// desk's listener accepted it; none for one the relay carried.
    #[cfg(test)]
    pub(super) fn claim_v2(
        self: &Arc<Self>,
        public: &[u8],
        payload: &[u8],
        peer: Option<IpAddr>,
    ) -> Result<Claimed, String> {
        self.claim_from(public, payload, peer, None)
    }

    pub(super) fn claim_from(
        self: &Arc<Self>,
        public: &[u8],
        payload: &[u8],
        peer: Option<IpAddr>,
        visit: Option<&CancellationToken>,
    ) -> Result<Claimed, String> {
        let claim: Claim = serde_json::from_slice(payload).map_err(|_| "Invalid pairing claim.")?;
        if public.len() != 32
            || claim.name.trim().is_empty()
            || claim.name.len() > 80
            || claim.secret.is_some() == claim.found.is_some()
        {
            return Err("Invalid pairing claim.".into());
        }
        let na: Option<[u8; 32]> = match &claim.found {
            Some(nonce) => Some(
                URL_SAFE_NO_PAD
                    .decode(nonce)
                    .ok()
                    .and_then(|bytes| bytes.try_into().ok())
                    .ok_or("Invalid pairing claim.")?,
            ),
            None => None,
        };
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
        // A found claim's peer is held to this desk's one network, read
        // before the state is held too.
        let home = if na.is_some() {
            self.home_network()
        } else {
            Vec::new()
        };
        let mut s = lock(&self.state);
        Self::throttle(&mut s)?;
        let public_key = URL_SAFE_NO_PAD.encode(public);
        let window = s.sealed_pairing.as_ref().ok_or("Pairing is closed.")?;
        if s.endpoints.is_empty()
            || (window.kind == Some(PairKind::Desk) && !s.allows_link(visit))
            || window.expires_at <= now()
            || window.result.is_some()
            || window.claim.is_some()
            || claim
                .secret
                .as_ref()
                .is_some_and(|secret| !crate::wire::same_secret(&window.secret, secret))
        {
            return Err("Pairing is closed.".into());
        }
        let (role, kind) = (window.role, window.kind);
        // A found claim has no secret behind it (D.3): it is taken only by a
        // desk invitation advertised now, as a link claim, that arrived on
        // this desk's own listener from a private address on one of its
        // subnets. Never through the relay door, so knowing this desk's key
        // is not enough to claim from anywhere while a window is open. A
        // refused one is answered as a closed window is, with nothing: no
        // nonce, and no word that a window is open. It stays open.
        if na.is_some() {
            let here =
                peer.is_some_and(|peer| found::on_network(peer, &home, self.loopback_here()));
            if window.advert.is_none()
                || kind != Some(PairKind::Desk)
                || !link_claim
                || claim.kind.is_some()
                || !here
            {
                return Err("Pairing is closed.".into());
            }
        }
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
                return self.claim_link(s, public, &own_key, claim, na);
            }
        }
        // Recheck under the membership lock, after validating the claim and
        // before replacing any grant. A stale invitation grants nothing.
        let membership = if let Some(scope) = &window.space_phone {
            Some(crate::spaces::hold_membership(
                &self.agents()?.log,
                &scope.id,
            )?)
        } else {
            None
        };
        let window_id = window.id.clone();
        let space_phone_root = window
            .space_phone
            .as_ref()
            .filter(|scope| scope.root)
            .map(|scope| scope.id.clone());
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
        if old_id.is_none() && s.saved.device_limit_reached() {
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
            space_phone_root: space_phone_root.clone(),
            work_proof: None,
            member: None,
            joins_space: None,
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
            .filter(|w| w.id == window_id)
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
                found: None,
            });
        }
        let mut undo = Undo {
            space_phone: window.space_phone.clone(),
            window: window_id,
            device: Some(device.id.clone()),
            replaced,
            link: None,
            secret,
            found: false,
            member: None,
        };
        window.result = Some(device.clone());
        drop(membership);
        drop(s);
        // The Space's own QR, scanned at this desk: the phone joins the
        // Space, and every desk of it seats its key from then on.
        if space_phone_root.is_some() && role == DeviceRole::Owner {
            match self.admit_space_phone_member(&device) {
                Ok(admitted) => undo.member = admitted.then_some(public_key),
                Err(e) => eprintln!("[remote] this phone was paired with this desk only: {e}"),
            }
        }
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
        na: Option<[u8; 32]>,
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
        // Where it says it can be dialled keeps only what a dial back may go
        // to (review R2), as a roster's `reach` does: nothing else is stored.
        let endpoints = claim
            .endpoints
            .and_then(|said| client::dial_back_at(said, &desk_id, self.loopback_here()));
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
        if kept.is_some_and(|record| {
            record
                .space_error(crate::spaces::current(log).as_ref())
                .is_some()
        }) {
            return Ok(Claimed::Refused("linked"));
        }
        if kept.is_none() && records.len() >= LINKS_MAX {
            return Ok(Claimed::Refused("full"));
        }
        let update = Record {
            desk_id: desk_id.clone(),
            name: name.clone(),
            dials: false,
            key: Some(key),
            endpoints,
            teammates: Vec::new(),
            called: None,
            whole: false,
            space: Some(linked::SpaceBinding::invited(log)?),
            unconfirmed: Some(now()),
            admission: None,
            found: false,
            found_claim: None,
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
        // What a found claim's answer adds: the nonce, revealed in the
        // answer that spends the window, and where else this desk is.
        let answer = na.map(|_| {
            json!({
                "nonce": URL_SAFE_NO_PAD.encode(s.sealed_pairing.as_ref().map_or([0; 32], |w| w.nb)),
                "public": self.public_endpoint_of(&s),
                "relay": s.relay.url,
            })
        });
        let window = s
            .sealed_pairing
            .as_mut()
            .expect("the window was checked open above, under this same lock");
        let secret = std::mem::take(&mut window.secret);
        // Claimed by any claim, the advertisement ends.
        window.advert = None;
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
            found: na.map(|na| FoundClaim {
                a: public.to_vec(),
                b: *own_key,
                na,
                nb: window.nb,
            }),
        });
        Ok(Claimed::Linked(
            Undo {
                space_phone: None,
                window: window.id.clone(),
                device: None,
                replaced: None,
                link: fresh.then_some(desk_id),
                secret,
                found: na.is_some(),
                member: None,
            },
            answer,
        ))
    }

    /// The seat of the device or desk whose handshake proved `public`: its
    /// grant here, as before the member list, or with no grant its place in
    /// this desk's Space ([`Remote::member_seat`]).
    pub(super) fn authenticate_v2(self: &Arc<Self>, public: &[u8]) -> Option<Phone> {
        if public.len() != 32 {
            return None;
        }
        let public = URL_SAFE_NO_PAD.encode(public);
        let granted = {
            let s = lock(&self.state);
            if s.endpoints.is_empty() {
                return None;
            }
            match s
                .saved
                .all_grants()
                .find(|g| g.device.public_key.as_deref() == Some(&public))
            {
                Some(grant) => {
                    let cancel = s.devices.get(&grant.device.id)?.child_token();
                    Some((
                        grant.device.clone(),
                        grant.member.clone(),
                        grant.work_proof.clone(),
                        cancel,
                    ))
                }
                None => None,
            }
        };
        let Some((device, tied, proof, cancel)) = granted else {
            return self.member_seat(&public);
        };
        // A pairing a conversion tied to a member stands only while the
        // list names that member: its older key is no second way in.
        if let Some(ref member) = tied
            && self.member(member).is_none()
        {
            self.revoke_member_key(member);
            return None;
        }
        if cancel.is_cancelled() {
            return None;
        }
        let kind = if tied.is_none() {
            self.seated_kind(&device)
        } else {
            device.kind
        };
        // A converted pairing is not a direct Noise login as the member.
        let work_owner = match tied {
            Some(key) => {
                proof.filter(|p| p.key == key && self.work_binding(&key).as_ref() == Some(p))
            }
            None => self.work_binding(&public),
        };
        Some(Phone {
            work_owner,
            remote: self.clone(),
            id: device.id,
            role: device.role,
            kind,
            member: None,
            cancel,
        })
    }
}
