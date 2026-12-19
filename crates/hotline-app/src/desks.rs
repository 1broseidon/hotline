//! The desks the window shows (BRO-145): this computer's, and every remote
//! desk it is paired with, each as an endpoint the window dials the same
//! way — the local Door, or the loopback bridge to a remote desk. The
//! window reads the list as `window.__hotlineDesks` (see `ui/src/desks.ts`).
//!
//! Remote desks are the ones this computer has paired with (`desks.json` in
//! the room, the keys in the OS credential store via `remote::client`), each
//! reached through a loopback bridge the shell starts at launch.
//!
//! The desks of this computer's desk's Space are listed the same way
//! (0.53.0-beta.4), paired with or not: a member desk this window never
//! paired with is opened under this desk's own key, which that desk seats
//! as a member desktop. The list follows the Space's member list.
//!
//! A server paired only to use its relay (ADR 0006) is not a desk: its grant
//! opens no wire, so it has no bridge and is not listed. It is kept in
//! `relays.json` beside the registry, never in it, because an older window
//! would list anything in `desks.json` as a desk and dial its `/v2`. The
//! shell writes both files; the core reads them to stand in on a relay. For
//! development, `HOTLINE_EXTRA_DESKS` also adds desks by endpoint:
//! a JSON list of `{ "id", "name", "origin", "token" }`, for example a second
//! `hotline serve` on this machine, whose Door speaks the same wire contract
//! the bridge will.

use hotline_core::desk::Desk;
use hotline_core::remote::PairingPayload;
use hotline_core::remote::bridge::Bridge;
use hotline_core::remote::client::{Client, Paired, PairedDesk, PairedRelay, State};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

const REGISTRY: &str = "desks.json";
/// The id of this computer's own desk in the window's list (`LOCAL_DESK`
/// in `ui/src/desks.ts`). No remote desk is listed or reached under it.
const LOCAL: &str = "local";
const RELAYS: &str = "relays.json";
/// The event the window listens on for a new list (see `ui/src/desks.ts`).
const EVENT: &str = "hotline://desks";

/// The desks this window shows, and the bridges that reach the remote ones.
pub(crate) struct Host {
    registry: PathBuf,
    local: (String, String),
    paired: Mutex<Vec<PairedDesk>>,
    /// The desks of this desk's Space this computer is not paired with, as
    /// the member list last named them. Never saved: the list is the record.
    members: Mutex<Vec<PairedDesk>>,
    /// This computer's own desk, for its Space's member list and the key
    /// its window opens a member desk with.
    remote: OnceLock<Arc<hotline_core::remote::Remote>>,
    /// The member list as `follow_members` last saw it, by its digest.
    members_seen: Mutex<Option<String>>,
    relays: Mutex<Vec<PairedRelay>>,
    bridges: Mutex<HashMap<String, Live>>,
    /// Numbers each start of a desk's bridge, so a watcher or a retry left
    /// over from an earlier one never touches the one that replaced it.
    generations: AtomicU64,
    app: OnceLock<AppHandle>,
}

/// A paired desk's bridge, or why it has none yet, and the last state it
/// reported. A desk whose bridge would not start is still listed, as
/// unreachable with the reason, and retried; it never quietly disappears.
struct Live {
    bridge: Option<Bridge>,
    state: State,
    outdated: bool,
    error: Option<String>,
    generation: u64,
    /// Which row started it: only that row's list may keep, replace or
    /// remove it.
    row: Row,
    /// The key it dials the desk under: a row is published with this
    /// bridge's origin and token only while the row's key is this one.
    key: String,
}

/// How long launch waits on one desk's bridge before listing it unreachable.
const START_TIMEOUT: Duration = Duration::from_secs(5);

/// Why a remote desk is listed, which decides the key its bridge dials
/// with: a desk this computer paired with (`desks.json`) under that
/// pairing's key, as always; a desk listed only because the Space's member
/// list names it under this desk's member key, and never a pairing key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Paired,
    Member,
}

/// How long a bridge that would not start waits before the next try (jittered ±20%).
fn retry_after(tries: u32) -> Duration {
    hotline_core::remote::backoff::jittered_retry(
        tries,
        Duration::from_millis(250),
        Duration::from_secs(30),
    )
}

impl Host {
    /// The local desk's endpoint and whatever this computer has paired with.
    pub(crate) fn open(root: &Path, origin: String, token: String) -> Arc<Self> {
        let registry = root.join(REGISTRY);
        let relays: Vec<PairedRelay> = read_list(&root.join(RELAYS));
        let mut paired: Vec<PairedDesk> = read_list(&registry);
        // A server is a desk or a relay. Both files name it only when moving
        // it to a relay stopped between the two saves, and the relay is
        // saved first, so the relay is what it became.
        paired.retain(|desk| !relays.iter().any(|relay| relay.desk_id == desk.desk_id));
        paired.retain(|desk| desk.desk_id != LOCAL);
        Arc::new(Self {
            registry,
            local: (origin, token),
            paired: Mutex::new(paired),
            members: Mutex::new(Vec::new()),
            remote: OnceLock::new(),
            members_seen: Mutex::new(None),
            relays: Mutex::new(relays),
            bridges: Mutex::new(HashMap::new()),
            generations: AtomicU64::new(0),
            app: OnceLock::new(),
        })
    }

    /// The data directory the registry lives in.
    pub(crate) fn root(&self) -> &Path {
        self.registry.parent().unwrap_or(Path::new("."))
    }

    /// Whether `desk_id` is a desk this computer paired with, kept in the
    /// registry: never this computer's own desk, nor an extra one named for
    /// development.
    pub(crate) fn pairs_with(&self, desk_id: &str) -> bool {
        self.paired
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|desk| desk.desk_id == desk_id)
    }

    /// Starts a bridge for every paired desk, all at once, so one slow desk
    /// never holds up the rest or the window that waits on the list. A
    /// bridge is a local listener; it dials the server only once the window
    /// connects to it. One that will not start, or not within
    /// `START_TIMEOUT`, is listed as unreachable and keeps being retried.
    pub(crate) async fn start_all(self: &Arc<Self>) {
        self.start_each(START_TIMEOUT, |desk| self.bridge(desk, Row::Paired))
            .await;
        self.follow_members().await;
    }

    /// Gives the list this computer's own desk, whose Space's member desks
    /// it shows from then on. Before `start_all`.
    pub(crate) fn attach_remote(&self, remote: Arc<hotline_core::remote::Remote>) {
        let _ = self.remote.set(remote);
    }

    /// A bridge to `desk` for the window: a paired desk under this
    /// computer's pairing with it, and a member desk under this desk's
    /// member key only, whatever pairing key is saved for it.
    async fn bridge(&self, desk: PairedDesk, row: Row) -> Result<Bridge, String> {
        match (self.remote.get(), row) {
            (Some(remote), Row::Paired) => Bridge::with_client(&desk, remote.window_client()).await,
            (Some(remote), Row::Member) => {
                Bridge::with_client(&desk, remote.window_client().member_row()).await
            }
            (None, Row::Paired) => Bridge::start(&desk).await,
            (None, Row::Member) => Err("This desk is not in a Space.".into()),
        }
    }

    /// Brings the listed member desks in line with the Space's member list:
    /// a desk that joined gets a bridge, one that left or was removed loses
    /// it, and one this computer is paired with stays the pairing's row.
    /// When the list changed, a member desk whose bridge gave up as revoked
    /// gets a new one: what refused this desk may admit it now.
    async fn follow_members(self: &Arc<Self>) {
        let Some(remote) = self.remote.get() else {
            return;
        };
        let moved = self.list_moved(remote.members_digest());
        self.retire_removed(&remote.removed_member_keys());
        let (gone, new) = self.reconcile(remote.member_desks());
        for desk in &new {
            self.start(desk, Row::Member).await;
        }
        let revoked = if moved {
            self.revoked_members()
        } else {
            Vec::new()
        };
        for desk in &revoked {
            self.start(desk, Row::Member).await;
        }
        if !gone.is_empty() || !new.is_empty() || !revoked.is_empty() {
            self.emit();
        }
    }

    /// Takes the member list's desks as the member rows, under the bridge
    /// lock and both lists together, as `place` and a claim take them: a
    /// desk this computer is paired with stays the pairing's row, and only a
    /// member row's bridge is removed with it. A desk id is a label its
    /// signer chose, and the bridges, the list and a command all go by id:
    /// member desks that share one are left out, neither listed nor
    /// started, until one is left with it. Answers the ids of the rows that
    /// went and the desks whose rows are new or changed.
    fn reconcile(&self, listed: Vec<PairedDesk>) -> (Vec<String>, Vec<PairedDesk>) {
        let same = |a: &PairedDesk, b: &PairedDesk| {
            (
                &a.desk_id,
                &a.desk_key,
                &a.url,
                &a.public,
                &a.relay,
                &a.name,
            ) == (
                &b.desk_id,
                &b.desk_key,
                &b.url,
                &b.public,
                &b.relay,
                &b.name,
            )
        };
        let mut bridges = self.lock_bridges();
        let mut members = self.members.lock().unwrap_or_else(PoisonError::into_inner);
        // Ids two listed members share are ambiguous and left out until resolved.
        let ids: Vec<String> = listed.iter().map(|desk| desk.desk_id.clone()).collect();
        let shared = |desk: &PairedDesk| ids.iter().filter(|id| **id == desk.desk_id).count() > 1;
        // Space members come from ONE canonical Space list dialed with this
        // desk's own Noise key (even if a legacy `desks.json` entry exists).
        let now: Vec<PairedDesk> = listed
            .into_iter()
            .filter(|desk| !shared(desk))
            .filter(|desk| desk.desk_id != LOCAL)
            .collect();
        let gone: Vec<String> = members
            .iter()
            .filter(|was| !now.iter().any(|desk| same(desk, was)))
            .map(|was| was.desk_id.clone())
            .collect();
        let new = now
            .iter()
            .filter(|desk| !members.iter().any(|was| same(desk, was)))
            .cloned()
            .collect();
        for id in &gone {
            if bridges.get(id).is_some_and(|live| live.row == Row::Member) {
                bridges.remove(id);
            }
        }
        // Any legacy `Row::Paired` bridge superseded by the canonical Space list
        // is retired so the desk connects via `Row::Member`.
        for desk in &now {
            if bridges
                .get(&desk.desk_id)
                .is_some_and(|live| live.row == Row::Paired)
            {
                bridges.remove(&desk.desk_id);
            }
        }
        *members = now;
        (gone, new)
    }

    /// Whether the member list's digest is not the one seen last time.
    fn list_moved(&self, digest: Option<String>) -> bool {
        let mut seen = self
            .members_seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if *seen == digest {
            return false;
        }
        *seen = digest;
        true
    }

    /// The member desks whose bridge last said revoked.
    fn revoked_members(&self) -> Vec<PairedDesk> {
        let bridges = self.lock_bridges();
        self.members
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|desk| {
                bridges
                    .get(&desk.desk_id)
                    .is_some_and(|live| live.row == Row::Member && live.state == State::Revoked)
            })
            .cloned()
            .collect()
    }

    /// Forgets this computer's pairing with every desk whose key the Space's
    /// member list holds removed: the desk was taken out of the Space, and
    /// the window no longer lists or opens it. Pairing with it again is the
    /// person's own step, as adding it back to the Space is.
    fn retire_removed(&self, removed: &[String]) {
        let retired: Vec<_> = self
            .paired
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|desk| removed.contains(&desk.desk_key))
            .map(|desk| (desk.desk_id.clone(), desk.desk_key.clone()))
            .collect();
        for (desk_id, key) in retired {
            if let Err(error) = self.forget_paired(&desk_id, &key) {
                eprintln!(
                    "[desks] {desk_id} was removed from the Space and is still listed: {error}"
                );
            }
        }
    }

    /// Follows Space member updates via event-driven `watch` push (no polling).
    pub(crate) fn keep_following_members(self: &Arc<Self>) {
        let Some(mut watch) = self.remote.get().map(|remote| remote.watch_members()) else {
            return;
        };
        let host = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            while watch.changed().await.is_ok() {
                let Some(host) = host.upgrade() else { return };
                host.follow_members().await;
            }
        });
    }

    async fn start_each<F, Fut>(self: &Arc<Self>, timeout: Duration, open: F)
    where
        F: Fn(PairedDesk) -> Fut,
        Fut: Future<Output = Result<Bridge, String>>,
    {
        let paired = self
            .paired
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let starts = paired.into_iter().map(|desk| {
            let generation = self.reserve();
            let opened = tokio::time::timeout(timeout, open(desk.clone()));
            async move {
                let opened = opened
                    .await
                    .unwrap_or_else(|_| Err("The local desk bridge did not start in time.".into()));
                self.settle(&desk, Row::Paired, generation, opened);
            }
        });
        futures_util::future::join_all(starts).await;
    }

    /// Where the window's list changes go, once there is a window.
    pub(crate) fn attach(&self, app: AppHandle) {
        let _ = self.app.set(app);
    }

    /// Starts a desk's bridge, replacing whatever reached it before. If it
    /// will not start, the desk is listed unreachable with the reason, and
    /// a retry keeps trying with backoff until it starts, or until the desk
    /// is paired again or forgotten.
    ///
    /// Its generation is taken before the bridge is awaited, so a start
    /// begun earlier that finishes later never replaces this one.
    async fn start(self: &Arc<Self>, desk: &PairedDesk, row: Row) {
        let generation = self.reserve();
        let opened = self.bridge(desk.clone(), row).await;
        self.settle(desk, row, generation, opened);
    }

    /// The next start's generation.
    fn reserve(&self) -> u64 {
        self.generations.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn settle(
        self: &Arc<Self>,
        desk: &PairedDesk,
        row: Row,
        generation: u64,
        opened: Result<Bridge, String>,
    ) {
        match opened {
            Ok(bridge) => {
                self.install(desk, row, generation, bridge, false);
            }
            Err(error) => {
                eprintln!("[desks] {}: {error}", desk.name);
                let live = Live {
                    bridge: None,
                    state: State::Unreachable,
                    outdated: false,
                    error: Some(error),
                    generation,
                    row,
                    key: desk.desk_key.clone(),
                };
                if self.place(desk, live, false) {
                    self.retry(desk.clone(), row, generation);
                }
            }
        }
    }

    /// The one way a `Live` enters the registry, decided under the bridge
    /// lock and both lists together: a desk that was forgotten, or paired
    /// again with another key, stays so, and a start that finishes after a
    /// newer one never replaces it. A row's `Live` needs the desk still in
    /// its own list: a member row's, in the member rows and not paired, so
    /// a member start never lands once the desk is paired. A retry
    /// (`replacing`) also needs its own `Live` still in place. Whether it
    /// was placed.
    fn place(&self, desk: &PairedDesk, live: Live, replacing: bool) -> bool {
        let mut bridges = self.lock_bridges();
        let paired = self.paired.lock().unwrap_or_else(PoisonError::into_inner);
        let members = self.members.lock().unwrap_or_else(PoisonError::into_inner);
        let named =
            |known: &PairedDesk| known.desk_id == desk.desk_id && known.desk_key == desk.desk_key;
        let listed = match live.row {
            Row::Paired => {
                paired.iter().any(named)
                    && members.iter().all(|known| {
                        known.desk_id != desk.desk_id && known.desk_key != desk.desk_key
                    })
            }
            Row::Member => members.iter().any(named),
        };
        if !listed || desk.desk_id == LOCAL {
            return false;
        }
        match bridges.get(&desk.desk_id) {
            Some(known) if known.generation > live.generation => return false,
            Some(known) if replacing && known.generation != live.generation => return false,
            None if replacing => return false,
            _ => {}
        }
        bridges.insert(desk.desk_id.clone(), live);
        true
    }

    fn lock_bridges(&self) -> std::sync::MutexGuard<'_, HashMap<String, Live>> {
        self.bridges.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `generation` is still the one reaching `desk_id`.
    fn current(&self, desk_id: &str, generation: u64) -> bool {
        self.lock_bridges()
            .get(desk_id)
            .is_some_and(|live| live.generation == generation)
    }

    fn install(
        self: &Arc<Self>,
        desk: &PairedDesk,
        row: Row,
        generation: u64,
        bridge: Bridge,
        replacing: bool,
    ) -> bool {
        let mut watch = bridge.state.clone();
        let mut outdated_watch = bridge.outdated.clone();
        let mut relay = bridge.relay.clone();
        let state = *watch.borrow();
        let outdated = *outdated_watch.borrow();
        let live = Live {
            bridge: Some(bridge),
            state,
            outdated,
            error: None,
            generation,
            row,
            key: desk.desk_key.clone(),
        };
        if !self.place(desk, live, replacing) {
            return false;
        }
        let host = Arc::downgrade(self);
        let id = desk.desk_id.clone();
        let pin = desk.desk_key.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::select! {
                    changed = watch.changed() => {
                        if changed.is_err() { return; }
                        let Some(host) = host.upgrade() else { return };
                        let now = *watch.borrow_and_update();
                        {
                            let mut bridges = host.lock_bridges();
                            // A bridge replaced by pairing again keeps reporting
                            // until its sender closes; only this generation's counts.
                            match bridges.get_mut(&id) {
                                Some(live) if live.generation == generation => live.state = now,
                                _ => return,
                            }
                        }
                        host.emit();
                    }
                    changed = outdated_watch.changed() => {
                        if changed.is_err() { return; }
                        let Some(host) = host.upgrade() else { return };
                        let now = *outdated_watch.borrow_and_update();
                        {
                            let mut bridges = host.lock_bridges();
                            match bridges.get_mut(&id) {
                                Some(live) if live.generation == generation => live.outdated = now,
                                _ => return,
                            }
                        }
                        host.emit();
                    }
                    changed = relay.changed() => {
                        if changed.is_err() { return; }
                        let Some(host) = host.upgrade() else { return };
                        let discovered = relay.borrow_and_update().clone();
                        if let Err(error) = host.learn_relay(&id, &pin, generation, discovered) {
                            eprintln!("[desks] {id}: {error}");
                        }
                    }
                }
            }
        });
        true
    }

    /// Only this bridge generation's authenticated hello may update the
    /// registry. Holding the bridge lock through save also excludes a forget
    /// or replacement while an older watcher is persisting its discovery.
    fn learn_relay(
        &self,
        desk_id: &str,
        pin: &str,
        generation: u64,
        relay: Option<String>,
    ) -> Result<(), String> {
        let bridges = self.lock_bridges();
        if bridges
            .get(desk_id)
            .is_none_or(|live| live.generation != generation)
        {
            return Ok(());
        }
        {
            let mut paired = self.paired.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(desk) = paired
                .iter_mut()
                .find(|desk| desk.desk_id == desk_id && desk.desk_key == pin)
            else {
                return Ok(());
            };
            if desk.relay == relay {
                return Ok(());
            }
            desk.relay = relay;
        }
        self.save()
    }

    fn retry(self: &Arc<Self>, desk: PairedDesk, row: Row, generation: u64) {
        let host = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            for tries in 0u32.. {
                tokio::time::sleep(retry_after(tries)).await;
                let Some(host) = host.upgrade() else { return };
                if !host.current(&desk.desk_id, generation) {
                    return;
                }
                match host.bridge(desk.clone(), row).await {
                    Ok(bridge) => {
                        if host.install(&desk, row, generation, bridge, true) {
                            host.emit();
                        }
                        return;
                    }
                    Err(error) => {
                        let changed = {
                            let mut bridges = host.lock_bridges();
                            match bridges.get_mut(&desk.desk_id) {
                                Some(live) if live.generation == generation => {
                                    let changed = live.error.as_deref() != Some(error.as_str());
                                    live.error = Some(error);
                                    changed
                                }
                                _ => return,
                            }
                        };
                        if changed {
                            host.emit();
                        }
                    }
                }
            }
        });
    }

    /// The local desk, the paired ones, the other desks of its Space, then
    /// any extra ones, as the window reads them.
    pub(crate) fn listed(&self) -> Value {
        let mut desks = vec![json!({
            "id": LOCAL,
            "name": "This computer",
            "kind": "local",
            "origin": self.local.0,
            "token": self.local.1,
        })];
        let bridges = self.lock_bridges();
        // Each row with the bridge its own list started, under its own key.
        let of = |desk: &PairedDesk, row: Row| {
            bridges
                .get(&desk.desk_id)
                .filter(|live| live.row == row && live.key == desk.desk_key)
        };
        let members = self.members.lock().unwrap_or_else(PoisonError::into_inner);
        for desk in self
            .paired
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|desk| {
                members
                    .iter()
                    .all(|m| m.desk_id != desk.desk_id && m.desk_key != desk.desk_key)
            })
        {
            desks.push(remote_entry(desk, Row::Paired, of(desk, Row::Paired)));
        }
        for desk in members.iter() {
            desks.push(remote_entry(desk, Row::Member, of(desk, Row::Member)));
        }
        drop(members);
        desks.extend(extra(std::env::var("HOTLINE_EXTRA_DESKS").ok().as_deref()));
        Value::Array(desks)
    }

    fn emit(&self) {
        if let Some(app) = self.app.get() {
            let _ = app.emit(EVENT, self.listed());
        }
    }

    fn save(&self) -> Result<(), String> {
        let paired = self.paired.lock().unwrap_or_else(PoisonError::into_inner);
        save_list(&self.registry, &paired)
            .map_err(|error| format!("Couldn't save the paired desks: {error}"))
    }

    fn save_relays(&self) -> Result<(), String> {
        let relays = self.relays.lock().unwrap_or_else(PoisonError::into_inner);
        save_list(&self.root().join(RELAYS), &relays)
            .map_err(|error| format!("Couldn't save the paired relays: {error}"))
    }

    /// Claims the invitation as this computer and keeps what it made: a
    /// desk, whose bridge starts, or a relay. Pairing the same server again
    /// replaces it, as a desk or a relay, never both.
    ///
    /// A phone's invitation is refused before it is spent, and so is a
    /// desk's that says no generation: a desk on 0.52 or older, which this
    /// window neither pairs with nor opens (task-606, version floor). One
    /// with no kind from a 0.53 desk is claimed as it always was. A
    /// desktop's answers the code both computers show until the desk's
    /// person confirms it; the desk is kept and dialled meanwhile.
    async fn claim(
        self: &Arc<Self>,
        desk: &Desk,
        payload: Value,
        expected_desk_id: Option<&str>,
    ) -> Result<Claimed, String> {
        let payload: PairingPayload = serde_json::from_value(payload).map_err(|_| {
            "The invitation isn't one this Hotline understands. Update Hotline on both ends."
                .to_string()
        })?;
        let invited = match expected_desk_id {
            Some(id) => {
                Client::default()
                    .claim_linked_desktop(&desk.log, id, &payload, &device_name())
                    .await?
            }
            None => hotline_core::remote::client::invited(&payload, &device_name()).await?,
        };
        let code = invited.code;
        let desk_id = match invited.paired {
            Paired::Relay(relay) => {
                let id = relay.desk_id.clone();
                self.keep_relay(relay)?;
                id
            }
            Paired::Desk(desk) => {
                self.keep_paired(&desk)?;
                let was_relay = {
                    let mut relays = self.relays.lock().unwrap_or_else(PoisonError::into_inner);
                    let before = relays.len();
                    relays.retain(|known| known.desk_id != desk.desk_id);
                    relays.len() != before
                };
                self.save()?;
                if was_relay {
                    self.save_relays()?;
                }
                // Replaces the old bridge, whose watcher then stands down.
                self.start(&desk, Row::Paired).await;
                self.emit();
                desk.desk_id
            }
        };
        Ok(Claimed { desk_id, code })
    }

    /// Keeps `desk` as a paired row, under the bridge lock and both lists
    /// together: a member row for the same desk, by id or key, and its
    /// bridge under the id that row had go at once, so neither the next
    /// member poll nor a member start still under way can take the desk
    /// back from the pairing, nor its old bridge stay reachable by id.
    fn keep_paired(&self, desk: &PairedDesk) -> Result<(), String> {
        if desk.desk_id == LOCAL {
            return Err(
                "That desk calls itself \"local\", the name this window keeps for its own desk."
                    .into(),
            );
        }
        let mut bridges = self.lock_bridges();
        let mut paired = self.paired.lock().unwrap_or_else(PoisonError::into_inner);
        let members = self.members.lock().unwrap_or_else(PoisonError::into_inner);
        paired.retain(|known| known.desk_id != desk.desk_id);
        paired.push(desk.clone());
        let is_member = members
            .iter()
            .any(|known| known.desk_id == desk.desk_id || known.desk_key == desk.desk_key);
        // Only non-Space paired rows manage their own `Row::Paired` bridge.
        if !is_member
            && bridges
                .get(&desk.desk_id)
                .is_some_and(|live| live.key != desk.desk_key)
        {
            bridges.remove(&desk.desk_id);
        }
        Ok(())
    }

    /// Keeps `relay` as a relay, and stops listing and reaching it as a desk
    /// if it was one. The relay is saved first: see `open`.
    fn keep_relay(&self, relay: PairedRelay) -> Result<(), String> {
        let id = relay.desk_id.clone();
        {
            let mut relays = self.relays.lock().unwrap_or_else(PoisonError::into_inner);
            relays.retain(|known| known.desk_id != id);
            relays.push(relay);
        }
        self.save_relays()?;
        let was_desk = {
            let mut paired = self.paired.lock().unwrap_or_else(PoisonError::into_inner);
            let before = paired.len();
            paired.retain(|known| known.desk_id != id);
            paired.len() != before
        };
        if was_desk {
            let mut bridges = self.lock_bridges();
            if bridges.get(&id).is_some_and(|live| live.row == Row::Paired) {
                bridges.remove(&id);
            }
            drop(bridges);
            self.save()?;
            self.emit();
        }
        Ok(())
    }

    /// Forgets a server paired as a relay.
    fn forget_relay(&self, desk_id: &str) -> Result<(), String> {
        self.relays
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|known| known.desk_id != desk_id);
        self.save_relays()
    }

    /// Asks a desk on a server one thing, from the shell rather than the
    /// page, over its bridge: for what the page should never hold, like the
    /// cookie values `laptop` reads.
    pub(crate) async fn command(
        &self,
        desk_id: &str,
        cmd: &str,
        params: Value,
    ) -> Result<Value, String> {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;
        let url = {
            let bridges = self.bridges.lock().unwrap_or_else(PoisonError::into_inner);
            let live = bridges
                .get(desk_id)
                .ok_or("That desk is not paired with this computer.")?;
            let bridge = live.bridge.as_ref().ok_or_else(|| {
                format!(
                    "That desk can't be reached from this computer yet: {}",
                    live.error
                        .as_deref()
                        .unwrap_or("its connection has not started")
                )
            })?;
            format!(
                "{}/ws?token={}",
                bridge.origin.replacen("http", "ws", 1),
                bridge.token
            )
        };
        let unreachable =
            |error: &dyn std::fmt::Display| format!("The desk could not be reached: {error}");
        let (mut socket, _) = tokio_tungstenite::connect_async(url.as_str())
            .await
            .map_err(|error| unreachable(&error))?;
        let frame = json!({"id": 1, "cmd": cmd, "params": params});
        socket
            .send(Message::text(frame.to_string()))
            .await
            .map_err(|error| unreachable(&error))?;
        let answer = tokio::time::timeout(std::time::Duration::from_secs(120), async {
            while let Some(message) = socket.next().await {
                let Ok(Message::Text(text)) = message else {
                    continue;
                };
                let Ok(reply) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if reply["id"] == 1 {
                    return Some(reply);
                }
            }
            None
        })
        .await
        .ok()
        .flatten();
        let _ = socket.close(None).await;
        let reply = answer.ok_or("The desk did not answer.")?;
        if reply["ok"] == true {
            Ok(reply["result"].clone())
        } else {
            Err(reply["error"]
                .as_str()
                .unwrap_or("The desk refused that.")
                .to_string())
        }
    }

    fn is_space_member(&self, desk_id: &str, key: &str) -> bool {
        if self
            .members
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|desk| desk.desk_id == desk_id && desk.desk_key == key)
        {
            return true;
        }
        self.remote
            .get()
            .is_some_and(|remote| remote.member(key).is_some())
    }

    /// Stops reaching a non-Space paired desk from this window and forgets it.
    /// Space member desks refuse local-only forget (eliminating resurrection);
    /// remove them through `spaces.remove` instead.
    fn forget(&self, desk_id: &str, key: &str) -> Result<(), String> {
        if self.is_space_member(desk_id, key) {
            return Err(
                "This desk is part of your Space. Remove it from the Space in Settings → Devices instead."
                    .into(),
            );
        }
        self.forget_paired(desk_id, key)
    }

    fn forget_paired(&self, desk_id: &str, key: &str) -> Result<(), String> {
        {
            // Both under one hold, as `place` takes them: a start still
            // finishing finds the desk gone and installs nothing.
            let mut bridges = self.lock_bridges();
            let mut paired = self.paired.lock().unwrap_or_else(PoisonError::into_inner);
            if !paired
                .iter()
                .any(|desk| desk.desk_id == desk_id && desk.desk_key == key)
            {
                return Err("The paired desk changed. Check Devices again.".into());
            }
            if bridges
                .get(desk_id)
                .is_some_and(|live| live.row == Row::Paired)
            {
                bridges.remove(desk_id);
            }
            paired.retain(|known| known.desk_id != desk_id);
        }
        self.save()?;
        self.emit();
        Ok(())
    }
}

/// A paired desk as the window reads it. Without a bridge it has no
/// endpoint yet: the window shows it unreachable, with the reason, and
/// dials nothing until the list names one.
fn remote_entry(desk: &PairedDesk, row: Row, live: Option<&Live>) -> Value {
    // A bridge opened under another key reaches another desk: none of it is this row's.
    let live = live.filter(|live| live.row == row && live.key == desk.desk_key);
    let bridge = live.and_then(|live| live.bridge.as_ref());
    let mut entry = json!({
        "id": desk.desk_id,
        "name": desk.name,
        "kind": "remote",
        // The key the row opens it under: the window binds a Space member
        // to this row only when the member's key is the same.
        "key": desk.desk_key,
        "paired":row==Row::Paired,
        "origin": bridge.map_or("", |bridge| bridge.origin.as_str()),
        "token": bridge.map_or("", |bridge| bridge.token.as_str()),
        "state": live.map_or(State::Connecting, |live| live.state),
        "relayDeclined": desk.relay_declined,
    });
    let outdated = live.is_some_and(|live| live.outdated || live.state == State::Outdated);
    if outdated {
        entry["outdated"] = json!(true);
        entry["needsUpdate"] = json!(true);
    }
    if let Some(error) = live.and_then(|live| live.error.as_deref()) {
        entry["error"] = json!(error);
    }
    entry
}

fn read_list<T: serde::de::DeserializeOwned>(path: &Path) -> Vec<T> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Replaces `path` with `list`, staged beside it so a reader never sees half.
fn save_list<T: serde::Serialize>(path: &Path, list: &[T]) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(list).map_err(|error| error.to_string())?;
    let staged = path.with_extension(format!("json.{}", std::process::id()));
    write_private(&staged, &bytes)
        .and_then(|()| std::fs::rename(&staged, path))
        .map_err(|error| error.to_string())
}

/// Writes a file only this user can read. The registry holds no secret,
/// but it does say which private servers this person reaches.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

/// What the server lists this computer as among its devices.
fn device_name() -> String {
    let named = std::env::var("HOSTNAME")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty() && name.len() <= 60);
    match named {
        Some(host) => format!("Hotline on {host}"),
        None => "Hotline desktop".to_string(),
    }
}

/// Desks from `HOTLINE_EXTRA_DESKS`. A malformed entry is skipped and said,
/// rather than stopping the window from opening.
fn extra(raw: Option<&str>) -> Vec<Value> {
    let Some(raw) = raw.filter(|raw| !raw.trim().is_empty()) else {
        return Vec::new();
    };
    let Ok(Value::Array(entries)) = serde_json::from_str::<Value>(raw) else {
        eprintln!("[desks] HOTLINE_EXTRA_DESKS is not a JSON list; ignoring it");
        return Vec::new();
    };
    entries
        .into_iter()
        .filter_map(|entry| {
            let field = |name: &str| entry.get(name).and_then(Value::as_str).map(str::to_string);
            match (field("id"), field("name"), field("origin"), field("token")) {
                (Some(id), Some(name), Some(origin), Some(token)) if id != LOCAL => Some(json!({
                    "id": id,
                    "name": name,
                    "kind": "remote",
                    "origin": origin,
                    "token": token,
                    "state": "open",
                })),
                _ => {
                    eprintln!("[desks] skipping an extra desk without id, name, origin and token");
                    None
                }
            }
        })
        .collect()
}

// ---------------------------------------------------------------- pairing

/// What pairing kept: the desk or relay, and for a desktop invitation the
/// code both computers show until the desk's person confirms it.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Claimed {
    desk_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
}

/// How long SSH pairing waits for the server to print its invitation.
const SSH_PAYLOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// The payload in a `hotline://pair?p=<base64url(json)>` link, the same one
/// the phone's QR carries. Its fields are the other desk's to name; the
/// window only unwraps it. Until it is unwrapped nothing says whether that
/// desk is a server or a desktop app, so a refusal here names neither
/// (task-608).
fn payload_from_link(link: &str) -> Result<Value, String> {
    use base64::Engine;
    let rest = link
        .trim()
        .strip_prefix("hotline://pair?")
        .ok_or("Not a pairing link")?;
    let encoded = rest
        .split('&')
        .find_map(|pair| pair.strip_prefix("p="))
        .ok_or("The pairing link is missing its invitation.")?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(encoded.trim_end_matches('='))
        .map_err(|_| "Link damaged, copy it again".to_string())?;
    let payload: Value =
        serde_json::from_slice(&bytes).map_err(|_| "Link damaged, copy it again".to_string())?;
    if !payload.is_object() {
        return Err("Link damaged, copy it again".into());
    }
    Ok(payload)
}

/// The first line of `output` that is a JSON object: `hotline pair --json`
/// prints its payload as one line and then waits for the claim, and a
/// login banner or MOTD may come before it.
fn payload_from_output(output: &str) -> Option<Value> {
    output
        .lines()
        .filter(|line| line.trim_start().starts_with('{'))
        .find_map(|line| {
            serde_json::from_str::<Value>(line.trim())
                .ok()
                .filter(Value::is_object)
        })
}

/// Runs `hotline pair --desktop --json` on `target` with the person's own
/// `ssh`, and answers the payload as soon as it is printed, with the ssh
/// still running: the server's pair command waits until the invitation is
/// claimed (or runs out) and then for the code, so the caller claims it,
/// types the code it got back into the command, and lets the child finish.
/// A server whose `hotline` does not know `--desktop` is on 0.52 or older,
/// which this window does not pair with (task-606, version floor): it is
/// asked nothing more, and the person is told to update it.
async fn payload_over_ssh(target: &str) -> Result<(Value, tokio::process::Child), String> {
    match payload_over_ssh_as(target).await {
        Err(error) if error == OLDER_PAIR => Err(update_first(target)),
        other => other,
    }
}

/// What a server on 0.52 or older is, named as the person typed it.
fn update_first(target: &str) -> String {
    format!("Update {target} first.")
}

/// What [`payload_over_ssh_as`] says of a server's `hotline pair` that does
/// not know `--desktop`: one from before 0.53.
const OLDER_PAIR: &str = "pair: --desktop unknown";

async fn payload_over_ssh_as(target: &str) -> Result<(Value, tokio::process::Child), String> {
    use tokio::io::{AsyncBufReadExt, BufReader};
    if target.is_empty() || target.starts_with('-') || target.contains(char::is_whitespace) {
        return Err("Enter the server as user@host, or a host from your SSH config.".into());
    }
    // ssh.exe is a console program: made anywhere but `process` it would
    // open a console window for as long as the pairing runs.
    let mut command = hotline_support::process::command("ssh");
    command
        // Never a password prompt: this window has no terminal to show one.
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=10",
            "--",
            target,
            "hotline",
            "pair",
            "--desktop",
            "--json",
        ])
        // The code a desktop invitation's claim shows is typed back here.
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = command
        .spawn()
        .map_err(|error| format!("Couldn't run ssh: {error}"))?;
    let stdout = child.stdout.take().ok_or("ssh gave no output")?;
    let mut lines = BufReader::new(stdout).lines();
    let found = tokio::time::timeout(SSH_PAYLOAD_TIMEOUT, async {
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(payload) = payload_from_output(&line) {
                return Some(payload);
            }
        }
        None
    })
    .await;
    match found {
        Ok(Some(payload)) => Ok((payload, child)),
        Ok(None) => {
            let output = child
                .wait_with_output()
                .await
                .map_err(|error| error.to_string())?;
            let said = String::from_utf8_lossy(&output.stderr);
            let said = said.trim();
            // A `hotline` from before kinds refuses the flag with its usage.
            if said.contains("pair takes --companion or --relay, and either") {
                return Err(OLDER_PAIR.into());
            }
            Err(
                if said.contains("Permission denied")
                    || said.contains("Host key verification failed")
                {
                    format!(
                        "ssh couldn't sign in to {target} without a prompt. Check you can run `ssh {target}` from a terminal first."
                    )
                } else if said.contains("command not found") || said.contains("unknown command") {
                    format!(
                        "{target} doesn't have a `hotline` new enough to pair a desktop. Update it with `hotline update`."
                    )
                } else if said.is_empty() {
                    format!("{target} didn't print an invitation.")
                } else {
                    format!("Pairing over ssh failed: {said}")
                },
            )
        }
        Err(_) => Err(format!(
            "{target} didn't print an invitation within {} seconds.",
            SSH_PAYLOAD_TIMEOUT.as_secs()
        )),
    }
}

#[tauri::command]
pub async fn desk_pair_link(
    host: tauri::State<'_, Arc<Host>>,
    desk: tauri::State<'_, Arc<Desk>>,
    link: String,
    expected_desk_id: Option<String>,
) -> Result<Claimed, String> {
    host.inner()
        .claim(
            &desk,
            payload_from_link(&link)?,
            expected_desk_id.as_deref(),
        )
        .await
}

/// How long the server's pair command is given to take the code and end.
const SSH_CONFIRM_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[tauri::command]
pub async fn desk_pair_ssh(
    host: tauri::State<'_, Arc<Host>>,
    desk: tauri::State<'_, Arc<Desk>>,
    target: String,
    expected_desk_id: Option<String>,
) -> Result<Claimed, String> {
    use tokio::io::AsyncWriteExt;
    let (payload, mut child) = payload_over_ssh(target.trim()).await?;
    let claimed = host
        .inner()
        .claim(&desk, payload, expected_desk_id.as_deref())
        .await;
    // Over SSH the person's own access stands in for reading the code off
    // the server: the code this computer got is typed into the server's
    // pair command, which confirms only that code. The invitation never
    // left the SSH session, so no one else can have claimed it.
    if let (
        Ok(Claimed {
            code: Some(code), ..
        }),
        Some(mut stdin),
    ) = (&claimed, child.stdin.take())
    {
        let _ = stdin.write_all(format!("{code}\n").as_bytes()).await;
        drop(stdin);
        let _ = tokio::time::timeout(SSH_CONFIRM_TIMEOUT, child.wait()).await;
    }
    // The server's pair command ends by itself once the invitation is
    // claimed or expires; dropping the child ends it if it is still waiting.
    drop(child);
    claimed
}

/// Where a desk's bridge is now (for `local`, this desk's own door), and a
/// token that opens one teammate's
/// computer screen on it once, within 30 s (BRO-148), with `kind`
/// `browser` its desk browser's screen (task-390), or with `kind` `sites`
/// and a `site` that site of its protected computer's signed-in browser. A viewer asks for one on
/// every connect and never holds the desk's owner token.
#[tauri::command]
pub fn desk_viewer_token(
    host: tauri::State<'_, Arc<Host>>,
    desk_id: String,
    persona_id: String,
    kind: Option<String>,
    site: Option<String>,
) -> Result<Value, String> {
    if kind.as_deref() == Some("sites") {
        let bridges = host.lock_bridges();
        let bridge = bridges
            .get(&desk_id)
            .and_then(|live| live.bridge.as_ref())
            .ok_or("That desk can't be reached from this computer yet.")?;
        let token = bridge
            .site_token(&persona_id, site.as_deref().unwrap_or_default())
            .ok_or("A site's screen opens one site, by its host.")?;
        return Ok(json!({ "origin": bridge.origin, "token": token }));
    }
    // This computer's own desk: a teammate's Space computer on another
    // desk of the Space, which this desk reaches for its window.
    if desk_id == LOCAL {
        let remote = host.remote.get().filter(|_| kind.is_none());
        let remote = remote.ok_or("This desk's window opens a teammate's computer only.")?;
        return Ok(json!({
            "origin": host.local.0,
            "token": remote.local_viewer_token(&persona_id),
        }));
    }
    let viewer = match kind.as_deref() {
        None => hotline_core::remote::bridge::Viewer::Computer,
        Some(kind) => hotline_core::remote::bridge::Viewer::named(kind)
            .ok_or("A viewer opens a teammate's computer or browser.")?,
    };
    let bridges = host.lock_bridges();
    let bridge = bridges
        .get(&desk_id)
        .and_then(|live| live.bridge.as_ref())
        .ok_or("That desk can't be reached from this computer yet.")?;
    Ok(json!({
        "origin": bridge.origin,
        "token": bridge.viewer_token(&persona_id, viewer),
    }))
}

/// The desks as they are now. The list the page was given at creation is
/// stale after a reload once a desk was paired or forgotten since.
#[tauri::command]
pub fn desk_list(host: tauri::State<'_, Arc<Host>>) -> Value {
    host.listed()
}

#[tauri::command]
pub async fn desk_forget(
    host: tauri::State<'_, Arc<Host>>,
    desk_id: String,
    key: String,
) -> Result<(), String> {
    host.forget(&desk_id, &key)
}

#[tauri::command]
pub fn relay_forget(host: tauri::State<'_, Arc<Host>>, desk_id: String) -> Result<(), String> {
    host.forget_relay(&desk_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk() -> PairedDesk {
        PairedDesk {
            desk_id: "d1".into(),
            name: "Studio".into(),
            url: "https://studio.example:9443".into(),
            desk_key: "k".into(),
            relay: None,
            public: None,
            relay_declined: false,
        }
    }

    /// The version floor (task-606): a paired desk that says it is on 0.52
    /// or older stays in the list, as `outdated`, never removed; a server
    /// whose `hotline` is too old to make a desktop invitation is named.
    #[test]
    fn a_desk_under_the_floor_is_listed_as_outdated_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        host.paired.lock().unwrap().push(desk());
        let behind = Live {
            bridge: None,
            state: State::Open,
            outdated: true,
            error: None,
            generation: 1,
            row: Row::Paired,
            key: "k".into(),
        };
        assert!(host.place(&desk(), behind, false));
        let listed = host.listed();
        let entry = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == "d1")
            .unwrap();
        assert_eq!(entry["state"], "open");
        assert_eq!(entry["outdated"], true);
        assert_eq!(entry["needsUpdate"], true);
        assert!(host.pairs_with("d1"));
        assert_eq!(update_first("ops@grizzly"), "Update ops@grizzly first.");
    }

    #[test]
    fn a_desk_whose_bridge_would_not_start_is_listed_unreachable_with_why() {
        let failed = Live {
            bridge: None,
            state: State::Unreachable,
            outdated: false,
            error: Some("The keychain is locked.".into()),
            generation: 3,
            row: Row::Paired,
            key: "k".into(),
        };
        let entry = remote_entry(&desk(), Row::Paired, Some(&failed));
        assert_eq!(entry["id"], "d1");
        assert_eq!(entry["state"], "unreachable");
        assert_eq!(entry["error"], "The keychain is locked.");
        // No endpoint, so the window dials nothing until the retry lands.
        assert_eq!(entry["origin"], "");
        assert_eq!(entry["token"], "");
    }

    fn unreachable_live(generation: u64) -> Live {
        Live {
            bridge: None,
            state: State::Unreachable,
            outdated: false,
            error: Some("down".into()),
            generation,
            row: Row::Paired,
            key: "k".into(),
        }
    }

    #[test]
    fn a_start_that_finishes_after_the_desk_was_forgotten_installs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        host.paired.lock().unwrap().push(desk());
        host.forget("d1", "k").unwrap();
        assert!(!host.place(&desk(), unreachable_live(1), false));
        assert!(host.lock_bridges().is_empty());
    }

    #[test]
    fn a_pairing_with_a_desk_the_space_removed_is_retired_and_the_others_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        let kept = PairedDesk {
            desk_id: "d2".into(),
            desk_key: "k2".into(),
            ..desk()
        };
        host.paired.lock().unwrap().extend([desk(), kept]);
        host.save().unwrap();
        assert!(host.place(&desk(), unreachable_live(1), false));
        host.retire_removed(&["k".into(), "never-paired".into()]);
        assert!(!host.pairs_with("d1") && host.pairs_with("d2"));
        assert!(host.lock_bridges().is_empty());
        // The registry on disk says the same, so a restart lists it no more.
        let saved: Vec<PairedDesk> = read_list(&dir.path().join(REGISTRY));
        assert_eq!(
            saved.iter().map(|desk| &desk.desk_id).collect::<Vec<_>>(),
            ["d2"]
        );
    }

    /// A member desk whose bridge gave up as revoked is started again once
    /// the member list changes, and only then; a paired desk is not.
    #[test]
    fn a_revoked_member_desk_is_restarted_only_when_the_list_changed() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        let member = PairedDesk {
            desk_id: "m1".into(),
            desk_key: "mk".into(),
            ..desk()
        };
        let open = PairedDesk {
            desk_id: "m2".into(),
            desk_key: "mk2".into(),
            ..desk()
        };
        host.paired.lock().unwrap().push(desk());
        host.members
            .lock()
            .unwrap()
            .extend([member.clone(), open.clone()]);
        let revoked = |generation, row| Live {
            state: State::Revoked,
            row,
            ..unreachable_live(generation)
        };
        assert!(host.place(&desk(), revoked(1, Row::Paired), false));
        assert!(host.place(&member, revoked(2, Row::Member), false));
        assert!(host.place(&open, member_live(3), false));
        let ids: Vec<String> = host
            .revoked_members()
            .into_iter()
            .map(|desk| desk.desk_id)
            .collect();
        assert_eq!(ids, ["m1"]);
        assert!(host.list_moved(Some("a".into())));
        assert!(!host.list_moved(Some("a".into())));
        assert!(host.list_moved(Some("b".into())));
        assert!(host.list_moved(None));
        assert!(!host.list_moved(None));
    }

    fn member_live(generation: u64) -> Live {
        Live {
            row: Row::Member,
            key: "mk".into(),
            ..unreachable_live(generation)
        }
    }
    fn member() -> PairedDesk {
        PairedDesk {
            desk_id: "m1".into(),
            desk_key: "mk".into(),
            name: "Mini".into(),
            ..desk()
        }
    }

    /// Pairing a desk the window lists as a member makes it a paired row
    /// at once, and the next member poll, whose list still names that desk,
    /// leaves the pairing's bridge and lists the desk once.
    #[test]
    fn a_space_member_uses_the_canonical_member_row_and_refuses_local_forget() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        let (gone, new) = host.reconcile(vec![member()]);
        assert_eq!(gone, [] as [String; 0]);
        assert_eq!(new.len(), 1);
        let started = host.reserve();
        assert!(host.place(&member(), member_live(started), false));

        // Even if a legacy `desks.json` entry exists, the canonical Space
        // member row (`Row::Member`) wins and is listed once.
        host.keep_paired(&member()).unwrap();
        assert_eq!(host.members.lock().unwrap().len(), 1);
        let paired = host.reserve();
        assert!(!host.place(&member(), unreachable_live(paired), false));

        let (gone, new) = host.reconcile(vec![member()]);
        assert!(gone.is_empty() && new.is_empty());
        let bridges = host.lock_bridges();
        assert_eq!(bridges["m1"].row, Row::Member);
        assert_eq!(bridges["m1"].generation, started);
        drop(bridges);
        let listed = host.listed();
        assert_eq!(listed[1]["paired"], false);
        let rows = listed
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["id"] == "m1")
            .count();
        assert_eq!(rows, 1);
        // Local-only forget on a Space member is refused so it cannot resurrect.
        let err = host.forget("m1", "mk").unwrap_err();
        assert!(err.contains("Remove it from the Space"), "{err}");
        assert_eq!(host.members.lock().unwrap().len(), 1);
        assert!(host.lock_bridges().contains_key("m1"));
    }

    #[tokio::test]
    async fn watch_triggers_member_reconcile_immediately_without_polling() {
        let (tx, mut rx) = tokio::sync::watch::channel(0u64);
        let started = tokio::time::Instant::now();
        let handle = tokio::spawn(async move {
            rx.changed().await.unwrap();
            *rx.borrow()
        });
        tokio::task::yield_now().await;
        tx.send_modify(|n| *n += 1);
        let seen = tokio::time::timeout(Duration::from_millis(200), handle)
            .await
            .expect("watch must wake immediately without a 5s timer")
            .unwrap();
        assert_eq!(seen, 1);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    /// A legacy pairing under another id cannot displace the canonical Space
    /// member row.
    #[test]
    fn pairing_a_member_desk_under_another_id_keeps_its_canonical_member_row() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        host.reconcile(vec![member()]);
        assert!(host.place(&member(), member_live(host.reserve()), false));
        let renamed = PairedDesk {
            desk_id: "m1-paired".into(),
            ..member()
        };
        host.keep_paired(&renamed).unwrap();
        assert_eq!(host.members.lock().unwrap().len(), 1);
        assert!(host.lock_bridges().contains_key("m1"));
        let (gone, new) = host.reconcile(vec![member()]);
        assert!(gone.is_empty() && new.is_empty());
    }

    /// Two listed members under one id stay ambiguous when a pairing takes
    /// one of them by its key: the other does not get the id to itself.
    #[test]
    fn member_desks_sharing_an_id_are_counted_before_a_pairing_takes_one() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        let paired = PairedDesk {
            desk_id: "p".into(),
            desk_key: "pk".into(),
            ..member()
        };
        host.keep_paired(&paired).unwrap();
        let twin = PairedDesk {
            desk_key: "pk".into(),
            ..member()
        };
        let (_, new) = host.reconcile(vec![member(), twin]);
        assert!(new.is_empty());
        assert!(host.members.lock().unwrap().is_empty());
    }

    /// Pairing a desk's id again under another key detaches the old key's
    /// bridge under the same hold: neither before the new key's bridge
    /// starts, nor after its save fails, is the new key listed with the old
    /// bridge's origin and token. A bridge left under another key by any
    /// other path is not published with the row either.
    #[tokio::test]
    async fn a_desk_paired_again_under_another_key_is_never_listed_with_the_old_bridge() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        host.paired.lock().unwrap().push(desk());
        let old = Bridge::start(&desk()).await.unwrap();
        let (origin, token) = (old.origin.clone(), old.token.clone());
        let live = |bridge| Live {
            bridge: Some(bridge),
            state: State::Open,
            outdated: false,
            error: None,
            generation: 1,
            row: Row::Paired,
            key: "k".into(),
        };
        assert!(host.place(&desk(), live(old), false));
        let entry = |host: &Host| {
            host.listed()
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["id"] == "d1")
                .unwrap()
                .clone()
        };
        assert_eq!(entry(&host)["origin"], origin.as_str());
        let again = PairedDesk {
            desk_key: "k2".into(),
            ..desk()
        };
        // Kept, its bridge not started yet.
        host.keep_paired(&again).unwrap();
        assert!(host.forget("d1", "k").is_err());
        let now = entry(&host);
        assert_eq!(now["key"], "k2");
        assert_eq!(
            (now["origin"].as_str(), now["token"].as_str()),
            (Some(""), Some(""))
        );
        assert!(!host.lock_bridges().contains_key("d1"));
        // Its save fails: the start never comes, and the row still has none of the old bridge.
        std::fs::create_dir(dir.path().join(REGISTRY)).unwrap();
        assert!(host.save().is_err());
        let failed = entry(&host);
        assert_eq!(failed["key"], "k2");
        assert_ne!(failed["token"], token.as_str());
        assert_eq!(failed["origin"], "");
        // However a bridge under the old key came to be there, the row does not take it.
        let stray = Bridge::start(&desk()).await.unwrap();
        host.lock_bridges().insert("d1".into(), live(stray));
        assert_eq!(entry(&host)["origin"], "");
        assert_eq!(entry(&host)["token"], "");
    }

    /// Each remote row names the key it opens its desk under, so the window
    /// binds a Space member to it by id and key, never by id alone.
    #[test]
    fn a_remote_row_names_its_key() {
        assert_eq!(remote_entry(&member(), Row::Member, None)["key"], "mk");
    }

    /// Two member desks under one id are ambiguous: neither is listed or
    /// started, the bridge of the one that had the id goes, and the one
    /// left alone with it comes back. A paired desk keeps its id regardless.
    #[test]
    fn member_desks_sharing_an_id_get_no_endpoint_until_one_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        let other = PairedDesk {
            desk_key: "mk2".into(),
            name: "Other".into(),
            url: "https://other.example:9443".into(),
            ..member()
        };
        let rows = |host: &Host| {
            host.listed()
                .as_array()
                .unwrap()
                .iter()
                .filter(|entry| entry["id"] == "m1")
                .cloned()
                .collect::<Vec<_>>()
        };
        let (_, new) = host.reconcile(vec![member()]);
        assert_eq!(new.len(), 1);
        assert!(host.place(&member(), member_live(host.reserve()), false));

        let (gone, new) = host.reconcile(vec![member(), other.clone()]);
        assert_eq!(gone, ["m1"]);
        assert!(new.is_empty(), "neither is started");
        assert!(!host.lock_bridges().contains_key("m1"));
        assert_eq!(rows(&host), [] as [Value; 0], "neither is listed");
        for desk in [member(), other.clone()] {
            assert!(!host.place(&desk, member_live(host.reserve()), false));
        }

        let (_, new) = host.reconcile(vec![other.clone()]);
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].desk_key, "mk2");
        assert!(host.place(&other, member_live(host.reserve()), false));
        assert_eq!(rows(&host).len(), 1);

        // A canonical Space member row wins over a legacy paired entry sharing
        // that desk id (P1: single Space desk store).
        let paired = PairedDesk {
            desk_key: "pk".into(),
            ..member()
        };
        host.keep_paired(&paired).unwrap();
        assert!(!host.place(&paired, unreachable_live(host.reserve()), false));
        host.reconcile(vec![member(), other.clone()]);
        assert!(host.members.lock().unwrap().is_empty());
        assert!(!host.lock_bridges().contains_key("m1"));
        assert_eq!(rows(&host).len(), 1);
        let (_, single) = host.reconcile(vec![other.clone()]);
        assert_eq!(single.len(), 1);
        assert!(host.place(&other, member_live(host.reserve()), false));
        assert_eq!(host.lock_bridges()["m1"].row, Row::Member);
    }

    /// `local` is the window's own desk: a remote desk that names itself so,
    /// a member of the Space or a pairing, is never listed, started, given a
    /// bridge, or kept, so nothing reaches it, nor this desk, by mistake.
    #[test]
    fn no_remote_desk_takes_the_local_desks_id() {
        let dir = tempfile::tempdir().unwrap();
        let posing = PairedDesk {
            desk_id: LOCAL.into(),
            ..desk()
        };
        save_list(&dir.path().join(REGISTRY), &[posing.clone(), desk()]).unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        assert!(!host.pairs_with(LOCAL) && host.pairs_with("d1"));

        let member_posing = PairedDesk {
            desk_id: LOCAL.into(),
            ..member()
        };
        let (_, new) = host.reconcile(vec![member_posing.clone(), member()]);
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].desk_id, "m1");
        assert!(!host.place(&member_posing, member_live(host.reserve()), false));
        assert!(!host.place(&posing, unreachable_live(host.reserve()), false));
        assert!(!host.lock_bridges().contains_key(LOCAL));
        assert!(host.keep_paired(&posing).is_err());
        assert!(!host.pairs_with(LOCAL));

        let listed = host.listed();
        let locals: Vec<&Value> = listed
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["id"] == LOCAL)
            .collect();
        assert_eq!(locals.len(), 1);
        assert_eq!(locals[0]["kind"], "local");
    }

    /// A member start that began before the desk was paired and finishes
    /// after never replaces the pairing's bridge, nor does a member retry,
    /// whatever its generation.
    #[test]
    fn a_member_start_wins_over_a_legacy_pairing_for_the_same_space_desk() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        host.reconcile(vec![member()]);
        let late = host.reserve();
        host.keep_paired(&member()).unwrap();
        let paired = host.reserve();
        assert!(late < paired);
        assert!(!host.place(&member(), unreachable_live(paired), false));
        assert!(host.place(&member(), member_live(late), false));
        assert_eq!(host.lock_bridges()["m1"].row, Row::Member);
        assert_eq!(host.lock_bridges()["m1"].generation, late);
        // Once removed from the Space list, the member row and bridge clear.
        let (gone, _) = host.reconcile(Vec::new());
        assert_eq!(gone, ["m1"]);
        assert!(!host.lock_bridges().contains_key("m1"));
    }

    /// The window's list says a member desk that has not admitted this one
    /// as such, not as unreachable or revoked.
    #[test]
    fn a_member_desk_not_admitting_this_one_is_listed_as_not_admitted() {
        let live = Live {
            state: State::NotAdmitted,
            ..member_live(1)
        };
        assert_eq!(
            remote_entry(&member(), Row::Member, Some(&live))["state"],
            "notAdmitted"
        );
    }

    #[test]
    fn a_stale_start_or_retry_never_replaces_a_newer_bridge() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        host.paired.lock().unwrap().push(desk());
        assert!(host.place(&desk(), unreachable_live(5), false));
        // An older start finishing late, and an older generation's retry.
        assert!(!host.place(&desk(), unreachable_live(4), false));
        assert!(!host.place(&desk(), unreachable_live(4), true));
        assert_eq!(host.lock_bridges()["d1"].generation, 5);
        // Its own retry still lands; a retry whose entry was removed does not.
        assert!(host.place(&desk(), unreachable_live(5), true));
        host.lock_bridges().remove("d1");
        assert!(!host.place(&desk(), unreachable_live(5), true));
    }

    #[test]
    fn authenticated_relay_discovery_survives_restart_and_ignores_replaced_bridges() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        host.paired.lock().unwrap().push(desk());
        host.lock_bridges().insert(
            "d1".into(),
            Live {
                bridge: None,
                state: State::Open,
                outdated: false,
                error: None,
                generation: 3,
                row: Row::Paired,
                key: "k".into(),
            },
        );
        host.save().unwrap();
        let relay = Some("https://relay.example/room/relay/d1".into());
        host.learn_relay("d1", "k", 3, relay.clone()).unwrap();
        let reopened = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        let saved = reopened.paired.lock().unwrap();
        assert_eq!(saved[0].relay, relay);
        assert_eq!(saved[0].url, desk().url);
        assert_eq!(saved[0].desk_key, "k");
        drop(saved);

        host.learn_relay("d1", "k", 2, None).unwrap();
        host.learn_relay("d1", "another-pin", 3, None).unwrap();
        assert_eq!(host.paired.lock().unwrap()[0].relay, relay);
        host.learn_relay("d1", "k", 3, None).unwrap();
        let reopened = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        assert!(reopened.paired.lock().unwrap()[0].relay.is_none());

        host.forget("d1", "k").unwrap();
        host.learn_relay("d1", "k", 3, relay).unwrap();
        let reopened = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        assert!(reopened.paired.lock().unwrap().is_empty());
    }

    #[test]
    fn a_relay_is_kept_beside_the_desks_and_never_listed_as_one() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        host.paired.lock().unwrap().push(desk());
        host.save().unwrap();

        // Kept as a relay, the server leaves the desks and their list.
        host.keep_relay(PairedRelay {
            desk_id: "d1".into(),
            name: "Studio".into(),
            url: desk().url,
            desk_key: "k".into(),
            public: None,
        })
        .unwrap();
        assert_eq!(host.listed().as_array().unwrap().len(), 1);
        let desks: Vec<PairedDesk> = read_list(&dir.path().join(REGISTRY));
        assert!(desks.is_empty());
        let relays: Vec<PairedRelay> = read_list(&dir.path().join(RELAYS));
        assert_eq!(relays[0].desk_id, "d1");

        // A move that stopped between its two saves reopens as the relay.
        save_list(&dir.path().join(REGISTRY), &[desk()]).unwrap();
        let reopened = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        assert!(reopened.paired.lock().unwrap().is_empty());
        assert_eq!(reopened.relays.lock().unwrap().len(), 1);
        reopened.forget_relay("d1").unwrap();
        assert!(read_list::<PairedRelay>(&dir.path().join(RELAYS)).is_empty());
    }

    // On a paused clock the hanging desk's timeout passes as soon as nothing
    // else can run, before the real-time retry of the failing desk would.
    #[tokio::test(start_paused = true)]
    async fn a_desk_that_hangs_at_launch_does_not_delay_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let host = Host::open(dir.path(), "http://127.0.0.1:1".into(), "t".into());
        for (id, name) in [("hangs", "Hangs"), ("fails", "Fails"), ("opens", "Opens")] {
            host.paired.lock().unwrap().push(PairedDesk {
                desk_id: id.into(),
                name: name.into(),
                ..desk()
            });
        }
        let timeout = Duration::from_secs(1);
        let launched = tokio::time::Instant::now();
        let opened_at = Mutex::new(None);
        host.start_each(timeout, |desk| {
            let opened_at = &opened_at;
            async move {
                match desk.desk_id.as_str() {
                    // First in the list, so started one by one it would hold the rest.
                    "hangs" => std::future::pending().await,
                    "fails" => Err("The keychain is locked.".into()),
                    _ => {
                        let bridge = Bridge::start(&desk).await;
                        *opened_at.lock().unwrap() = Some(launched.elapsed());
                        bridge
                    }
                }
            }
        })
        .await;

        assert!(opened_at.lock().unwrap().unwrap() < timeout);
        let bridges = host.lock_bridges();
        assert!(bridges["opens"].bridge.is_some());
        assert_eq!(bridges["opens"].error, None);
        assert_eq!(
            bridges["fails"].error.as_deref(),
            Some("The keychain is locked.")
        );
        assert_eq!(bridges["hangs"].state, State::Unreachable);
        assert_eq!(
            bridges["hangs"].error.as_deref(),
            Some("The local desk bridge did not start in time.")
        );
    }

    #[test]
    fn retries_back_off_to_thirty_seconds() {
        let within = |got: Duration, base: Duration| {
            let low = base.mul_f64(0.8);
            let high = base.mul_f64(1.2);
            assert!(
                (low..=high).contains(&got),
                "{got:?} not in {low:?}..={high:?}"
            );
        };
        within(retry_after(0), Duration::from_millis(250));
        within(retry_after(1), Duration::from_millis(500));
        within(retry_after(6), Duration::from_secs(16));
        within(retry_after(7), Duration::from_secs(30));
        within(retry_after(40), Duration::from_secs(30));
    }

    #[cfg(unix)]
    #[test]
    fn the_registry_is_readable_by_this_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desks.json");
        std::fs::write(&path, b"[]").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let staged = dir.path().join("desks.json.1");
        write_private(&staged, b"[]").unwrap();
        std::fs::rename(&staged, &path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn a_link_unwraps_to_its_payload_and_anything_else_says_what_to_do() {
        // A link from a server and one from a desktop app look alike until
        // unwrapped, so no refusal here says "server" (task-608).
        use base64::Engine;
        let payload = r#"{"v":1,"url":"https://desk.example:9443"}"#;
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload);
        let unwrapped = payload_from_link(&format!("  hotline://pair?p={encoded}\n")).unwrap();
        assert_eq!(unwrapped["url"], "https://desk.example:9443");
        assert_eq!(
            payload_from_link("https://example.com").unwrap_err(),
            "Not a pairing link"
        );
        assert_eq!(
            payload_from_link("hotline://pair?p=%%%").unwrap_err(),
            "Link damaged, copy it again"
        );
        let not_json = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("[1]");
        for refused in [
            payload_from_link("https://example.com"),
            payload_from_link("hotline://pair?p=%%%"),
            payload_from_link(&format!("hotline://pair?p={not_json}")),
        ] {
            assert!(!refused.unwrap_err().contains("server"));
        }
        assert!(
            payload_from_link("hotline://pair?x=1")
                .unwrap_err()
                .contains("missing")
        );
    }

    #[test]
    fn ssh_output_yields_the_first_json_line_after_any_banner() {
        let output =
            "Welcome to grizzly\nLast login: today\n{\"v\":1,\"url\":\"https://d\"}\nwaiting…\n";
        assert_eq!(payload_from_output(output).unwrap()["v"], 1);
        assert!(payload_from_output("no json here\n{not json\n").is_none());
    }

    #[test]
    fn the_local_desk_comes_first_and_extra_desks_are_remote() {
        let desks = extra(Some(
            r#"[{"id":"lab","name":"Lab","origin":"http://127.0.0.1:9","token":"t"},{"id":"broken"}]"#,
        ));
        assert_eq!(desks.len(), 1);
        assert_eq!(desks[0]["kind"], "remote");
        assert_eq!(desks[0]["id"], "lab");
        assert_eq!(extra(Some("not json")), [] as [Value; 0]);
        assert_eq!(extra(None), [] as [Value; 0]);
        // An extra desk cannot pose as the local one.
        assert_eq!(
            extra(Some(
                r#"[{"id":"local","name":"x","origin":"o","token":"t"}]"#
            )),
            [] as [Value; 0]
        );
    }
}
