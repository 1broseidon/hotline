//! A paired phone enters the real wire through a separate, opt-in TLS listener.
//! Its identity key uses the same OS credential store as provider credentials.
mod address;
mod admission;
mod attachments;
pub mod backoff;
pub mod bridge;
mod browser_screen;
pub mod certificate;
mod channel;
pub mod client;
mod coming;
mod coming_phones;
pub mod floor;
mod found;
#[cfg(test)]
pub(crate) use found::fake;
// The Space computer tests run on Unix only.
#[cfg(all(test, unix))]
use link::ScreenViewer;
mod link;
pub(crate) use link::{
    ComputeRoute, ConsentWindow, ProjectChannel, ScreenFrame, Wanted, guard_home_restore,
    is_shared_server_id, load_home_fence,
};
pub mod letsencrypt;
pub mod members;
mod network;
mod relay;
mod sealed;
mod served;
mod server;
mod space_members;
mod space_relay;
pub(crate) mod space_settings;
pub(crate) mod tags;
mod v2;
mod viewer_files;
pub use crate::contract::{
    PairKind, PairingClaim, PairingPayload, RemoteDevice, RemoteStatus, SealedPairing,
};
pub use served::ServeOptions;

use crate::contract::{DeviceRole, MobileAttachmentChunk, ThreadId, ThreadKind};
use crate::credentials::{CredentialFile, CredentialFiles, SecretStore, atomic_write};
use crate::wire::Agents;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs, io,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn secret() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}
fn hash(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}
/// A panic on one connection must not take every later one down with it, nor
/// unwind a destructor before it signals release. Recovering the guard is
/// sound only where the writers under it leave the value whole at every point
/// that can panic; each lock taken through here has been read for that.
fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}
/// Leaves `held` poisoned, as a panic while it was held would.
#[cfg(test)]
fn poison<T>(held: &Mutex<T>) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _held = held.lock();
        panic!("poisoned on purpose");
    }));
    assert!(held.is_poisoned());
}
/// The seat a device's role is given on the wire, if any. A relay grant has
/// none, so the wire cannot be asked to seat one.
pub(crate) fn seated(role: DeviceRole) -> Option<WireRole> {
    match role {
        DeviceRole::Owner => Some(WireRole::Owner),
        DeviceRole::Companion => Some(WireRole::Companion),
        DeviceRole::Relay => None,
    }
}
/// The roles the wire seats: a `DeviceRole` with the relay taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WireRole {
    Owner,
    Companion,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Grant {
    device: RemoteDevice,
    /// Where a notification for this phone goes, once it has said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    push: Option<PushTarget>,
    /// Only the desk whose Space QR the person scanned may offer later desks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    space_phone_root: Option<String>,
    /// The Noise key of the Space member whose window this grant is, by
    /// that member's own word once both were in the list (a link's prelude,
    /// or `spaces.tie`): the grant ends with that member's place in the
    /// Space, so a removed desk has no older key to come back in on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    member: Option<String>,
    /// Only the member's authenticated channel can bind an older window
    /// pairing for work. An older conversion tie alone is insufficient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    work_proof: Option<WorkOwner>,
    /// The Space the person said this pairing's phone comes into, until it
    /// is in (`coming_phones.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    joins_space: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct WorkOwner {
    key: String,
    root: String,
    target: String,
    local: String,
    admission: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PushTarget {
    token: String,
    platform: String,
}
/// The phones a notification goes to, read off the saved grants so the room
/// never has to hold the remote. None while Remote is off: turning it off
/// keeps the pairings for later, and must also stop the notifications.
pub struct PushTargets {
    pub desktop_id: String,
    pub tokens: Vec<String>,
}
pub fn push_targets(root: &Path) -> PushTargets {
    let saved: Saved = fs::read(root.join("remote.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    PushTargets {
        desktop_id: saved.desktop_id,
        tokens: saved
            .grants
            .iter()
            .filter(|grant| saved.enabled && grant.device.public_key.is_some())
            .filter_map(|grant| grant.push.as_ref())
            .chain(saved.member_push.values().filter(|_| saved.enabled))
            .map(|push| push.token.clone())
            .collect(),
    }
}
/// A pasted public address, as the origin phones dial: https, a host, no
/// path, credentials, query or fragment. Blank is none.
fn public_origin(text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let refused = || {
        "Use the https address of your tunnel or proxy, such as https://desk.example.com, with nothing after the name or port.".to_string()
    };
    let url = url::Url::parse(text).map_err(|_| refused())?;
    if url.scheme() != "https"
        || url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(refused());
    }
    Ok(Some(url.origin().ascii_serialization()))
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    desktop_id: String,
    host: String,
    #[serde(default)]
    port: u16,
    enabled: bool,
    grants: Vec<Grant>,
    /// Relay grants, kept out of `grants` because a reader from before the
    /// relay role fails the whole file on a role it does not know. Such a
    /// reader ignores this list, so it never authenticates a relay key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    relay_grants: Vec<Grant>,
    /// Desktop grants claimed and not yet confirmed here (`remote.confirm`),
    /// each with when it was claimed. Kept out of `grants` as relay grants
    /// are, so no reader, this one or an older one, authenticates their keys
    /// until the person says yes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unconfirmed: Vec<(Grant, i64)>,
    /// A new owner sync must never undo an explicit revoke, even after restart.
    /// A manual invitation can still pair the device again.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    space_phone_revoked: std::collections::BTreeSet<String>,
    /// Where a notification goes for a phone seated by the Space's member
    /// list with no grant of its own here, by its Noise key. An entry ends
    /// with the phone's place in the Space, and with this desk's.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    member_push: std::collections::BTreeMap<String, PushTarget>,
    /// The paired desk whose relay this one stands in on, when it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relay: Option<String>,
    /// Applies even with Remote off or the chosen relay gone.
    #[serde(default)]
    links_relay_only: bool,
    /// An https origin outside this computer that reaches its listener: a
    /// tunnel, a reverse proxy, a forwarded port. Optional and only advertised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    public_url: Option<String>,
}
impl Saved {
    /// Every grant, relay grants included. A key is in one list at most.
    fn all_grants(&self) -> impl Iterator<Item = &Grant> {
        self.grants.iter().chain(&self.relay_grants)
    }
}
#[derive(Serialize, Deserialize)]
struct Identity {
    #[serde(default)]
    hosts: Vec<String>,
    certificate: Vec<u8>,
    key: Vec<u8>,
}
/// Every write here cancels a token before it forgets one, and records a
/// grant in memory only after it is saved, so a write a panic interrupts
/// leaves authority closed rather than open. A poisoned `state` is recovered.
struct Live {
    saved: Saved,
    endpoints: Vec<String>,
    sealed_pairing: Option<v2::Window>,
    cancel: CancellationToken,
    devices: HashMap<String, CancellationToken>,
    error: Option<String>,
    attempts: u16,
    attempts_since: i64,
    relay: relay::Standing,
    /// A change in how links may travel ends only those channels and dials,
    /// never a phone, an owner or the links themselves.
    link_route: CancellationToken,
}
#[derive(Serialize, Deserialize)]
struct Receipt {
    digest: String,
    result: Option<Result<(), String>>,
}

pub struct Remote {
    root: PathBuf,
    access: Mutex<link::Access>,
    compute: link::Compute,
    /// MCP servers this desk shares with its Space, and those it has heard
    /// other desks share.
    shares: link::Shares,
    home: link::Handoff,
    identity: CredentialFile,
    noise_identity: CredentialFile,
    /// The public half of it, once it was read: asked for all over, and no
    /// secret, so it is not a trip to the credential store each time.
    noise_public: std::sync::OnceLock<String>,
    /// The Ed25519 key this desk signs Space member records with.
    sign_identity: CredentialFile,
    served: Option<ServeOptions>,
    bound: Option<network::Bound>,
    admission: Arc<admission::Admission>,
    relay: Arc<relay::Hub>,
    relayed: Arc<tokio::sync::Semaphore>,
    store: Arc<dyn SecretStore>,
    state: Mutex<Live>,
    server: AsyncMutex<Option<tokio::task::JoinHandle<()>>>,
    lifecycle: AsyncMutex<()>,
    /// Serialises receipt reads and attachment chunks; never held across a room call.
    prompts: AsyncMutex<()>,
    /// Operations a phone's prompt is working on now, by phone and operation,
    /// with the message's digest and where the call working on it answers,
    /// so a duplicate neither sends twice nor goes unanswered.
    sending: Mutex<HashMap<String, InFlight>>,
    /// Changes going now for phones, by phone and command digest, so a retry while one goes joins it.
    taken: Mutex<HashMap<String, tokio::sync::watch::Receiver<Option<Answer>>>>,
    /// The agent sign-ins each owner's phone started, by phone.
    signing_in: Mutex<HashMap<String, SigningIn>>,
    /// Bumped whenever Space membership or its signed snapshot changes.
    members_tx: tokio::sync::watch::Sender<u64>,
    /// The desk behind this Remote's wire, computer and link: absent on a
    /// server that runs only a relay (ADR 0006), whose room is never opened.
    agents: Option<Agents>,
    /// How many of the person's seats drive each teammate's browser through
    /// its live screen now (`browser_screen`).
    browser_drivers: Mutex<std::collections::HashMap<String, usize>>,
    /// Ends the tries at bringing in the computers chosen before the last
    /// choice (`coming.rs`).
    bringing: Mutex<CancellationToken>,
    /// The generation this desk says it is ([`floor::GENERATION`]). Only a
    /// test lowers it, to stand a desk from before 0.53 on the same wire.
    generation: std::sync::atomic::AtomicU32,
    /// Same-network discovery (task-606): the advertisement's and the look's
    /// network, the running look, and what found claims left behind.
    found: found::Found,
    /// Each dial of a linked desk's door, and each found under the version
    /// floor, in order, for the tests of how soon it dials again.
    #[cfg(test)]
    link_dials: Mutex<Vec<&'static str>>,
}
/// The sign-ins a client started, each agent's latest by backend id.
pub(crate) type SigningIn = Arc<Mutex<HashMap<String, String>>>;
/// What a phone's prompt answers: `{"state":"accepted"}`, `{"state":"unknown"}`
/// or why it was refused.
type Answer = Result<Value, String>;
/// An operation a call is sending now: the digest of its message, and where
/// that call's answer is published once it has one.
#[derive(Clone)]
struct InFlight {
    digest: String,
    answer: tokio::sync::watch::Receiver<Option<Answer>>,
}
/// How long a retry of an operation another call is still sending waits for
/// that call's answer: comfortably inside the twenty seconds a phone waits
/// for any answer, so the retry is answered before the phone gives up on it.
/// Tests wait less, so the one about the bound does not take twelve seconds.
const IN_FLIGHT_WAIT: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(2)
} else {
    std::time::Duration::from_secs(12)
};
/// What a retry is told when the call sending its operation is still going
/// at that bound. An error, not "unknown": the phone keeps an operation it
/// was refused while checking and checks again, but stops trying on
/// "unknown", which is kept for a desk that lost track of the operation.
pub(crate) const STILL_SENDING: &str = "Your desktop is still sending this message.";
/// What a retry is told when the change it repeats is still going at that bound.
pub(crate) const STILL_CHANGING: &str = "Your desktop is still making this change.";
/// How many changes one phone may have going at once, so a phone cannot pile up detached work.
pub(crate) const TAKEN_MAX: usize = 16;
/// What a change past that is told, refused before it starts.
pub(crate) const TOO_MANY_CHANGES: &str =
    "Your desktop is still making this phone's earlier changes. Try again in a moment.";
/// How long a change may outlive its wire before it is dropped; tests wait less, but longer than a retry waits.
pub(crate) const DETACHED_FOR: std::time::Duration = if cfg!(test) {
    std::time::Duration::from_secs(8)
} else {
    std::time::Duration::from_secs(600)
};
/// Marks an operation as being sent until the call sending it ends, however
/// it ends, and publishes its answer to any retry waiting on it. Ended with
/// no answer (the phone's wire closed before the line was handed over), a
/// waiting retry sends the operation itself.
struct Sending {
    remote: Arc<Remote>,
    key: String,
    answer: tokio::sync::watch::Sender<Option<Answer>>,
}
impl Sending {
    /// Records what became of the operation on its receipt and answers it,
    /// to this call and to any retry waiting on it.
    fn finish(
        self,
        dir: &Path,
        path: &Path,
        mut receipt: Receipt,
        result: Result<(), String>,
    ) -> Answer {
        receipt.result = Some(result.clone());
        let answer = match commit(dir, path, &receipt) {
            Ok(()) => result.map(|()| json!({"state":"accepted"})),
            // The command may already have reached the core. A refusal would
            // wrongly tell the composer it is safe to issue a new operation.
            Err(_) => Ok(json!({"state":"unknown"})),
        };
        self.answer.send_replace(Some(answer.clone()));
        answer
    }
}
/// Writes a phone's receipt for one operation.
fn commit(dir: &Path, path: &Path, receipt: &Receipt) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(message)?;
    atomic_write(path, &serde_json::to_vec(receipt).map_err(message)?).map_err(message)
}
impl Drop for Sending {
    fn drop(&mut self) {
        lock(&self.remote.sending).remove(&self.key);
    }
}
/// The answer of the call working on this operation, `still` past the wait, or `None` when it ended without one.
async fn joined(
    mut answer: tokio::sync::watch::Receiver<Option<Answer>>,
    still: &str,
) -> Option<Answer> {
    match tokio::time::timeout(IN_FLIGHT_WAIT, answer.wait_for(Option::is_some)).await {
        Ok(Ok(answer)) => answer.clone(),
        Ok(Err(_)) => None,
        Err(_) => Some(Err(still.into())),
    }
}
/// How long an unheard change's reply is kept for the phone's retry.
/// A change being made for a phone; dropped unfinished, a waiting retry makes it itself.
pub(crate) struct Change {
    remote: Arc<Remote>,
    key: String,
    answer: tokio::sync::watch::Sender<Option<Answer>>,
}
impl Change {
    /// Answers any waiting retry; finished, the same command again is a new change.
    pub(crate) fn finish(self, reply: Value) {
        let mut taken = lock(&self.remote.taken);
        taken.remove(&self.key);
        self.answer.send_replace(Some(Ok(reply)));
        drop(taken);
    }
}
impl Drop for Change {
    fn drop(&mut self) {
        if self.answer.borrow().is_none() {
            lock(&self.remote.taken).remove(&self.key);
        }
    }
}
/// Why a relay-only server answers nothing that needs the room.
pub const RELAY_ONLY: &str = "This server runs only a relay: it has no teammates, links or wire. Serve it with --capabilities agents,relay to use them.";
#[derive(Clone)]
pub(crate) struct Phone {
    /// The signed admission at authentication. Never upgrade an existing
    /// socket when the same public key is later admitted again.
    work_owner: Option<WorkOwner>,
    remote: Arc<Remote>,
    id: String,
    role: DeviceRole,
    /// The kind of invitation its grant was made from, never guessed.
    kind: Option<crate::contract::PairKind>,
    /// Its Noise key, when it holds no grant here and is seated by the
    /// Space's member list alone.
    member: Option<String>,
    pub cancel: CancellationToken,
}
impl Phone {
    /// What the person made this device's invitation for: none before kinds.
    pub(crate) fn kind(&self) -> Option<crate::contract::PairKind> {
        self.kind
    }
    pub(crate) fn call_owner(&self) -> String {
        self.id.clone()
    }
    pub(crate) fn pairing_cancel(&self) -> CancellationToken {
        lock(&self.remote.state)
            .devices
            .get(&self.id)
            .cloned()
            .unwrap_or_else(|| {
                let token = CancellationToken::new();
                token.cancel();
                token
            })
    }

    /// The agent sign-ins this phone started, whichever of its connections
    /// did: opening the sign-in page puts the app away and closes the one it
    /// began on.
    pub(crate) fn signing_in(&self) -> SigningIn {
        lock(&self.remote.signing_in)
            .entry(self.id.clone())
            .or_default()
            .clone()
    }

    pub(crate) fn endpoints(&self) -> Vec<String> {
        self.remote.status().endpoints
    }
    /// Which address among the endpoints is outside the networks this
    /// computer is on, so any seat can tell it from a VPN or LAN one.
    pub(crate) fn public_endpoint(&self) -> Option<String> {
        self.remote.public_endpoint()
    }
    /// A served desk is a headless server; anything else is a person's desktop.
    pub(crate) fn desk_kind(&self) -> &'static str {
        if self.remote.served.is_some() {
            "server"
        } else {
            "desktop"
        }
    }
    pub(crate) fn is_desk(&self, key: &str) -> bool {
        self.remote.noise_key().is_ok_and(|own| own == key)
    }
    /// What the server runs, for an owner's hello.
    pub(crate) fn serves(&self) -> Vec<&'static str> {
        self.remote.serves()
    }
    /// The generation this desk's hello says, if it says one: none from a
    /// desk under the floor, as from a desk before 0.53.
    pub(crate) fn generation(&self) -> Option<u32> {
        self.remote.floored().then(|| self.remote.generation())
    }
    /// The paired phones, this one marked.
    pub(crate) fn devices(&self) -> Vec<RemoteDevice> {
        let mut devices = self.remote.devices();
        for device in &mut devices {
            device.current = (device.id == self.id).then_some(true);
        }
        devices
    }
    /// The operation, who it is to, what is said and where: one message,
    /// accepted once however often the phone retries it. `about_item` is an
    /// inbox item the line follows up on, in the main conversation only.
    #[allow(
        clippy::too_many_arguments,
        reason = "each is one field of the phone's `mobile.prompt`, read as it came"
    )]
    pub(crate) async fn prompt(
        &self,
        operation: &str,
        persona: &str,
        text: &str,
        attachment_ids: &[String],
        reply_to: Option<&str>,
        thread: Option<&ThreadId>,
        about_item: Option<&str>,
    ) -> Result<Value, String> {
        // The main conversation, named or not, or one of the teammate's work threads.
        let side = match thread {
            None => None,
            Some(id) if id.kind == ThreadKind::Dm && id.key == persona => None,
            Some(id) if id.kind == ThreadKind::Side && !id.key.is_empty() => Some(id.key.as_str()),
            Some(_) => return Err("A phone speaks in the conversation or a work thread.".into()),
        };
        if about_item.is_some() && side.is_some() {
            return Err("A follow-up on an inbox message is said in the conversation.".into());
        }
        if Uuid::parse_str(operation).is_err()
            || (text.trim().is_empty() && attachment_ids.is_empty())
            || text.len() > 32_768
            || attachment_ids.len() > 4
            || reply_to.is_some_and(|id| id.is_empty() || id.len() > 128)
            || about_item.is_some_and(|id| id.is_empty() || id.len() > 128)
        {
            return Err("Supply a message and a valid operation id (maximum 32 KiB).".into());
        }
        let room = self.remote.agents()?.room.clone();
        let dir = self.remote.root.join("remote-receipts").join(&self.id);
        let path = dir.join(format!(
            "{}.json",
            Uuid::parse_str(operation).map_err(message)?
        ));
        // Keep text-only receipts compatible with phones already paired: a
        // field joins the digest only when the message carries it.
        let digest = hash(
            &match (attachment_ids.is_empty(), reply_to, side, about_item) {
                (_, answered, None, Some(about)) => {
                    json!([persona, text, attachment_ids, answered, null, about])
                }
                (true, None, None, None) => json!([persona, text]),
                (false, None, None, None) => json!([persona, text, attachment_ids]),
                (_, Some(answered), None, None) => {
                    json!([persona, text, attachment_ids, answered])
                }
                (_, answered, Some(side), _) => {
                    json!([persona, text, attachment_ids, answered, side])
                }
            }
            .to_string(),
        );
        let key = format!("{}/{operation}", self.id);
        // A retry of an operation another call is sending waits for that
        // call's answer and gives it, so a first try slower than the phone's
        // patience is not answered "unknown" to the phone's own retry. A
        // call that ends without handing the line over leaves the operation
        // to the next one round this loop.
        let (sending, attachments) = loop {
            let held = self.remote.prompts.lock().await;
            if self.cancel.is_cancelled() {
                return Err("This phone has been disconnected.".into());
            }
            let in_flight = lock(&self.remote.sending).get(&key).cloned();
            if in_flight
                .as_ref()
                .is_some_and(|in_flight| in_flight.digest != digest)
            {
                return Err("This operation id already belongs to another message.".into());
            }
            match fs::read(&path) {
                Ok(bytes) => {
                    let receipt: Receipt = serde_json::from_slice(&bytes).map_err(message)?;
                    if receipt.digest != digest {
                        return Err("This operation id already belongs to another message.".into());
                    }
                    match receipt.result {
                        Some(Ok(())) => return Ok(json!({"state":"accepted"})),
                        Some(Err(e)) => return Err(e),
                        // Handed over and never settled, by no call this desk
                        // is running: it restarted, or lost track, mid-send.
                        None if in_flight.is_none() => return Ok(json!({"state":"unknown"})),
                        None => {}
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err("Could not read message acceptance.".into()),
            }
            if let Some(in_flight) = in_flight {
                drop(held);
                match joined(in_flight.answer, STILL_SENDING).await {
                    Some(answer) => return answer,
                    None => continue,
                }
            }
            let attachments = attachments::resolve(&self.remote.root, &self.id, attachment_ids)?;
            let (answer, answered) = tokio::sync::watch::channel(None);
            lock(&self.remote.sending).insert(
                key.clone(),
                InFlight {
                    digest: digest.clone(),
                    answer: answered,
                },
            );
            break (
                Sending {
                    remote: self.remote.clone(),
                    key: key.clone(),
                    answer,
                },
                attachments,
            );
        };
        // The desktop opens a session when its conversation pane mounts. A
        // phone may be the first client to speak to a teammate after restart.
        // A receipt exists only from the moment the line is handed over, so a
        // drop before that leaves the operation unsent and retryable.
        let receipt = Receipt {
            digest,
            result: None,
        };
        if side.is_none() {
            if let Err(error) = room.start(persona).await {
                return sending.finish(&dir, &path, receipt, Err(error));
            }
            if self.cancel.is_cancelled() {
                return Err("This phone has been disconnected.".into());
            }
        }
        // From the receipt on, the send is the desk's to finish: it runs on
        // a task of its own, so the phone's wire closing (the app put away)
        // neither drops the line half-sent nor leaves its receipt unsettled,
        // and the phone's retry finds what became of it.
        let (persona, text, side) = (persona.to_owned(), text.to_owned(), side.map(str::to_owned));
        let (reply_to, about_item) = (reply_to.map(str::to_owned), about_item.map(str::to_owned));
        // The pairing, not the wire: a phone unpaired (or Remote turned off)
        // still leaves no work of its running.
        let paired = self.pairing_cancel();
        let send = async move {
            if let Err(error) = commit(&dir, &path, &receipt) {
                return sending.finish(&dir, &path, receipt, Err(error));
            }
            let said = async {
                match side {
                    // A work thread brings its own agent up; the main session is not started for it.
                    Some(side) => {
                        room.side_prompt(&side, &text, reply_to, Some(attachments))
                            .await
                    }
                    None => {
                        room.prompt_about(&persona, &text, reply_to, about_item, Some(attachments))
                            .await
                    }
                }
            };
            let sent = tokio::select! {
                biased;
                () = paired.cancelled() => Err("This phone is no longer paired.".to_string()),
                sent = said => sent,
            };
            sending.finish(&dir, &path, receipt, sent)
        };
        // The line is written as said from where it came, as it would be
        // were it sent here and not on a task of its own.
        let threads2 = crate::wire::commands::threads2();
        let send = crate::wire::commands::THREADS2.scope(threads2, send);
        let sent = match crate::wire::commands::prompt_client() {
            Some(client) => tokio::spawn(crate::wire::commands::PROMPT_CLIENT.scope(client, send)),
            None => tokio::spawn(send),
        };
        sent.await
            .unwrap_or_else(|_| Ok(json!({"state":"unknown"})))
    }

    /// Takes a change by its frame, which has no id of its own; `Err` is a waiting retry's answer, or a refusal.
    pub(crate) async fn take(&self, frame: &Value) -> Result<Change, Answer> {
        let params = frame.get("params").cloned().unwrap_or_else(|| json!({}));
        let key = format!(
            "{}/{}",
            self.id,
            hash(&json!([frame["cmd"], params]).to_string())
        );
        let mine = format!("{}/", self.id);
        loop {
            let going = {
                let mut taken = lock(&self.remote.taken);
                if let Some(going) = taken.get(&key) {
                    going.clone()
                } else {
                    if taken.keys().filter(|key| key.starts_with(&mine)).count() >= TAKEN_MAX {
                        return Err(Err(TOO_MANY_CHANGES.into()));
                    }
                    let (answer, answered) = tokio::sync::watch::channel(None);
                    taken.insert(key.clone(), answered);
                    return Ok(Change {
                        remote: self.remote.clone(),
                        key,
                        answer,
                    });
                }
            };
            if let Some(answer) = joined(going, STILL_CHANGING).await {
                return Err(answer);
            }
        }
    }

    /// Remembers where to notify this phone. An Expo push token, which is
    /// what the phone's push service issues on every platform it runs on.
    pub(crate) fn register_push(&self, token: String, platform: String) -> Result<Value, String> {
        let token = token.trim().to_string();
        let expo = (token.starts_with("ExponentPushToken[") || token.starts_with("ExpoPushToken["))
            && token.ends_with(']')
            && token.len() <= 200;
        if !expo || !matches!(platform.as_str(), "ios" | "android") {
            return Err("register a push token Expo issued, for ios or android.".into());
        }
        let mut s = lock(&self.remote.state);
        if self.cancel.is_cancelled() {
            return Err("This phone has been disconnected.".into());
        }
        let mut saved = s.saved.clone();
        let push = PushTarget { token, platform };
        if let Some(key) = &self.member {
            saved.member_push.insert(key.clone(), push);
        } else {
            let grant = saved
                .grants
                .iter_mut()
                .find(|g| g.device.id == self.id)
                .ok_or_else(|| "This phone is no longer paired.".to_string())?;
            grant.push = Some(push);
        }
        self.remote.save(&saved)?;
        s.saved = saved;
        Ok(Value::Null)
    }

    pub(crate) async fn upload(&self, upload: &MobileAttachmentChunk) -> Result<Value, String> {
        let _held = self.remote.prompts.lock().await;
        if self.cancel.is_cancelled() {
            return Err("This phone has been disconnected.".into());
        }
        attachments::upload(&self.remote.root, &self.id, upload)
    }
}

impl Remote {
    pub fn open_with_store(
        root: &Path,
        agents: Agents,
        store: Arc<dyn SecretStore>,
    ) -> io::Result<Arc<Self>> {
        Self::open_options(root, Some(agents), store, None, None)
    }
    /// A desktop's Remote that serves on `listener`, which the caller bound,
    /// and advertises only its address: a test's loopback socket, so the
    /// desk is reached without a network and no other test can take its port.
    pub fn open_on(
        listener: std::net::TcpListener,
        root: &Path,
        agents: Agents,
        store: Arc<dyn SecretStore>,
    ) -> io::Result<Arc<Self>> {
        let bound = network::Bound::new(listener)?;
        Self::open_options(root, Some(agents), store, None, Some(bound))
    }
    fn open_options(
        root: &Path,
        agents: Option<Agents>,
        store: Arc<dyn SecretStore>,
        served: Option<ServeOptions>,
        bound: Option<network::Bound>,
    ) -> io::Result<Arc<Self>> {
        fs::create_dir_all(root)?;
        let mut saved: Saved = match fs::read(root.join("remote.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Saved {
                desktop_id: Uuid::new_v4().to_string(),
                host: network::ALL.into(),
                ..Saved::default()
            },
            Err(e) => return Err(e),
        };
        // Older builds required a single address and defaulted to loopback.
        // A Remote setting must never restore that simulator-only choice.
        if saved.host.is_empty()
            || saved
                .host
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
        {
            saved.host = network::ALL.into();
        }
        if let Some(options) = &served {
            saved.host = options.listen.to_string();
            saved.port = options.listen.port();
            saved.enabled = false;
        }
        let files = CredentialFiles::new(root.to_path_buf(), store.clone());
        let identity = files.file(root.join("remote-identity.json"));
        let noise_identity = files.file(root.join("remote-noise-identity.json"));
        let sign_identity = files.file(root.join("remote-sign-identity.json"));
        let remote = Arc::new(Self {
            compute: link::Compute::default(),
            home: link::Handoff::default(),
            root: root.to_path_buf(),
            identity,
            noise_identity,
            noise_public: std::sync::OnceLock::new(),
            sign_identity,
            served,
            bound,
            admission: Arc::new(admission::Admission::default()),
            relay: Arc::default(),
            relayed: Arc::new(tokio::sync::Semaphore::new(relay::RELAYED_MAX)),
            store,
            state: Mutex::new(Live {
                saved,
                endpoints: Vec::new(),
                sealed_pairing: None,
                cancel: CancellationToken::new(),
                devices: HashMap::new(),
                error: None,
                attempts: 0,
                attempts_since: now(),
                relay: relay::Standing::default(),
                link_route: CancellationToken::new(),
            }),
            server: AsyncMutex::new(None),
            lifecycle: AsyncMutex::new(()),
            prompts: AsyncMutex::new(()),
            sending: Mutex::default(),
            signing_in: Mutex::default(),
            access: Mutex::default(),
            shares: link::Shares::default(),
            taken: Mutex::default(),
            members_tx: tokio::sync::watch::channel(0).0,
            browser_drivers: Mutex::default(),
            agents,
            generation: std::sync::atomic::AtomicU32::new(floor::GENERATION),
            found: found::Found::new(),
            bringing: Mutex::default(),
            #[cfg(test)]
            link_dials: Mutex::default(),
        });
        if let Some(session) = remote
            .agents
            .as_ref()
            .and_then(|a| a.parts.sessions.upgrade())
        {
            session.connect_controller(Arc::downgrade(&remote));
        }
        Ok(remote)
    }
    /// Event-driven counter bumped whenever Space membership or its signed
    /// snapshot changes (replaces polling).
    pub fn watch_members(&self) -> tokio::sync::watch::Receiver<u64> {
        self.members_tx.subscribe()
    }
    pub(super) fn bump_members_watch(&self) {
        self.members_tx.send_modify(|n| *n = n.wrapping_add(1));
    }
    /// The generation this desk says it is.
    pub(crate) fn generation(&self) -> u32 {
        self.generation.load(std::sync::atomic::Ordering::Relaxed)
    }
    /// Whether this desk keeps the version floor: every desk from 0.53 on.
    /// A test's stand-in for an older desk does not.
    fn floored(&self) -> bool {
        self.generation() >= floor::FLOOR
    }
    /// Makes this desk speak as one of `generation` on the wire, as far as
    /// the version floor reads it: under the floor it says no generation
    /// anywhere, its link door answers a dial as 0.52's did, and it neither
    /// checks nor refuses anyone's.
    #[cfg(test)]
    pub(crate) fn speak_as(&self, generation: u32) {
        self.generation
            .store(generation, std::sync::atomic::Ordering::Relaxed);
    }
    fn save(&self, saved: &Saved) -> Result<(), String> {
        atomic_write(
            &self.root.join("remote.json"),
            &serde_json::to_vec(saved).map_err(message)?,
        )
        .map_err(message)
    }
    /// Where this computer can be reached: its own interfaces, or only the
    /// address of the socket it was opened on.
    fn addresses(&self) -> Vec<String> {
        match &self.bound {
            Some(bound) => vec![bound.address.ip().to_string()],
            None => network::addresses(),
        }
    }
    /// Refreshes advertised listener endpoints when live interface addresses
    /// change (e.g. Wi-Fi or DHCP), keeping the configured port and bind mode.
    pub(super) fn refresh_endpoints(&self) {
        if self.served.is_some() || self.bound.is_some() {
            return;
        }
        let live = network::addresses();
        let mut s = lock(&self.state);
        if let Some(next) = refreshed_endpoints(&s.endpoints, &s.saved.host, s.saved.port, &live) {
            s.endpoints = next;
        }
    }
    /// The room behind the wire, or why there is none.
    fn agents(&self) -> Result<&Agents, String> {
        self.agents.as_ref().ok_or_else(|| RELAY_ONLY.to_string())
    }
    /// Whether this is a served desk that carries a relay. A desktop's own
    /// Remote never does.
    fn relays(&self) -> bool {
        self.served.as_ref().is_some_and(|options| options.relay)
    }
    /// What this server runs, as a device is told (ADR 0006 § Discovery).
    pub(crate) fn serves(&self) -> Vec<&'static str> {
        let mut serves = Vec::new();
        if self.agents.is_some() {
            serves.push("agents");
        }
        if self.relays() {
            serves.push("relay");
        }
        serves
    }

    /// The only phones that can answer a work card, for availability and
    /// for delivery. Ordinary notices retain their own registration rules.
    pub(in crate::remote) fn work_phones(&self) -> Vec<String> {
        let _updates = crate::members::hold_updates();
        let Some((_, members, _)) = self.membership() else {
            return Vec::new();
        };
        let s = lock(&self.state);
        if !s.saved.enabled {
            return Vec::new();
        }
        let eligible = |key: &str| {
            !s.saved.space_phone_revoked.contains(key)
                && members
                    .trusts(key)
                    .is_some_and(|m| m.kind == crate::contract::SpaceMemberKind::Phone)
        };
        let paired = s
            .saved
            .grants
            .iter()
            .filter(|g| {
                g.device.kind != Some(PairKind::Desktop)
                    && g.member.is_none()
                    && g.device.role == DeviceRole::Owner
                    && g.device.public_key.as_deref().is_some_and(eligible)
            })
            .filter_map(|g| g.push.as_ref());
        let admitted = s
            .saved
            .member_push
            .iter()
            .filter(|(key, _)| eligible(key))
            .map(|(_, p)| p);
        let mut tokens: Vec<_> = paired.chain(admitted).map(|p| p.token.clone()).collect();
        tokens.sort();
        tokens.dedup();
        tokens
    }

    pub(crate) fn status_desktop_id(&self) -> String {
        lock(&self.state).saved.desktop_id.clone()
    }
    pub fn status(&self) -> RemoteStatus {
        self.refresh_endpoints();
        let s = lock(&self.state);
        RemoteStatus {
            space_route: s.relay.revision.as_ref().map(|_| s.saved.links_relay_only),
            enabled: !s.endpoints.is_empty(),
            host: s.saved.host.clone(),
            endpoint: s.endpoints.first().cloned(),
            // A paired phone learns these from the hello and tries them all.
            // The public address comes after this computer's own, so the QR
            // keeps pairing on the network the phone is standing in.
            endpoints: s
                .endpoints
                .iter()
                .chain(
                    s.saved
                        .public_url
                        .iter()
                        .filter(|_| !s.endpoints.is_empty()),
                )
                .chain(&s.relay.url)
                .cloned()
                .collect(),
            addresses: self.addresses(),
            devices: s.saved.all_grants().map(|g| g.device.clone()).collect(),
            error: s.error.clone(),
            relay: self.relay_status(&s),
            public_url: s.saved.public_url.clone(),
        }
    }
    /// A served desk's only address is its public one; a desktop's is the
    /// person's own, advertised while Remote is on.
    fn public_endpoint(&self) -> Option<String> {
        self.public_endpoint_of(&lock(&self.state))
    }
    fn public_endpoint_of(&self, s: &Live) -> Option<String> {
        if s.endpoints.is_empty() {
            return None;
        }
        match &self.served {
            Some(options) => Some(options.public_url.clone()),
            None => s.saved.public_url.clone(),
        }
    }
    /// Keeps, replaces or clears (`None` or blank) the public address. It is
    /// only advertised, so nothing restarts and no phone is disconnected.
    pub fn set_public_url(self: &Arc<Self>, url: Option<&str>) -> Result<RemoteStatus, String> {
        if self.served.is_some() {
            return Err("A served desk's public URL is set when it starts.".into());
        }
        let url = public_origin(url.unwrap_or_default())?;
        let mut s = lock(&self.state);
        let mut saved = s.saved.clone();
        saved.public_url = url;
        self.save(&saved)?;
        s.saved = saved;
        drop(s);
        self.refresh_space_relay(false);
        Ok(self.status())
    }
    pub async fn restore(self: &Arc<Self>) {
        if let Err(error) = self.recover_home().await {
            eprintln!("[home] Home is still waiting for recovery. {error}");
        }
        // An interrupted start may have left an unowned computer on.
        // Recover its disk locally before accepting new capacity.
        if let Err(e) = self.stop_unwanted().await {
            eprintln!("A hosted computer still needs attention. {e}");
        }
        // A desk dials the links it made whether or not its own listener is
        // on: the other desk is the one being reached.
        self.restore_links();
        self.keep_bringing();
        self.keep_sweeping();
        self.keep_sharing_tools();
        if self.served.is_some() {
            self.restore_served().await;
            return;
        }
        let (enabled, host) = {
            let s = lock(&self.state);
            (s.saved.enabled, s.saved.host.clone())
        };
        if enabled && let Err(e) = self.configure(true, &host).await {
            eprintln!("[remote] did not start: {e}");
            lock(&self.state).error = Some(e);
        }
    }
    pub async fn configure(
        self: &Arc<Self>,
        enabled: bool,
        host: &str,
    ) -> Result<RemoteStatus, String> {
        if self.served.is_some() {
            return self.configure_served(enabled, host).await;
        }
        let result = self.configure_local(enabled, host).await;
        if let (true, Err(e)) = (enabled, &result) {
            // The saved intent stays on; the pane and the next boot see why it is not serving.
            lock(&self.state).error = Some(e.clone());
        }
        result
    }
    async fn configure_local(
        self: &Arc<Self>,
        enabled: bool,
        host: &str,
    ) -> Result<RemoteStatus, String> {
        let _held = self.lifecycle.lock().await;
        let addresses = self.addresses();
        if host != network::ALL && !host.parse::<IpAddr>().is_ok_and(network::reachable) {
            return Err(
                "Choose all host IPs or a network address. Loopback is not available for Remote."
                    .into(),
            );
        }
        if enabled && host != network::ALL && !addresses.iter().any(|a| a == host) {
            return Err("Choose an address on this computer.".into());
        }
        if enabled && addresses.is_empty() {
            return Err("Connect to a network before enabling Remote.".into());
        }
        let hosts = if host == network::ALL {
            addresses.clone()
        } else {
            vec![host.to_owned()]
        };
        {
            let mut s = lock(&self.state);
            let endpoints: Vec<_> = hosts
                .iter()
                .map(|host| network::endpoint(host, s.saved.port))
                .collect();
            if enabled
                && !s.endpoints.is_empty()
                && s.saved.host == host
                && s.endpoints == endpoints
            {
                drop(s);
                return Ok(self.status());
            }
            s.cancel.cancel();
            s.endpoints.clear();
            s.sealed_pairing = None;
            s.devices.clear();
            // Tearing down is not a choice to be off: only the caller's intent is saved,
            // so a start that fails below is tried again at the next boot.
            s.saved.enabled = enabled;
            s.saved.host = host.into();
            s.error = None;
            self.save(&s.saved)?;
        }
        let task = self.server.lock().await.take();
        if let Some(task) = task {
            let _ = task.await;
        }
        if !enabled {
            self.stand();
            return Ok(self.status());
        }
        let saved_port = lock(&self.state).saved.port;
        let listener = match &self.bound {
            Some(bound) => bound.listen().await,
            None => network::bind(host, saved_port, &addresses).await,
        }
        .map_err(message)?;
        let port = listener.local_addr().map_err(message)?.port();
        // The identity is a certificate this desk signed itself, so one it
        // cannot read any more — corrupt, gone from the OS store, or written
        // by an earlier edition into a store this build cannot name — is replaced
        // like a missing one. Sealed phones trust the independent Noise key.
        // A locked or unavailable store is reported instead of replaced.
        let identity = match self.identity.read() {
            Ok(Some(bytes)) => serde_json::from_slice::<Identity>(&bytes).ok(),
            Ok(None) => None,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::InvalidData | io::ErrorKind::NotFound
                ) =>
            {
                None
            }
            Err(error) => return Err(message(error)),
        };
        let identity = match identity {
            Some(identity) if hosts.iter().all(|host| identity.hosts.contains(host)) => identity,
            _ => {
                let key = rcgen::KeyPair::generate().map_err(message)?;
                let mut params =
                    rcgen::CertificateParams::new(addresses.clone()).map_err(message)?;
                params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
                params.key_usages = vec![rcgen::KeyUsagePurpose::DigitalSignature];
                let cert = params.self_signed(&key).map_err(message)?;
                let identity = Identity {
                    hosts: addresses,
                    certificate: cert.der().to_vec(),
                    key: key.serialize_der(),
                };
                self.identity
                    .write(&serde_json::to_vec(&identity).map_err(message)?)
                    .map_err(message)?;
                // TLS rotation changes no device authority.
                identity
            }
        };
        self.noise_keys()?;
        let tls = server::tls(&identity)?;
        let cancel = CancellationToken::new();
        {
            let mut s = lock(&self.state);
            let mut saved = s.saved.clone();
            saved.host = host.into();
            saved.enabled = true;
            saved.port = port;
            self.save(&saved)?;
            s.saved = saved;
            s.endpoints = hosts
                .iter()
                .map(|host| network::endpoint(host, port))
                .collect();
            s.cancel = cancel.clone();
            let keyed: Vec<_> = s
                .saved
                .all_grants()
                .filter(|grant| grant.device.public_key.is_some())
                .map(|grant| grant.device.id.clone())
                .collect();
            for id in keyed {
                s.devices.insert(id, cancel.child_token());
            }
        }
        let this = self.clone();
        // Held while it serves: a teammate's desk browser never opens it.
        let held = crate::listening::hold(port);
        *self.server.lock().await = Some(tokio::spawn(async move {
            let _held = held;
            server::run(this, listener, tls, None, cancel).await;
        }));
        self.stand();
        Ok(self.status())
    }
    pub fn revoke(&self, id: &str) -> Result<RemoteStatus, String> {
        let mut s = lock(&self.state);
        let mut saved = s.saved.clone();
        // The device's own key, and the Space member a conversion or a
        // link tied its grant to: revoking here refuses both at this desk,
        // whatever the Space's member list still says of them.
        let revoked = saved
            .all_grants()
            .find(|g| g.device.id == id)
            .map(|grant| (grant.device.public_key.clone(), grant.member.clone()));
        if let Some((device, member)) = revoked {
            for key in device.into_iter().chain(member) {
                if let Some(cancel) = s.devices.remove(&space_members::member_device(&key)) {
                    cancel.cancel();
                }
                saved.space_phone_revoked.insert(key);
            }
        }
        saved.grants.retain(|g| g.device.id != id);
        saved.relay_grants.retain(|g| g.device.id != id);
        // Close the live authority even if persistence fails. A failed revoke
        // must never leave a socket executing under the grant being removed.
        if let Some(cancel) = s.devices.remove(id) {
            cancel.cancel();
        }
        let result = self.save(&saved);
        s.saved = saved;
        if let Err(error) = result {
            s.cancel.cancel();
            s.endpoints.clear();
            s.error = Some(error.clone());
            return Err(error);
        }
        s.sealed_pairing = None;
        drop(s);
        Ok(self.status())
    }
    /// Every pairing request, on any path, spends from one budget.
    fn throttle(s: &mut Live) -> Result<(), &'static str> {
        if now() - s.attempts_since > 60_000 {
            s.attempts = 0;
            s.attempts_since = now();
        }
        s.attempts = s.attempts.saturating_add(1);
        if s.attempts > 30 {
            return Err("rate_limited");
        }
        Ok(())
    }
}

pub(super) fn refreshed_endpoints(
    current: &[String],
    host: &str,
    port: u16,
    live_addresses: &[String],
) -> Option<Vec<String>> {
    if current.is_empty() || host != network::ALL || live_addresses.is_empty() {
        return None;
    }
    let next: Vec<String> = live_addresses
        .iter()
        .map(|ip| network::endpoint(ip, port))
        .collect();
    (next != current).then_some(next)
}

/// What this desk calls itself to a phone: the machine's name, as the person
/// named it, with the local-network suffix taken off. Two desks paired to one
/// phone were both "Hotline desktop" before, which told the person nothing.
pub fn desktop_name() -> String {
    let host = gethostname::gethostname().to_string_lossy().into_owned();
    let name = host.trim_end_matches(".local").trim();
    if name.is_empty() {
        "Hotline desktop".to_string()
    } else {
        name.to_string()
    }
}

/// How a desktop app before 0.53 named itself where it paired: by its host
/// after these words, or, on a Mac and on Windows, by none.
const PAIRED_DESKTOP: &str = "Hotline on ";
const PAIRED_DESKTOP_UNNAMED: &str = "Hotline desktop";

/// Whether a pairing's name is one only those desktop apps gave. It chooses
/// how the pairing is shown and grants nothing.
fn named_as_old_desktop(name: &str) -> bool {
    name.starts_with(PAIRED_DESKTOP) || name == PAIRED_DESKTOP_UNNAMED
}

#[cfg(test)]
mod tests;

/// The durable barrier outlives a crash between journaled writes.
/// In doubt a desk waits for recovery rather than running a job twice.
pub(crate) fn home_pending(root: &Path) -> bool {
    root.join("home-move.pending").try_exists().unwrap_or(true)
}
