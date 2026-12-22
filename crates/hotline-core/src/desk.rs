//! The desk: the room, its vault and its log, standing behind the wire.
//!
//! The wire asks a [`RoomHandle`] for what it does not own — a session, a
//! secret, the models a key can reach — and the session room asks a
//! [`ProviderKeys`] for credentials. This is the one place those two seams
//! are joined to the real things, so the shell and the headless harness open
//! a desk the same way and get the same room.

use crate::contract::{
    Attachment, BackendChoice, CatalogModel, ChapterClose, ChapterSummary, ConfigChoice,
    Credential, CredentialKind, ImageSettings, ImagesStatus, LoginPrompt, LoginState, LoginStatus,
    SessionInfo, SkillEntry, StreamDelta,
};
use crate::driver::{HOTLINE_BACKEND_ID, acp};
use crate::log::{Log, StreamId};
use crate::mcp::{McpOAuth, McpServer};
use crate::models::Client;
use crate::providers::rig_login;
use crate::session::{ProviderAuth, ProviderKeys, Room};
use crate::vault::Vault;
use crate::wire::RoomHandle;
use crate::{room, skills};
use async_trait::async_trait;
pub(crate) use hotline_room::tls::install_crypto_provider;
use serde_json::json;
use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;
use tokio::sync::{broadcast, oneshot};
use tokio_util::sync::CancellationToken;

/// The vault's keys and the room's model settings, as one seam.
///
/// The driver builds `SessionInfo.models` from [`ProviderKeys`] alone and
/// has no log. Reading the filter and the preferred model here, each time,
/// is how a saved choice is in force on the next turn without a restart.
struct DeskCredentials {
    vault: Arc<Vault>,
    log: Log,
    budget: Arc<crate::voice::metering::Budget>,
}

impl ProviderKeys for DeskCredentials {
    fn provider_auth(&self) -> HashMap<String, crate::session::ProviderAuth> {
        Vault::provider_auth(&self.vault)
    }

    fn enabled_models(&self) -> HashMap<String, Vec<String>> {
        crate::models::enabled_models(&crate::room::settings(&self.log))
    }

    fn preferred_model(&self) -> Option<String> {
        crate::models::preferred_model(&crate::room::settings(&self.log))
    }

    fn model_metadata(&self) -> HashMap<String, CatalogModel> {
        self.vault.model_metadata()
    }

    fn account_models(&self) -> HashMap<String, Vec<String>> {
        self.vault.account_models()
    }

    fn efforts(&self, model_id: &str) -> Vec<String> {
        self.vault.efforts(model_id)
    }

    fn tiers(&self, model_id: &str) -> Vec<String> {
        self.vault.tiers(model_id)
    }

    fn web_search_keys(&self) -> crate::websearch::Keys {
        self.vault.web_search_keys()
    }

    fn budget(&self) -> Option<Arc<crate::voice::metering::Budget>> {
        Some(self.budget.clone())
    }

    fn account_auth(&self, account: &str) -> Option<(String, crate::session::ProviderAuth)> {
        self.vault.account_auth(account)
    }

    fn model_choices(&self) -> Option<Vec<crate::contract::ConfigChoice>> {
        Some(self.vault.model_choices())
    }
}

/// How far an in-flight device-code login has got. Lives only in this
/// process: a finished login stays queryable until Hotline exits.
enum LoginOutcome {
    Pending(CancellationToken),
    Done(Credential),
    Failed(String),
}

/// Why [`Desk::prepare_restart`] refused: work still holds the room. Any
/// other refusal is a failure, not a wait.
pub const TEAMMATES_WORKING: &str =
    "Teammates are still working. Wait for them to finish or stop their turns, then try again.";

/// Everything that runs behind one data directory.
pub struct Desk {
    voice: Arc<crate::voice::Calls>,
    pub log: Log,
    room: Arc<Room>,
    vault: Arc<Vault>,
    logins: Arc<Mutex<HashMap<String, LoginOutcome>>>,
    mcp_oauth: Arc<McpOAuth>,
}

impl Desk {
    /// Looks at each agent due a look, quietly, in the background
    /// (`driver/acp/models.rs`); the teammates at rest on one whose offer
    /// changed are drawn again with it.
    pub(crate) fn look_at_agents(&self) {
        let room = Arc::downgrade(&self.room);
        acp::models::refresh_in_background(self.log.root(), move |backend_id| {
            if let Some(room) = room.upgrade() {
                room.redraw_resting(backend_id);
            }
        });
    }

    /// Brings the models the desk knows up to date as it starts, and keeps
    /// them so while it stays open: what it kept of models.dev is read at
    /// once, then, in the background, a sweep ([`sweep_models`]) runs now
    /// and every [`SWEEP_EVERY`] after. With the `modelsDev` setting off the
    /// desk reads the build's snapshot alone and does not contact
    /// models.dev. Teammates at rest are drawn again when a sweep changed
    /// what their menus offer. Never waited on; a failure is a line in the
    /// log. The timer holds the room weakly and ends with it, and a second
    /// call on the same room starts no second one.
    pub(crate) fn refresh_models_in_background(&self) {
        let root = self.log.root().to_path_buf();
        let live = crate::room::models_dev(&self.log);
        {
            let mut backoff = unlisted_backoff();
            for (credential, _) in self.vault.accounts() {
                backoff.forget(&credential.id);
            }
        }
        if live {
            crate::models::live::load(&root);
        } else {
            crate::models::live::forget();
        }
        {
            let mut sweeping = SWEEPING.lock().unwrap_or_else(PoisonError::into_inner);
            sweeping.retain(|room| room.strong_count() > 0);
            if sweeping
                .iter()
                .any(|room| std::ptr::eq(room.as_ptr(), Arc::as_ptr(&self.room)))
            {
                return;
            }
            sweeping.push(Arc::downgrade(&self.room));
        }
        let vault = Arc::downgrade(&self.vault);
        let room = Arc::downgrade(&self.room);
        tokio::spawn(async move {
            let mut live = live;
            loop {
                let Some(held) = vault.upgrade() else {
                    return;
                };
                // A test build lists nothing on its own: no test may reach a
                // provider it did not stand up itself.
                let changed =
                    sweep_models(&root, live, &held, !cfg!(feature = "test-support")).await;
                drop(held);
                if changed && let Some(room) = room.upgrade() {
                    room.redraw_resting(HOTLINE_BACKEND_ID);
                }
                // A test build sweeps once, as the desk starts: a test on a
                // paused clock would otherwise sweep each time it idles.
                if cfg!(feature = "test-support") {
                    return;
                }
                tokio::time::sleep(SWEEP_EVERY).await;
                let Some(room) = room.upgrade() else {
                    return;
                };
                live = crate::room::models_dev(room.log());
            }
        });
    }

    /// What the vault holds for a web search provider, for a test to check
    /// that the key went to the vault and nowhere else.
    #[cfg(test)]
    pub(crate) fn saved_web_search_key(
        &self,
        provider: crate::contract::WebSearchProvider,
    ) -> Option<String> {
        self.vault.web_search_key(provider).unwrap()
    }

    /// A desk over a room a test made, on scripted agents.
    #[cfg(test)]
    pub(crate) fn with_room(log: Log, room: Arc<Room>) -> Desk {
        let vault = Arc::new(Vault::open(log.root(), log.clone()).unwrap());
        Desk {
            voice: crate::voice::Calls::new(
                log.clone(),
                crate::voice::room::RoomSide::new(Arc::downgrade(&room), vault.clone()),
                None,
            ),
            log,
            room,
            mcp_oauth: Arc::new(McpOAuth::new(vault.clone())),
            vault,
            logins: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// What the wire drives beside this desk: its calls and its links. The
    /// Remote is opened over the desk, so whoever opens it adds it.
    pub fn parts(&self) -> crate::wire::Parts {
        crate::wire::Parts {
            sessions: Arc::downgrade(&self.room),
            voice: Some(self.voice.clone()),
            remote: Weak::new(),
            links: Some(self.room.links()),
        }
    }

    /// Opens the log, the vault and the room over one data directory.
    /// Puts the desktop app's browser in the room, for teammates with no
    /// computer, and names the desk's own ports its guard never opens.
    pub fn install_browser(
        &self,
        browser: Arc<dyn crate::browser::DeskBrowser>,
        never_ports: &[u16],
    ) {
        self.room.install_browser(browser, never_ports);
    }

    /// The desk shares no cookies: a server's (`Room::share_no_cookies`).
    pub fn share_no_cookies(&self) {
        self.room.share_no_cookies();
    }

    /// The guard the app's browser asks before every top-level load.
    pub fn browser_gate(&self) -> Arc<crate::browser::Gate> {
        self.room.browser_gate()
    }

    /// A page's passkey call in a teammate's desk browser, answered with the
    /// teammate's own passkey, or the refusal the page hears.
    pub async fn browser_passkey(
        &self,
        persona_id: &str,
        request: &crate::browser::authenticator::Request,
    ) -> Result<serde_json::Value, crate::browser::authenticator::Refusal> {
        self.room.browser_passkey(persona_id, request).await
    }

    /// A teammate's desk browser as the pane's bar shows it.
    pub fn browser_now(&self, persona_id: &str) -> Option<crate::contract::BrowserView> {
        self.room.browser_view(persona_id)
    }

    /// The person takes a teammate's desk browser over from its pane, or
    /// hands it back, as `browser.take_over` and `browser.hand_back` do.
    pub async fn take_browser(&self, persona_id: &str, taken: bool) -> Result<(), String> {
        self.room.browser_take(persona_id, taken).await
    }

    /// The person typed an address into a teammate's desk browser bar: a
    /// local one is allowed for that teammate, no card, but the desk's own
    /// ports.
    pub async fn browser_person_opens(
        &self,
        persona_id: &str,
        url: &url::Url,
    ) -> Result<(), String> {
        self.room.browser_person_opens(persona_id, url).await
    }

    /// The person moved a teammate's desk browser from its pane.
    pub async fn browser_person_moved(&self, persona_id: &str) {
        self.room.browser_person_moved(persona_id).await;
    }

    pub fn open(root: &Path) -> io::Result<Desk> {
        Self::open_with_store(root, crate::vault::default_store())
    }

    /// Open against an explicitly supplied credential backend.
    pub fn open_with_store(
        root: &Path,
        store: Arc<dyn crate::credentials::SecretStore>,
    ) -> io::Result<Desk> {
        Self::open_with_voice_services(root, store, None)
    }

    /// Open with supplied speech and dispatcher seams; None resolves the vault.
    pub fn open_with_voice_services(
        root: &Path,
        store: Arc<dyn crate::credentials::SecretStore>,
        services: Option<crate::voice::Services>,
    ) -> io::Result<Desk> {
        Self::open_inner(
            root,
            store,
            services,
            hotline_voice::speech::local::catalogue(),
            acp::Bounds::default(),
        )
    }

    /// Open giving the ACP driver these bounds on its waits, for a harness
    /// whose agent never answers, or whose permission card nobody does, and
    /// should not take a minute, or ten, to say so.
    pub fn open_with_acp_bounds(
        root: &Path,
        store: Arc<dyn crate::credentials::SecretStore>,
        bounds: crate::driver::acp::Bounds,
    ) -> io::Result<Desk> {
        Self::open_inner(
            root,
            store,
            None,
            hotline_voice::speech::local::catalogue(),
            bounds,
        )
    }

    /// Open offering these speech models for download in place of Hotline's
    /// own, for a harness that serves small ones itself.
    pub fn open_with_speech_models(
        root: &Path,
        store: Arc<dyn crate::credentials::SecretStore>,
        models: Vec<hotline_voice::speech::local::Model>,
    ) -> io::Result<Desk> {
        Self::open_inner(root, store, None, models, acp::Bounds::default())
    }

    fn open_inner(
        root: &Path,
        store: Arc<dyn crate::credentials::SecretStore>,
        services: Option<crate::voice::Services>,
        models: Vec<hotline_voice::speech::local::Model>,
        acp_bounds: crate::driver::acp::Bounds,
    ) -> io::Result<Desk> {
        install_crypto_provider();
        let log = Log::open(root);
        // A restored desk in a Space reads the Space's values before
        // anything else reads the room: a backup carries the room's copy of
        // them, never the member list they come from.
        if let Err(error) = crate::remote::space_settings::rebuild_room_copy(&log) {
            eprintln!("[space] this desk's copy of its Space's settings was not rebuilt: {error}");
        }
        log.migrate_backend_id()?;
        log.migrate_grok_build()?;
        // A desk from before the lead, with one teammate, gets that one as
        // its lead here, by the rule creating and deleting follow.
        room::settle_lead(&log).map_err(io::Error::other)?;
        // A face kept before poses gets its eyes-shut picture now, before the
        // room has a writer of its own. One that cannot is only still.
        if let Err(error) = crate::session::avatar::give_faces_their_poses(&log) {
            eprintln!("Faces were not given their poses: {error}");
        }
        let vault = Arc::new(Vault::open_with_store(root, log.clone(), store.clone())?);
        // One budget for the desk: voice, the call assistant and teammates'
        // turns all reserve through it, so none can spend what another did.
        let budget = Arc::new(crate::voice::metering::Budget::open(log.clone()));
        let keys = Arc::new(DeskCredentials {
            vault: vault.clone(),
            log: log.clone(),
            budget: budget.clone(),
        });
        let room = Room::new_with_mcp(log.clone(), keys, vault.clone(), store, acp_bounds);
        let mcp_oauth = Arc::new(McpOAuth::new(vault.clone()));
        let room_for_oauth = Arc::downgrade(&room);
        mcp_oauth.set_on_complete(Arc::new(move || {
            let Some(room) = room_for_oauth.upgrade() else {
                return;
            };
            tokio::spawn(async move { room.signed_in_to_mcp().await });
        }));
        let voice = crate::voice::Calls::with_models(
            log.clone(),
            crate::voice::room::RoomSide::new(Arc::downgrade(&room), vault.clone()),
            services,
            models,
            budget,
        );
        room.set_voice(&voice);
        Ok(Desk {
            voice,
            log,
            room,
            vault,
            logins: Arc::new(Mutex::new(HashMap::new())),
            mcp_oauth,
        })
    }

    /// Stops for a restart: refuses new work, keeps the person's waiting lines
    /// for the next start, lets running turns finish within `drain`, and
    /// stops and marks the rest. See `session::stopping`.
    pub async fn stop_for_restart(&self, drain: std::time::Duration) -> crate::session::Stopped {
        self.room.stop_for_restart(drain).await
    }

    /// Hold through installation and restart; release on failure to allow work again.
    /// Refused with [`TEAMMATES_WORKING`] while work holds the room, which a
    /// caller that waits for the room to go idle tries again.
    pub fn prepare_restart(&self) -> Result<tokio::sync::OwnedRwLockWriteGuard<()>, String> {
        self.room.prepare_restart()
    }

    fn mcp_server(&self, server_id: &str) -> Result<McpServer, String> {
        crate::mcp::servers(&crate::room::settings(&self.log))
            .into_iter()
            .find(|server| server.id == server_id)
            .ok_or_else(|| format!("There is no MCP server named {server_id}."))
    }

    fn logins(&self) -> std::sync::MutexGuard<'_, HashMap<String, LoginOutcome>> {
        self.logins.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn login_error(&self, login_id: &str) -> String {
        match self.logins().get(login_id) {
            Some(LoginOutcome::Failed(error)) => error.clone(),
            _ => "Sign-in failed before a code arrived.".to_string(),
        }
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        for outcome in self.logins().values() {
            if let LoginOutcome::Pending(cancel) = outcome {
                cancel.cancel();
            }
        }
    }
}

#[async_trait]
impl RoomHandle for Desk {
    fn images_status(&self) -> ImagesStatus {
        let settings = match room::try_settings(&self.log) {
            Ok(settings) => settings,
            Err(error) => {
                return ImagesStatus {
                    available: false,
                    unavailable: Some(error.clone()),
                    provider: None,
                    model: None,
                    spending: None,
                    spending_unavailable: Some(error),
                };
            }
        };
        let description = room::normalize_setting("images", &settings["images"])
            .and_then(|value| {
                serde_json::from_value::<ImageSettings>(value)
                    .map_err(|_| "This desk's image settings could not be read.".to_string())
            })
            .and_then(|settings| crate::imagegen::describe(&self.vault, &settings));
        let summary = room::normalize_setting("spending", &settings["spending"])
            .and_then(|_| self.room.spending_summary());
        let (spending, spending_unavailable) = match summary {
            Ok(summary) => (Some(summary), None),
            Err(error) => (None, Some(error)),
        };
        match description {
            Ok(image) => ImagesStatus {
                available: true,
                unavailable: None,
                provider: Some(image.provider_id),
                model: Some(image.model_id),
                spending,
                spending_unavailable,
            },
            Err(unavailable) => ImagesStatus {
                available: false,
                unavailable: Some(unavailable),
                provider: None,
                model: None,
                spending,
                spending_unavailable,
            },
        }
    }

    async fn generate_avatar(&self, persona_id: &str) -> Result<(), String> {
        self.room.generate_avatar(persona_id).await.map(|_| ())
    }

    async fn capability_options(&self) -> Result<crate::contract::CapabilityOptions, String> {
        Ok(crate::capabilities::options(
            &self.vault,
            &self.log,
            self.room.spending_summary(),
            &self.voice.budget(),
        )
        .await)
    }

    fn federation_roster_entries(&self, desk_id: &str) -> Vec<crate::contract::LinkedTeammate> {
        self.room.federation_roster_entries(desk_id)
    }

    fn link_side(&self, desk_id: &str) -> Option<crate::contract::LinkSide> {
        self.room.link_side(desk_id)
    }

    fn federation_roster(
        &self,
        desk_id: &str,
        teammates: Vec<crate::contract::LinkedTeammate>,
        features: Vec<String>,
        comms: Option<crate::contract::LinkSide>,
    ) -> Result<(), String> {
        self.room
            .federation_roster(desk_id, teammates, features, comms)
    }

    fn federation_reach(
        &self,
        desk_id: &str,
        reach: crate::contract::LinkReach,
    ) -> Result<(), String> {
        self.room.federation_reach(desk_id, reach)
    }

    async fn apply_space_comms(&self) {
        let on = self.room.space_comms_on();
        self.room.apply_space_comms(on).await;
    }

    async fn federation_deliver(
        &self,
        desk_id: &str,
        delivery: crate::contract::LinkedDelivery,
    ) -> Result<serde_json::Value, String> {
        self.room.federation_deliver(desk_id, delivery).await
    }

    async fn bind_link(
        &self,
        desk_id: &str,
        key: &str,
        space: &crate::spaces::Space,
        ended: &CancellationToken,
    ) -> Result<(), String> {
        self.room.bind_link(desk_id, key, space, ended).await
    }

    async fn unlinked(&self, desk_id: &str) -> Result<(), String> {
        self.room.unlinked(desk_id).await
    }

    async fn unlinked_by(&self, desk_id: &str, key: &str) -> Result<(), String> {
        if self
            .room
            .unlinked_if(desk_id, |old| {
                old.is_some_and(|r| r.key.as_deref() == Some(key))
            })
            .await?
        {
            Ok(())
        } else {
            Err(crate::linked::UNLINK_FIRST.into())
        }
    }

    async fn unlinked_if_still(
        &self,
        desk_id: &str,
        key: Option<&str>,
        admission: Option<&str>,
    ) -> Result<bool, String> {
        let still = |record: Option<&crate::linked::Record>| {
            record.is_some_and(|record| {
                record.key.as_deref() == key && record.admission.as_deref() == admission
            })
        };
        self.room.unlinked_if(desk_id, still).await
    }

    async fn agent_auth_start(
        &self,
        persona_id: &str,
        method_id: &str,
        owner: tokio_util::sync::CancellationToken,
    ) -> Result<String, String> {
        self.room
            .agent_auth_start(persona_id, method_id, owner)
            .await
    }
    fn agent_auth_poll(
        &self,
        persona_id: &str,
        id: &str,
    ) -> Result<crate::wire::AuthStatus, String> {
        self.room.agent_auth_poll(persona_id, id)
    }
    fn agent_auth_input(&self, persona_id: &str, id: &str, input: &str) -> Result<(), String> {
        self.room.agent_auth_input(persona_id, id, input)
    }
    fn agent_auth_cancel(&self, persona_id: &str, id: &str) -> Result<(), String> {
        self.room.agent_auth_cancel(persona_id, id)
    }

    /// Once the agent is signed in, the teammates at rest on it are drawn
    /// again with what it now offers.
    fn backend_auth_start(
        &self,
        backend_id: &str,
        size: (Option<u16>, Option<u16>),
        from: crate::wire::SigningFrom,
        owner: tokio_util::sync::CancellationToken,
    ) -> Result<String, String> {
        let room = Arc::downgrade(&self.room);
        let landed = backend_id.to_string();
        let size = acp::signin::terminal_size(size);
        acp::signin::start(self.log.root(), backend_id, size, from, owner, move || {
            if let Some(room) = room.upgrade() {
                room.redraw_resting(&landed);
            }
        })
    }
    fn backend_auth_poll(
        &self,
        backend_id: &str,
        id: &str,
    ) -> Result<crate::wire::AuthStatus, String> {
        acp::signin::poll(backend_id, id)
    }
    fn backend_auth_input(&self, backend_id: &str, id: &str, input: &str) -> Result<(), String> {
        acp::signin::input(backend_id, id, input)
    }
    fn backend_auth_return(
        &self,
        backend_id: &str,
        id: &str,
        callback_url: &str,
    ) -> Result<(), String> {
        acp::signin::returned(backend_id, id, callback_url)
    }
    fn backend_auth_cancel(&self, backend_id: &str, id: &str) -> Result<(), String> {
        acp::signin::cancel(backend_id, id)
    }

    fn protect_mcp_settings(&self, value: &serde_json::Value) -> Result<serde_json::Value, String> {
        self.vault
            .protect_mcp_settings(value)
            .map_err(|error| error.to_string())
    }

    fn policy_update_lock(&self) -> Arc<tokio::sync::Mutex<()>> {
        self.room.policy_update_lock()
    }

    /// A client's start, for a person waiting on it (the window's send or
    /// Start, a phone's message, a call's handoff): a refusal is said in the
    /// conversation too.
    async fn start(&self, persona_id: &str) -> Result<SessionInfo, String> {
        self.room.start_for_person(persona_id).await
    }

    fn stop(&self, persona_id: &str) -> Result<(), String> {
        self.room.stop(persona_id)
    }

    fn process_stop(&self, persona_id: &str, id: &str) -> Result<(), String> {
        self.room.process_stop(persona_id, id)
    }

    fn plan_refresh(&self, persona_id: &str) -> Result<(), String> {
        self.room.refresh_plan(persona_id)
    }

    fn process_output(
        &self,
        persona_id: &str,
        id: &str,
    ) -> Result<crate::contract::ProcessOutput, String> {
        self.room.process_output(persona_id, id)
    }

    async fn retry(&self, persona_id: &str) -> Result<(), String> {
        self.room.retry(persona_id).await
    }

    fn invalidate(&self, persona_id: &str) -> Result<(), String> {
        self.room.invalidate(persona_id)
    }

    fn invalidate_all(&self) -> Result<(), String> {
        self.room.invalidate_all()
    }

    async fn reattach(&self, persona_id: &str) -> Result<(), String> {
        self.room.reattach(persona_id).await
    }

    async fn reattach_soon(&self, persona_id: &str) -> Result<(), String> {
        self.room.reattach_soon(persona_id).await
    }

    async fn reattach_all(&self) -> Result<(), String> {
        self.room.reattach_all().await
    }

    fn agent_switch_begin(
        &self,
        persona_id: &str,
        previous: &crate::contract::Persona,
        backend_id: &str,
    ) -> u64 {
        self.room
            .agent_switch_begin(persona_id, previous, backend_id)
    }

    async fn agent_switch(&self, persona_id: &str, token: u64) -> Result<(), String> {
        self.room.agent_switch_soon(persona_id, token).await
    }

    fn agent_switch_refused(&self, persona_id: &str, backend_id: &str, kind: &str, said: &str) {
        self.room
            .agent_switch_refused(persona_id, backend_id, kind, said);
    }

    async fn prompt(
        &self,
        persona_id: &str,
        text: &str,
        reply_to: Option<String>,
        attachments: Option<Vec<Attachment>>,
    ) -> Result<(), String> {
        self.room
            .prompt(persona_id, text, reply_to, attachments)
            .await
    }

    async fn prompt_about(
        &self,
        persona_id: &str,
        text: &str,
        reply_to: Option<String>,
        about_item: Option<String>,
        attachments: Option<Vec<Attachment>>,
    ) -> Result<(), String> {
        self.room
            .prompt_about(persona_id, text, reply_to, about_item, attachments)
            .await
    }

    /// The desk is the person: a chapter closed from the window was asked for
    /// by the user, never by the agent.
    async fn start_fresh_chapter(&self, persona_id: &str) -> Result<ChapterSummary, String> {
        self.room
            .start_fresh_chapter(persona_id, ChapterClose::User)
            .await
    }

    async fn resume_chapter(&self, persona_id: &str) -> Result<ChapterSummary, String> {
        self.room.resume_chapter(persona_id).await
    }

    fn cancel(&self, persona_id: &str) -> Result<(), String> {
        self.room.cancel(persona_id)
    }

    fn interrupt(&self, persona_id: &str) -> Result<(), String> {
        self.room.interrupt(persona_id)
    }

    async fn set_model(&self, persona_id: &str, model_id: &str) -> Result<SessionInfo, String> {
        self.room.set_model(persona_id, model_id).await
    }

    async fn set_mode(&self, persona_id: &str, mode_id: &str) -> Result<SessionInfo, String> {
        self.room.set_mode(persona_id, mode_id).await
    }

    async fn set_config(
        &self,
        persona_id: &str,
        config_id: &str,
        value: &str,
    ) -> Result<SessionInfo, String> {
        self.room.set_config(persona_id, config_id, value).await
    }

    fn models_efforts(&self, model_id: &str) -> crate::contract::EffortChoices {
        crate::models::effort_choices_with_default(self.vault.efforts(model_id))
    }

    fn models_tiers(&self, model_id: &str) -> Vec<String> {
        self.vault.tiers(model_id)
    }

    async fn answer_permission(
        &self,
        persona_id: &str,
        request_id: &str,
        option_id: &str,
    ) -> Result<(), String> {
        self.room
            .answer_permission(persona_id, request_id, option_id)
            .await
    }

    fn answer_human(
        &self,
        persona_id: &str,
        action_id: &str,
        status: crate::contract::HumanAnswer,
        note: Option<String>,
    ) -> Result<(), String> {
        self.room.answer_human(persona_id, action_id, status, note)
    }

    fn stop_exchange(&self, a: &str, b: &str) -> Result<(), String> {
        self.room.stop_exchange(a, b)
    }

    fn resume_exchange(&self, a: &str, b: &str) -> Result<(), String> {
        self.room.resume_exchange(a, b)
    }

    fn answer_quiet_pause(&self, persona_id: &str, keep_going: bool) -> Result<(), String> {
        self.room.answer_quiet_pause(persona_id, keep_going)
    }

    fn info(&self, persona_id: &str) -> SessionInfo {
        self.room.info(persona_id)
    }

    fn launched_mode(&self, persona_id: &str) -> Option<String> {
        self.room.launched_mode(persona_id)
    }

    fn subscribe_info(&self) -> broadcast::Receiver<SessionInfo> {
        self.room.subscribe_info()
    }

    fn drawing(&self, persona_id: &str) -> bool {
        self.room.drawing(persona_id)
    }

    fn plan_of(&self, backend_id: &str) -> Option<crate::contract::PlanUsage> {
        self.room.plan_of(backend_id)
    }

    fn backend_offer(&self, backend_id: &str) -> Option<crate::contract::BackendOffer> {
        (backend_id != HOTLINE_BACKEND_ID)
            .then(|| acp::models::offer(self.log.root(), backend_id))
            .flatten()
    }

    fn subagents(&self, persona_id: &str) -> Vec<crate::contract::RunningSubagent> {
        self.room.subagents(persona_id)
    }

    fn thread_working(&self, thread: &crate::contract::ThreadId) -> bool {
        self.room.work_thread_working(thread)
    }

    fn sides(&self, persona_id: &str) -> Vec<crate::contract::RunningSide> {
        self.room.sides(persona_id)
    }

    fn working_jobs(&self, persona_id: &str) -> Vec<String> {
        self.room.working_jobs(persona_id)
    }

    fn working_calls(&self, persona_id: &str) -> Vec<String> {
        self.room.working_calls(persona_id)
    }

    fn threads_waiting(&self, persona_id: &str) -> bool {
        self.room.threads_waiting(persona_id)
    }

    fn asides_unheard(&self, persona_id: &str) -> usize {
        self.room.asides_unheard(persona_id)
    }

    fn asides_unseen(&self, persona_id: &str) -> usize {
        self.room.asides_unseen(persona_id)
    }

    fn asides_seen(&self, persona_id: &str) -> Result<(), String> {
        self.room.mark_asides_seen(persona_id)
    }

    fn loops_dismiss(
        &self,
        persona_id: &str,
        id: &str,
    ) -> Result<crate::contract::OpenLoop, String> {
        self.room.dismiss_loop(persona_id, id)
    }

    fn inbox_unread(&self, persona_id: &str) -> usize {
        self.room.inbox_unread(persona_id)
    }

    async fn side_loop_in(&self, side_id: &str, persona_id: &str) -> Result<(), String> {
        self.room.loop_in(side_id, persona_id).await
    }

    async fn side_start(
        &self,
        persona_id: &str,
        text: &str,
    ) -> Result<crate::contract::SideThreadSummary, String> {
        self.room.start_side(persona_id, text).await
    }

    async fn side_prompt(
        &self,
        side_id: &str,
        text: &str,
        reply_to: Option<String>,
        attachments: Option<Vec<crate::contract::Attachment>>,
    ) -> Result<(), String> {
        self.room
            .prompt_side_replying(side_id, text, reply_to, attachments)
            .await
    }

    fn side_cancel(&self, side_id: &str) -> Result<(), String> {
        self.room.cancel_side(side_id)
    }

    fn side_interrupt(&self, side_id: &str) -> Result<(), String> {
        self.room.interrupt_side(side_id)
    }

    async fn job_prompt(
        &self,
        job_id: &str,
        text: &str,
        attachments: Option<Vec<crate::contract::Attachment>>,
    ) -> Result<(), String> {
        self.room.prompt_job(job_id, text, attachments).await
    }

    fn job_cancel(&self, job_id: &str) -> Result<(), String> {
        self.room.cancel_job_turn(job_id)
    }

    fn run_cancel(&self, run_id: &str) -> Result<(), String> {
        self.room.stop_run(run_id)
    }

    async fn job_answer_permission(
        &self,
        job_id: &str,
        request_id: &str,
        option_id: &str,
    ) -> Result<(), String> {
        self.room
            .answer_job_permission(job_id, request_id, option_id)
    }

    fn side_archive(&self, side_id: &str) -> Result<(), String> {
        self.room
            .archive_side(side_id, crate::contract::SideEnd::Person, None)
    }

    fn side_park(&self, side_id: &str) -> Result<(), String> {
        self.room.park_side_thread(side_id)
    }

    async fn side_continue(
        &self,
        side_id: &str,
    ) -> Result<crate::contract::SideThreadSummary, String> {
        self.room.continue_side(side_id).await
    }

    fn side_list(&self, persona_id: &str) -> Vec<crate::contract::SideThreadSummary> {
        self.room.side_threads(persona_id)
    }

    async fn side_answer_permission(
        &self,
        side_id: &str,
        request_id: &str,
        option_id: &str,
    ) -> Result<(), String> {
        self.room
            .answer_side_permission(side_id, request_id, option_id)
            .await
    }

    fn subscribe_deltas(&self) -> broadcast::Receiver<StreamDelta> {
        self.room.subscribe_deltas()
    }

    async fn credential_create(
        &self,
        provider_id: &str,
        label: &str,
        secret: &str,
    ) -> Result<Credential, String> {
        let wiring = crate::models::wiring(provider_id)
            .ok_or_else(|| format!("Unknown provider {provider_id}."))?;
        if wiring.client == Client::CustomOpenAi {
            return Err("Use the custom connection form to choose its URL and API.".into());
        }
        if !wiring.credential_kinds.contains(&CredentialKind::ApiKey) {
            return Err(format!("{provider_id} does not accept an API key."));
        }
        if secret.trim().is_empty() {
            return Err("Enter an API key.".into());
        }
        // A key its provider refuses fails every turn, so it is not kept.
        if crate::providers::discovery::key_refused(wiring.client, secret.trim()).await {
            return Err("The provider refused this key. Check it and add it again.".into());
        }
        self.vault
            .create(provider_id, label, secret.trim())
            .map_err(|error| error.to_string())
    }

    fn credential_revoke(&self, id: &str) -> Result<(), String> {
        self.vault.revoke(id).map_err(|error| error.to_string())
    }

    fn credential_rename(&self, id: &str, label: &str) -> Result<Credential, String> {
        self.vault
            .rename(id, label)
            .map_err(|error| error.to_string())
    }

    async fn credential_delete(&self, id: &str) -> Result<(), String> {
        crate::providers::rig_login::revoke::delete(&self.vault, id)
            .await
            .map_err(|error| error.to_string())
    }

    async fn credential_login(&self, provider_id: &str) -> Result<LoginPrompt, String> {
        if let Some(message) = crate::models::login_refusal(provider_id) {
            return Err(message);
        }
        let wiring = crate::models::wiring(provider_id)
            .ok_or_else(|| format!("{provider_id} is not a provider Hotline Agent can use."))?;
        let label = crate::models::catalog()
            .providers
            .get(wiring.id)
            .map_or_else(|| wiring.id.to_string(), |entry| entry.name.clone());
        let (id, token_dir) = self
            .vault
            .begin_login()
            .map_err(|error| error.to_string())?;
        let tokens = self.vault.login_tokens(&id);
        let cancel = CancellationToken::new();
        self.logins()
            .insert(id.clone(), LoginOutcome::Pending(cancel.clone()));
        let (prompt_tx, prompt_rx) = oneshot::channel();
        let prompt_tx = Arc::new(Mutex::new(Some(prompt_tx)));
        let login_id = id.clone();
        let emit = move |user_code: String, verification_uri: String| {
            let tx = prompt_tx
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(tx) = tx {
                let _ = tx.send(LoginPrompt {
                    login_id: login_id.clone(),
                    user_code,
                    verification_uri,
                });
            }
        };
        let vault = self.vault.clone();
        let logins = self.logins.clone();
        let task_id = id.clone();
        let provider_id = provider_id.to_string();
        let log = self.log.clone();
        let mut task = tokio::spawn(async move {
            let authorize = async {
                match wiring.client {
                    Client::ChatGpt => rig_login::chatgpt_sign_in(&token_dir, move |prompt| {
                        emit(prompt.user_code, prompt.verification_uri);
                    })
                    .await
                    .map(drop),
                    Client::Copilot => rig_login::copilot_sign_in(&token_dir, move |prompt| {
                        emit(prompt.user_code, prompt.verification_uri);
                    })
                    .await
                    .map(drop),
                    Client::OpenRouter => crate::providers::openrouter_login(&tokens, emit).await,
                    Client::XAi => crate::providers::xai::login(&tokens, emit).await,
                    _ => Err(format!("{provider_id} does not support sign-in.")),
                }
            };
            let result = tokio::select! {
                biased;
                () = cancel.cancelled() => Err("Sign-in cancelled.".to_string()),
                result = tokio::time::timeout(Duration::from_mins(10), authorize) =>
                    result.unwrap_or_else(|_| Err("Sign-in timed out. Try again.".to_string())),
            };
            // A ChatGPT sign-in's own list is read before it is reported
            // done, so the first picker after it is never the bundled one.
            let listed = match (&result, wiring.client) {
                (Ok(()), Client::ChatGpt) => sign_in_listing(&token_dir).await,
                _ => None,
            };
            let recorded = record_login(vault, logins, task_id, provider_id, label, result, listed);
            if recorded && wiring.client == Client::Copilot {
                store_copilot_account_models(&token_dir, &log).await;
            }
        });
        tokio::select! {
            biased;
            prompt = prompt_rx => if let Ok(prompt) = prompt { Ok(prompt) } else {
                let _ = (&mut task).await;
                Err(self.login_error(&id))
            },
            _ = &mut task => Err(self.login_error(&id)),
            () = tokio::time::sleep(Duration::from_secs(30)) => {
                self.credential_login_cancel(&id)?;
                Err("Timed out waiting for sign-in instructions.".to_string())
            }
        }
    }

    fn credential_login_cancel(&self, login_id: &str) -> Result<(), String> {
        let mut logins = self.logins();
        let outcome = logins
            .get_mut(login_id)
            .ok_or_else(|| format!("There is no login {login_id}."))?;
        if let LoginOutcome::Pending(cancel) = outcome {
            cancel.cancel();
            *outcome = LoginOutcome::Failed("Sign-in cancelled.".into());
        }
        Ok(())
    }

    async fn credential_connect_local(&self, base_url: &str) -> Result<Credential, String> {
        let base_url = crate::providers::ollama_url(base_url)?;
        let ids = crate::providers::ollama_models(&base_url, "").await?;
        self.vault
            .connect_local(&base_url, &ids)
            .map_err(|error| error.to_string())
    }

    fn credential_custom_save(
        &self,
        id: Option<&str>,
        draft: crate::contract::CustomProviderDraft,
    ) -> Result<Credential, String> {
        let draft = crate::providers::custom::validate(draft)?;
        self.vault
            .save_custom(id, draft)
            .map_err(|error| error.to_string())
    }

    async fn credential_custom_models(
        &self,
        id: Option<&str>,
        base_url: &str,
        secret: Option<&str>,
    ) -> Result<Vec<String>, String> {
        let base_url = crate::providers::custom::server_url(base_url)?;
        let key = self
            .vault
            .custom_key(id, &base_url, secret)
            .map_err(|error| error.to_string())?;
        crate::providers::custom::discover(&base_url, key.as_deref()).await
    }

    fn login_status(&self, login_id: &str) -> Result<LoginStatus, String> {
        match self.logins().get(login_id) {
            Some(LoginOutcome::Pending(_)) => Ok(LoginStatus {
                state: LoginState::Pending,
                credential: None,
                error: None,
            }),
            Some(LoginOutcome::Done(credential)) => Ok(LoginStatus {
                state: LoginState::Done,
                credential: Some(credential.clone()),
                error: None,
            }),
            Some(LoginOutcome::Failed(error)) => Ok(LoginStatus {
                state: LoginState::Failed,
                credential: None,
                error: Some(error.clone()),
            }),
            None => Err(format!("There is no login {login_id}.")),
        }
    }

    /// Built-ins first, then the gateway and the person's own folder with
    /// their invalid entries named, then the teammate's own — the ones
    /// Hotline copied there are the grant, so they are not listed twice.
    fn skills(&self, persona_id: Option<&str>) -> Result<Vec<SkillEntry>, String> {
        let mut entries = skills::builtin_entries();
        entries.extend(
            skills::Offering::from_settings(self.log.root(), &room::settings(&self.log)).entries(),
        );
        if let Some(persona_id) = persona_id {
            let persona = room::roster(&self.log)
                .into_iter()
                .find(|persona| persona.id == persona_id)
                .ok_or_else(|| "There is no such teammate on this desk.".to_string())?;
            // Read only from the directory the person chose: a workspace
            // that is now a link or another directory lists nothing.
            if crate::session::moved_workspace(&persona, &persona.cwd).is_none() {
                let cwd = Path::new(&persona.cwd);
                let identity = crate::session::bound_identity(&persona);
                entries.extend(skills::read_workspace(cwd, identity, true));
                entries.extend(skills::computer_entry(cwd, identity));
            }
        }
        Ok(entries)
    }

    fn harness_updates(&self) -> crate::contract::HarnessUpdates {
        self.room.harness_updates()
    }

    async fn harness_updates_check(&self) -> crate::contract::HarnessUpdates {
        self.room.harness_updates_check().await
    }

    async fn harness_update(
        &self,
        backend_id: &str,
    ) -> Result<crate::contract::HarnessUpdate, String> {
        self.room.harness_update(backend_id).await
    }

    /// Hotline Agent first, then whatever the ACP catalogue and the PATH say,
    /// each with the models it last reported here.
    async fn backends(&self) -> Vec<BackendChoice> {
        let mut choices = vec![hotline_backend_choice()];
        let root = self.log.root();
        self.look_at_agents();
        let listing = acp::models::Listing::read(root);
        for backend in acp::registry::backends(root).await {
            choices.push(BackendChoice {
                models: listing.models(&backend.id),
                modes: listing.modes(&backend.id),
                sign_in: listing.needs_sign_in(&backend.id).then_some(true),
                checking: listing.first_look_under_way(&backend).then_some(true),
                installed: backend.installed.then_some(true),
                id: backend.id,
                name: backend.name,
                description: backend.description,
                unavailable: backend.unavailable,
                link: backend.link,
            });
        }
        choices
    }

    async fn backend(&self, backend_id: &str) -> Option<BackendChoice> {
        if backend_id == HOTLINE_BACKEND_ID {
            return Some(hotline_backend_choice());
        }
        let root = self.log.root();
        acp::registry::refresh_in_background(root);
        let backend = acp::registry::known(root, backend_id)?;
        // `backends()` lists canonical ids only (aliases like "cursor" are not rows).
        if backend.id != backend_id {
            return None;
        }
        let listing = acp::models::Listing::read(root);
        Some(BackendChoice {
            models: listing.models(&backend.id),
            modes: listing.modes(&backend.id),
            sign_in: listing.needs_sign_in(&backend.id).then_some(true),
            checking: listing.first_look_under_way(&backend).then_some(true),
            installed: backend.installed.then_some(true),
            id: backend.id,
            name: backend.name,
            description: backend.description,
            unavailable: backend.unavailable,
            link: backend.link,
        })
    }

    fn credentials(&self) -> Vec<Credential> {
        self.vault.list()
    }

    async fn mcp_auth_start(&self, server_id: &str) -> Result<serde_json::Value, String> {
        let server = self.mcp_server(server_id)?;
        self.mcp_oauth.start(&server).await
    }

    async fn mcp_auth_callback(
        &self,
        login_id: &str,
        callback_url: &str,
    ) -> Result<serde_json::Value, String> {
        self.mcp_oauth.complete(login_id, callback_url).await
    }

    async fn mcp_auth_status(&self, server_id: &str) -> Result<serde_json::Value, String> {
        let server = self.mcp_server(server_id)?;
        self.mcp_oauth.status(&server).await
    }

    async fn mcp_auth_sign_out(&self, server_id: &str) -> Result<(), String> {
        let server = self.mcp_server(server_id)?;
        self.mcp_oauth.sign_out(&server).await
    }

    /// The server may not be in settings yet: the window saves the token
    /// first so the settings write that follows reattaches with it.
    fn mcp_secret_set(&self, server_id: &str, url: &str, secret: &str) -> Result<(), String> {
        if server_id.is_empty() || url.is_empty() || secret.is_empty() {
            return Err("A saved MCP token needs a server id, a URL and the token.".to_string());
        }
        self.vault
            .set_mcp_secret(server_id, url, secret)
            .map_err(|error| format!("could not save the MCP token: {error}"))
    }

    fn models(&self) -> Vec<ConfigChoice> {
        self.vault.model_choices()
    }

    fn models_catalog(
        &self,
        provider_id: &str,
    ) -> Result<Vec<crate::contract::CatalogModel>, String> {
        if crate::models::wiring(provider_id).is_none() {
            return Err(format!(
                "{provider_id} is not a provider Hotline Agent can use."
            ));
        }
        let mut models = crate::models::catalog_models(
            provider_id,
            &crate::models::enabled_models(&crate::room::settings(&self.log)),
            self.vault
                .account_models()
                .get(provider_id)
                .map(Vec::as_slice),
        );
        let metadata = self.vault.model_metadata();
        for model in &mut models {
            if let Some(resolved) = metadata.get(&format!("{provider_id}/{}", model.id)) {
                let enabled = model.enabled;
                *model = resolved.clone();
                model.enabled = enabled;
            }
        }
        Ok(models)
    }

    fn models_manual_set(
        &self,
        provider_id: &str,
        model_ids: &[String],
    ) -> Result<Vec<CatalogModel>, String> {
        if crate::models::wiring(provider_id).is_none()
            || hotline_room::provider_auth::is_custom(provider_id)
            || provider_id == "openai-compatible"
        {
            return Err("Choose an existing native provider connection; edit custom IDs in its connection form.".into());
        }
        let (credential, _) = self
            .vault
            .connection(provider_id)
            .ok_or_else(|| format!("There is no connection for {provider_id}."))?;
        let ids = crate::providers::discovery::validate_ids(model_ids)?;
        if provider_id == "github-copilot" && !ids.is_empty() {
            let account = self.vault.read_discovery(&credential.id).ok_or_else(|| {
                "Refresh Copilot's account models before adding a manual ID.".to_string()
            })?;
            if ids
                .iter()
                .any(|id| !account.iter().any(|model| &model.id == id))
            {
                return Err("Copilot manual IDs must be offered by the signed-in account.".into());
            }
        }
        self.vault
            .set_manual_models(&credential.id, &ids)
            .map_err(|error| error.to_string())?;
        self.models_catalog(provider_id)
    }

    async fn let_them_work(&self) -> Result<(), String> {
        self.room.let_them_work().await
    }

    fn teammate_tools(&self, persona_id: &str) -> Option<crate::contract::TeammateToolLedger> {
        self.room.teammate_tools(persona_id)
    }

    fn schedule_create(
        &self,
        persona_id: &str,
        kind: crate::contract::ScheduleKind,
        when: Option<i64>,
        every: Option<i64>,
        at: Option<&str>,
        days: Option<&[String]>,
        prompt: &str,
        quiet: bool,
        reminder: bool,
    ) -> Result<crate::contract::ScheduledJob, String> {
        self.room.schedule_create(
            persona_id,
            crate::session::Brief::job(kind, when, every, at, days, prompt, quiet)?,
            reminder,
        )
    }

    fn schedule_list(&self) -> Vec<crate::contract::ScheduledJob> {
        self.room.schedule_list()
    }

    fn schedule_cancel(&self, id: &str) -> Result<(), String> {
        self.room.schedule_cancel(id)
    }

    fn schedule_set_quiet(&self, id: &str, quiet: bool) -> Result<(), String> {
        self.room.schedule_set_quiet(id, quiet)
    }

    fn peer_threads(&self, persona_id: &str) -> Vec<crate::contract::PeerThreadSummary> {
        self.room.peer_threads(persona_id)
    }

    fn mark_peer_read(&self, key: &str, event_ids: &[String]) -> usize {
        self.room.mark_peer_read(key, event_ids)
    }

    fn desk_looking(&self, looking: bool) {
        self.room.desk_looking(looking);
    }

    fn work_notice(&self, tokens: Vec<String>) {
        self.room.work_notice(tokens);
    }

    fn desk_notice(&self, title: &str, body: &str) {
        self.room.desk_notice(title, body);
    }

    async fn credential_refresh_models(
        &self,
        provider_id: &str,
    ) -> Result<Vec<CatalogModel>, String> {
        let wiring = crate::models::wiring(provider_id)
            .ok_or_else(|| format!("Unknown provider {provider_id}."))?;
        let (credential, auth) = self
            .vault
            .connection(provider_id)
            .ok_or_else(|| format!("There is no connection for {provider_id}."))?;
        // Pressed for this account: the sweep's wait on it starts over.
        unlisted_backoff().forget(&credential.id);
        // models.dev is read alongside, so a model the provider just added
        // shows its levels in this same list rather than on the next press.
        use crate::models::live::{ON_REFRESH, REFRESH_WAITS, Refreshed, refresh};
        let pressed = tokio::time::Instant::now();
        let root = self.log.root().to_path_buf();
        let live = crate::room::models_dev(&self.log);
        if !live {
            crate::models::live::forget();
        }
        let catalogue = tokio::spawn(async move {
            if live {
                refresh(&root, ON_REFRESH).await
            } else {
                Refreshed::NotDue
            }
        });
        let discovered = list_account(provider_id, wiring.client, auth).await?;
        let read = tokio::time::timeout_at(pressed + REFRESH_WAITS, catalogue).await;
        if matches!(read, Ok(Ok(Refreshed::Changed))) {
            self.room.redraw_resting(HOTLINE_BACKEND_ID);
        }
        self.vault
            .cache_discovery(&credential.id, &discovered)
            .map_err(|error| error.to_string())?;
        self.models_catalog(provider_id)
    }

    fn forget(&self, persona_id: &str) {
        self.room.forget(persona_id);
    }

    async fn archive(&self, persona_id: &str) -> Result<(), String> {
        self.room.archive(persona_id).await
    }

    async fn restore_reviewed(
        &self,
        id: &str,
        at: i64,
        current: Box<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(), String> {
        self.room.restore_reviewed(id, at, current.as_ref()).await
    }

    async fn restore(&self, persona_id: &str) -> Result<(), String> {
        self.room.restore(persona_id).await
    }

    async fn computer_capacity(&self) -> crate::contract::ComputerCapacity {
        self.room.computer_capacity().await
    }

    async fn computer_runtimes(&self) -> Vec<crate::contract::RuntimeReport> {
        self.room.computer_runtimes().await
    }

    fn computer_releases(&self) -> crate::contract::ComputerReleases {
        self.room.computer_releases()
    }

    async fn computer_releases_check(&self) -> crate::contract::ComputerReleases {
        self.room.computer_releases_check().await
    }

    fn browser_snapshot(&self, persona_id: &str) -> Option<crate::contract::BrowserSnapshot> {
        self.room.browser_snapshot(persona_id)
    }

    fn browser_view(&self, persona_id: &str) -> Option<crate::contract::BrowserView> {
        self.room.browser_view(persona_id)
    }

    fn browser_streams(&self) -> bool {
        self.room.browser_streams()
    }

    /// The browser's own link, carried into the room's shape: a frame or a
    /// message moves on only once the viewer took the one before, so a
    /// slow viewer still holds the browser back.
    async fn browser_screen(
        &self,
        persona_id: &str,
    ) -> Result<hotline_room::room_handle::BrowserScreen, String> {
        use crate::browser::screen::Shown;
        use hotline_room::room_handle::{BrowserScreen, ScreenShown};
        let mut link = self.room.browser_screen(persona_id).await?;
        let (shown_to, shown) = tokio::sync::mpsc::channel(1);
        tokio::spawn(async move {
            while let Some(message) = link.shown.recv().await {
                let message = match message {
                    Shown::Frame(bytes) => ScreenShown::Frame(bytes),
                    Shown::Text(text) => ScreenShown::Text(text),
                };
                if shown_to.send(message).await.is_err() {
                    break;
                }
            }
        });
        Ok(BrowserScreen {
            shown,
            input: link.input,
        })
    }

    async fn browser_snapshot_fresh(
        &self,
        persona_id: &str,
    ) -> Option<crate::contract::BrowserSnapshot> {
        self.room.browser_snapshot_fresh(persona_id).await
    }

    async fn browser_take(
        &self,
        persona_id: &str,
        taken: bool,
    ) -> Result<Option<crate::contract::BrowserView>, String> {
        self.room.browser_take(persona_id, taken).await?;
        Ok(self.room.browser_view(persona_id))
    }

    async fn browser_input(
        &self,
        persona_id: &str,
        input: &crate::contract::BrowserInput,
    ) -> Result<Option<crate::contract::BrowserSnapshot>, String> {
        self.room.browser_person_input(persona_id, input).await
    }

    async fn browser_step(
        &self,
        persona_id: &str,
        step: crate::contract::BrowserStep,
    ) -> Result<Option<crate::contract::BrowserSnapshot>, String> {
        use crate::browser::Step;
        let step = match step {
            crate::contract::BrowserStep::Back => Step::Back,
            crate::contract::BrowserStep::Forward => Step::Forward,
            crate::contract::BrowserStep::Reload => Step::Reload,
        };
        self.room.browser_person_step(persona_id, step).await
    }

    async fn browser_go(
        &self,
        persona_id: &str,
        url: &str,
    ) -> Result<Option<crate::contract::BrowserSnapshot>, String> {
        self.room.browser_person_go(persona_id, url).await
    }

    async fn browser_visit_anyway(
        &self,
        persona_id: &str,
    ) -> Result<Option<crate::contract::BrowserSnapshot>, String> {
        self.room.browser_person_visit_anyway(persona_id).await
    }

    async fn computer_status(
        &self,
        persona_id: &str,
    ) -> Result<crate::contract::ComputerStatus, String> {
        self.room.computer_status(persona_id).await
    }

    async fn computer_start(&self, persona_id: &str) -> Result<(), String> {
        self.room.computer_start(persona_id).await
    }

    async fn computer_stop(&self, persona_id: &str) -> Result<(), String> {
        self.room.computer_stop(persona_id).await
    }

    async fn computer_remove(&self, persona_id: &str) -> Result<(), String> {
        self.room.computer_remove(persona_id).await
    }
    async fn computer_update(&self, persona_id: &str) -> Result<(), String> {
        self.room.computer_update(persona_id).await
    }

    async fn computer_migration_answer(
        &self,
        persona_id: &str,
        snapshots: crate::contract::SnapshotAnswer,
    ) -> Result<(), String> {
        self.room
            .computer_migration_answer(persona_id, snapshots)
            .await
    }

    async fn computer_restart(&self, persona_id: &str) -> Result<(), String> {
        self.room.computer_restart(persona_id).await
    }

    async fn computer_settings_changed(&self, _persona_id: &str) {
        self.room.secrets_changed().await;
    }

    async fn computer_taken_away(&self, persona_id: &str, remake: bool) -> Result<(), String> {
        let taken = if remake {
            crate::computer::Taken::Remove
        } else {
            crate::computer::Taken::Stop
        };
        self.room.computer_taken_away(persona_id, taken).await
    }

    fn computer_still_up(&self, persona_id: &str) -> Result<(), String> {
        self.room.computer_still_up(persona_id)
    }

    async fn cookie_lends(
        &self,
        persona_id: &str,
    ) -> Result<Vec<crate::contract::CookieLend>, String> {
        Ok(self.room.cookie_lends(persona_id))
    }

    async fn cookie_lendable(&self) -> Result<crate::contract::CookieOfferSites, String> {
        self.room.cookie_lendable().await
    }

    async fn cookie_lend(
        &self,
        persona_id: &str,
        site: &str,
    ) -> Result<crate::contract::CookieLend, String> {
        self.room.cookie_lend(persona_id, site).await
    }

    async fn cookie_lend_set(
        &self,
        persona_id: &str,
        id: &str,
        keep_fresh: Option<bool>,
        ends: Option<crate::contract::CookieLendEnds>,
    ) -> Result<crate::contract::CookieLend, String> {
        self.room
            .cookie_lend_set(persona_id, id, keep_fresh, ends)
            .await
    }

    async fn cookie_sources(&self) -> Result<crate::contract::CookieSources, String> {
        Ok(self.room.cookie_sources().await)
    }

    async fn cookie_source_set(
        &self,
        browser_id: &str,
        profile_id: &str,
        on: bool,
    ) -> Result<crate::contract::CookieSources, String> {
        self.room
            .cookie_source_set(browser_id, profile_id, on)
            .await
    }

    async fn cookie_holders(&self) -> Result<Vec<crate::contract::CookieHolder>, String> {
        Ok(self.room.cookie_holders())
    }

    async fn browser_local_list(&self, persona_id: &str) -> Result<Vec<String>, String> {
        Ok(self.room.browser_local_list(persona_id))
    }

    async fn browser_local_remove(&self, persona_id: &str, origin: &str) -> Result<(), String> {
        self.room.browser_local_remove(persona_id, origin)
    }

    async fn computer_cookies_push(
        &self,
        persona_id: &str,
        transfer: crate::contract::CookieTransfer,
    ) -> Result<Vec<crate::contract::CookieSite>, String> {
        self.room.computer_cookies_push(persona_id, transfer).await
    }

    fn websearch_keyed(&self) -> std::collections::HashSet<crate::contract::WebSearchProvider> {
        crate::websearch::ORDER
            .into_iter()
            .filter(|provider| self.vault.has_web_search_key(*provider))
            .collect()
    }

    fn websearch_set_key(
        &self,
        provider: crate::contract::WebSearchProvider,
        key: Option<&str>,
    ) -> Result<(), String> {
        self.vault
            .set_web_search_key(provider, key)
            .map_err(|error| error.to_string())
    }

    fn secrets_list(&self) -> Result<Vec<crate::contract::SharedSecret>, String> {
        self.vault
            .shared_secrets()
            .map_err(|error| error.to_string())
    }

    /// The vault write is the fact; a computer that cannot be handed the new
    /// value says so on its teammate's tape, and the command still succeeds.
    async fn secrets_set(
        &self,
        name: &str,
        value: &str,
        used_with: Option<&crate::contract::UsedWith>,
    ) -> Result<crate::contract::SharedSecret, String> {
        let updates = self.room.policy_update_lock();
        let held = updates.lock().await;
        // A new value keeps the "Used with" the key had, so replacing it
        // from a client that does not offer the choice leaves its teammates'
        // protected grants as they were.
        let usage = match used_with {
            Some(choice) => {
                Some(crate::vault::resolve_used_with(choice).map_err(|error| error.to_string())?)
            }
            None => self
                .vault
                .shared_secrets()
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|secret| {
                    secret.name == name
                        && secret.kind == crate::contract::SharedSecretKind::Variable
                })
                .and_then(|secret| secret.used_with),
        };
        self.vault
            .set_shared(
                name,
                crate::vault::StoredSecret::Variable {
                    value: value.to_owned(),
                    r#use: usage,
                },
            )
            .map_err(|error| error.to_string())?;
        let stored = self
            .vault
            .shared_secrets()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|secret| secret.name == name)
            .ok_or_else(|| format!("{name} was stored but is not listed; check the vault."))?;
        drop(held);
        self.room.secrets_changed().await;
        Ok(stored)
    }

    async fn secrets_used_with_set(
        &self,
        name: &str,
        used_with: Option<&crate::contract::UsedWith>,
    ) -> Result<crate::contract::SharedSecret, String> {
        let usage = used_with
            .map(crate::vault::resolve_used_with)
            .transpose()
            .map_err(|error| error.to_string())?;
        let updates = self.room.policy_update_lock();
        let held = updates.lock().await;
        self.vault
            .set_secret_used_with(name, usage)
            .map_err(|error| error.to_string())?;
        let secret = self
            .vault
            .shared_secrets()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|secret| secret.name == name)
            .ok_or("The secret is no longer stored.")?;
        drop(held);
        self.room.secrets_changed().await;
        Ok(secret)
    }

    async fn secrets_delete(&self, name: &str) -> Result<(), String> {
        let updates = self.room.policy_update_lock();
        let held = updates.lock().await;
        self.vault
            .delete_shared_secret(name)
            .map_err(|error| error.to_string())?;
        drop(held);
        self.room.secrets_changed().await;
        Ok(())
    }

    async fn secrets_login_set(
        &self,
        name: &str,
        sites: &[String],
        username: &str,
        password: &str,
        totp: Option<&str>,
        usage: Option<crate::contract::SecretUse>,
    ) -> Result<crate::contract::SharedSecret, String> {
        let updates = self.room.policy_update_lock();
        let held = updates.lock().await;
        let usage = match usage {
            Some(usage) => usage,
            None => self
                .vault
                .shared_secrets()
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|secret| secret.name == name)
                .map(|secret| secret.r#use)
                .unwrap_or_default(),
        };
        self.vault
            .set_shared(
                name,
                crate::vault::StoredSecret::Login {
                    r#use: usage,
                    sites: sites.to_vec(),
                    username: username.to_owned(),
                    password: password.to_owned(),
                    totp: totp.map(str::to_owned),
                },
            )
            .map_err(|error| error.to_string())?;
        let stored = self
            .vault
            .shared_secrets()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|secret| secret.name == name)
            .ok_or_else(|| format!("{name} was stored but is not listed; check the vault."))?;
        drop(held);
        self.room.secrets_changed().await;
        Ok(stored)
    }

    async fn secrets_use_set(
        &self,
        name: &str,
        usage: crate::contract::SecretUse,
    ) -> Result<crate::contract::SharedSecret, String> {
        let updates = self.room.policy_update_lock();
        let held = updates.lock().await;
        self.vault
            .set_secret_use(name, usage)
            .map_err(|error| error.to_string())?;
        let secret = self
            .vault
            .shared_secrets()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|s| s.name == name)
            .ok_or("The secret is no longer stored.")?;
        drop(held);
        self.room.secrets_changed().await;
        Ok(secret)
    }

    async fn computer_cookie_offers(&self, persona: &str) -> Vec<hotline_contract::CookieOffer> {
        self.room.computer_cookie_offers(persona)
    }
    async fn computer_cookie_sites(&self) -> Result<hotline_contract::CookieOfferSites, String> {
        self.room.computer_cookie_sites().await
    }
    async fn computer_cookie_answer(
        &self,
        persona: &str,
        id: &str,
        answer: hotline_contract::CookieOfferAnswer,
        source: Option<hotline_contract::CookieOfferSource>,
    ) -> Result<(), String> {
        self.room
            .computer_cookie_answer(persona, id, answer, source)
            .await
    }
    async fn computer_cookie_remove(&self, persona: &str, id: &str) -> Result<(), String> {
        self.room.cookie_lend_remove(persona, id).await
    }

    async fn secrets_use_answer(
        &self,
        persona: &str,
        id: &str,
        answer: crate::contract::SecretUseAnswer,
    ) -> Result<(), String> {
        self.room.secrets_use_answer(persona, id, answer).await
    }

    async fn secrets_capture_answer(
        &self,
        answer: crate::contract::CredentialAnswer,
    ) -> Result<(), String> {
        self.room.answer_credential(answer).await
    }
    async fn secrets_capture_answer_from_companion(
        &self,
        answer: crate::contract::CredentialAnswer,
    ) -> Result<(), String> {
        self.room.answer_credential_from_companion(answer).await
    }
    async fn secrets_passkey_register(
        &self,
        name: &str,
        persona_id: &str,
        rp_id: &str,
    ) -> Result<crate::contract::PasskeyRegistration, String> {
        self.room
            .secrets_passkey_register(name, persona_id, rp_id)
            .await
    }

    async fn secrets_passkey_registration(
        &self,
        persona_id: &str,
    ) -> Result<crate::contract::PasskeyRegistration, String> {
        self.room.secrets_passkey_registration(persona_id).await
    }

    async fn secrets_passkey_answer(
        &self,
        persona_id: &str,
        ask_id: &str,
        approved: bool,
    ) -> Result<crate::contract::PasskeyRegistration, String> {
        self.room
            .secrets_passkey_answer(persona_id, ask_id, approved)
            .await
    }

    async fn secrets_passkey_cancel(&self, persona_id: &str) -> Result<(), String> {
        self.room.secrets_passkey_cancel(persona_id).await
    }
}

/// One account's models, as its provider lists them now: the call the
/// Refresh key makes, and each sweep's ([`refresh_listings`]).
async fn list_account(
    provider_id: &str,
    client: Client,
    auth: ProviderAuth,
) -> Result<Vec<crate::providers::discovery::ListedModel>, String> {
    match (client, auth) {
        (_, ProviderAuth::Unavailable(error)) => Err(error),
        (Client::Ollama, ProviderAuth::Local { base_url }) => {
            crate::providers::discovery::ollama_models("ollama", &base_url, "").await
        }
        (Client::OllamaCloud, ProviderAuth::ApiKey(key)) => {
            crate::providers::discovery::ollama_models(
                "ollama-cloud",
                crate::providers::OLLAMA_CLOUD_URL,
                &key,
            )
            .await
        }
        (Client::Copilot, ProviderAuth::Login { token_dir }) => {
            crate::providers::discovery::copilot_models(&token_dir).await
        }
        (Client::OpenRouter, ProviderAuth::StoredLogin { tokens }) => {
            let key = crate::providers::openrouter_key(&tokens)?;
            crate::providers::discovery::api_models(Client::OpenRouter, &key).await
        }
        (Client::ChatGpt, ProviderAuth::Login { token_dir }) => {
            crate::providers::chatgpt::list_models(&token_dir).await
        }
        (Client::XAi, ProviderAuth::StoredLogin { tokens }) => {
            crate::providers::xai::list_models(&tokens).await
        }
        (Client::XAi, ProviderAuth::ApiKey(key)) => {
            crate::providers::discovery::xai_models(&key).await
        }
        (client, ProviderAuth::ApiKey(key)) if crate::models::supports_discovery(client) => {
            crate::providers::discovery::api_models(client, &key).await
        }
        _ => Err(format!(
            "{provider_id} does not offer model discovery for this connection. Add an exact model ID manually."
        )),
    }
}

/// Whether the start is due to list the accounts again: never yet, or not
/// within [`crate::models::live::AT_START`], or at a time ahead of the clock.
/// Its own mark, apart from models.dev's, so a desk where models.dev is
/// blocked or turned off still lists at most twice a day.
fn listings_due(root: &Path) -> bool {
    let at: Option<i64> = std::fs::read(crate::paths::listings_at_path(root))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let now = chrono::Utc::now().timestamp_millis();
    at.and_then(|at| u64::try_from(now.saturating_sub(at)).ok())
        .is_none_or(|age| u128::from(age) >= crate::models::live::AT_START.as_millis())
}

/// Marks the start's listing as done now. One that cannot be written is
/// done again at the next start.
fn mark_listed(root: &Path) {
    let path = crate::paths::listings_at_path(root);
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&path, chrono::Utc::now().timestamp_millis().to_string()));
    if let Err(error) = written {
        eprintln!("[models] {} could not be written: {error}", path.display());
    }
}

/// How long a sweep gives one account's listing, the slowest of them
/// included (a ChatGPT sign-in may first refresh its token).
const LISTING_BOUND: Duration = Duration::from_secs(45);

/// How often an open desk sweeps its models again ([`sweep_models`]).
/// A sweep with nothing due reads two small files and asks no provider, so
/// the providers are still asked at most twice a day by it.
const SWEEP_EVERY: Duration = Duration::from_mins(30);

/// The rooms whose sweep timer runs, so a second start on one does not
/// start another. A room gone is pruned at the next start.
static SWEEPING: Mutex<Vec<Weak<Room>>> = Mutex::new(Vec::new());

/// One sweep of the models the desk knows, as it starts and then every
/// [`SWEEP_EVERY`] while it stays open: models.dev fetched when the kept copy
/// is older than [`crate::models::live::AT_START`] (when `live`), the
/// accounts listed again when [`listings_due`], and otherwise only a ChatGPT
/// sign-in whose listing has never succeeded. `may_list` is false in a test
/// build, which lists nothing it did not stand up itself. Whether what the
/// menus offer changed.
async fn sweep_models(root: &Path, live: bool, vault: &Vault, may_list: bool) -> bool {
    use crate::models::live::{AT_START, Refreshed, refresh};
    let catalogue = if live {
        refresh(root, AT_START).await
    } else {
        Refreshed::NotDue
    };
    let listings = if !may_list {
        false
    } else if listings_due(root) {
        mark_listed(root);
        refresh_listings(vault, Sweep::All).await
    } else {
        refresh_listings(vault, Sweep::Unlisted).await
    };
    catalogue == Refreshed::Changed || listings
}

/// Which accounts a listing sweep asks ([`refresh_listings`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sweep {
    /// Each account whose models already come from its provider's own
    /// listing, and every ChatGPT sign-in.
    All,
    /// Each ChatGPT sign-in whose listing has never succeeded, whose picker
    /// shows the bundled models until one does, when its [`Backoff`] lets.
    Unlisted,
    /// Every ChatGPT sign-in: a Codex catalogue named a model none of their
    /// listings has ([`codex_news`]).
    ChatGpt,
}

/// The accounts `sweep` asks, each with its client, its credential and the
/// list it has (empty when it has none). An account whose credential cannot
/// be read is never asked; nor is one whose picker shows the bundled models,
/// but for a ChatGPT sign-in, whose first listing may have failed.
fn sweep_accounts(
    vault: &Vault,
    sweep: Sweep,
) -> Vec<(
    Credential,
    Client,
    ProviderAuth,
    Vec<crate::providers::discovery::ListedModel>,
)> {
    vault
        .accounts()
        .into_iter()
        .filter(|(_, auth)| {
            !matches!(
                auth,
                ProviderAuth::Unavailable(_) | ProviderAuth::Custom { .. }
            )
        })
        .filter_map(|(credential, auth)| {
            let wiring = crate::models::wiring(&credential.provider_id)?;
            if !crate::models::supports_discovery(wiring.client) {
                return None;
            }
            let chatgpt =
                wiring.client == Client::ChatGpt && matches!(auth, ProviderAuth::Login { .. });
            let had = vault.read_discovery(&credential.id);
            let asked = match sweep {
                Sweep::All => had.is_some() || chatgpt,
                Sweep::Unlisted => had.is_none() && chatgpt,
                Sweep::ChatGpt => chatgpt,
            };
            asked.then(|| (credential, wiring.client, auth, had.unwrap_or_default()))
        })
        .collect()
}

/// Lists again, all at once, each account `sweep` names
/// ([`sweep_accounts`]), and keeps each list that reads. What is sent is
/// what the Refresh key sends, each to its own provider. A listing that
/// fails, or comes back empty where the account had models, keeps the list
/// it had: nobody is watching to see a picker empty. Whether any list
/// changed.
async fn refresh_listings(vault: &Vault, sweep: Sweep) -> bool {
    refresh_listings_with(
        vault,
        sweep,
        std::time::Instant::now(),
        |provider_id, client, auth| async move { list_account(&provider_id, client, auth).await },
    )
    .await
}

/// [`refresh_listings`] at `now`, each account listed by `list`. A sign-in
/// with no list of its own is asked by [`Sweep::Unlisted`] only when its
/// [`Backoff`] lets it, and each try at one that keeps no list (a failed
/// listing, or an empty one) doubles its wait.
async fn refresh_listings_with<F, Fut>(
    vault: &Vault,
    sweep: Sweep,
    now: std::time::Instant,
    list: F,
) -> bool
where
    F: Fn(String, Client, ProviderAuth) -> Fut,
    Fut:
        std::future::Future<Output = Result<Vec<crate::providers::discovery::ListedModel>, String>>,
{
    let mut due = sweep_accounts(vault, sweep);
    if sweep == Sweep::Unlisted {
        let backoff = unlisted_backoff();
        due.retain(|(credential, ..)| backoff.may_try(&credential.id, now));
    }
    let list = &list;
    let listings = due
        .into_iter()
        .map(|(credential, client, auth, had)| async move {
            let listed = tokio::time::timeout(
                LISTING_BOUND,
                list(credential.provider_id.clone(), client, auth),
            )
            .await
            .unwrap_or_else(|_| Err("timed out".into()));
            // Whether the account has a list of its own after this, and
            // whether that list changed.
            let (kept, changed) = match listed {
                Ok(models) if models.is_empty() && !had.is_empty() => (true, false),
                Ok(models) if models == had => (!had.is_empty(), false),
                Ok(models) => match vault.cache_discovery(&credential.id, &models) {
                    Ok(()) => (true, true),
                    Err(error) => {
                        eprintln!(
                            "[models] {}'s new list was not kept: {error}",
                            credential.provider_id
                        );
                        (false, false)
                    }
                },
                Err(error) => {
                    eprintln!(
                        "[models] {} was not listed again: {error}",
                        credential.provider_id
                    );
                    (false, false)
                }
            };
            if had.is_empty() {
                let mut backoff = unlisted_backoff();
                if kept {
                    backoff.forget(&credential.id);
                } else {
                    backoff.failed(&credential.id, now);
                }
            }
            changed
        });
    futures_util::future::join_all(listings)
        .await
        .into_iter()
        .any(|changed| changed)
}

/// The first wait after a sign-in with no list of its own failed to list:
/// one sweep.
const UNLISTED_FIRST_WAIT: Duration = SWEEP_EVERY;

/// The longest wait between tries at a sign-in with no list of its own:
/// the full sweep's own spacing.
const UNLISTED_LONGEST_WAIT: Duration = crate::models::live::AT_START;

/// When each sign-in with no list of its own may be tried again, by its
/// credential id, and how long it last waited. A revoked sign-in would
/// otherwise be tried every sweep for good, each try a token refresh at the
/// provider. In memory: a desk that starts again tries each at once.
#[derive(Default)]
struct Backoff(HashMap<String, (std::time::Instant, Duration)>);

impl Backoff {
    fn may_try(&self, id: &str, now: std::time::Instant) -> bool {
        self.0.get(id).is_none_or(|(next, _)| now >= *next)
    }

    /// A try that kept no list: the next waits twice as long as the last,
    /// [`UNLISTED_FIRST_WAIT`] at first and never more than
    /// [`UNLISTED_LONGEST_WAIT`].
    fn failed(&mut self, id: &str, now: std::time::Instant) {
        let wait = self.0.get(id).map_or(UNLISTED_FIRST_WAIT, |(_, last)| {
            last.saturating_mul(2).min(UNLISTED_LONGEST_WAIT)
        });
        self.0.insert(id.to_string(), (now + wait, wait));
    }

    /// A list kept, the desk started, or the person pressed Refresh: the
    /// next sweep may try it.
    fn forget(&mut self, id: &str) {
        self.0.remove(id);
    }
}

static UNLISTED: std::sync::LazyLock<Mutex<Backoff>> = std::sync::LazyLock::new(Mutex::default);

fn unlisted_backoff() -> std::sync::MutexGuard<'static, Backoff> {
    UNLISTED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lists every ChatGPT sign-in again now ([`Sweep::ChatGpt`]). Whether any
/// list changed.
pub(crate) async fn relist_chatgpt(vault: &Vault) -> bool {
    refresh_listings(vault, Sweep::ChatGpt).await
}

/// How long after a Codex catalogue set off a ChatGPT listing
/// ([`codex_news`]) the next may.
const NEWS_AGAIN_AFTER: Duration = Duration::from_hours(1);

/// What one room's Codex catalogues have set off: the room, when they last
/// did, and every model they did it for.
type News = (std::path::PathBuf, Option<std::time::Instant>, Vec<String>);

/// [`News`] for each room.
static CODEX_NEWS: Mutex<Vec<News>> = Mutex::new(Vec::new());

/// Whether a Codex catalogue read now should have the ChatGPT sign-ins
/// listed again ([`relist_chatgpt`]): it names a model some sign-in's kept
/// listing lacks, which no catalogue has set a listing off for before, and
/// none has in [`NEWS_AGAIN_AFTER`]. Codex's catalogue is read every few
/// minutes from the Codex installed here, so a model released while the
/// desk is open shows there first. Those models are then marked asked
/// about. False with no ChatGPT sign-in.
pub(crate) fn codex_news(
    root: &Path,
    vault: &Vault,
    catalog: &crate::driver::acp::catalog::Catalog,
) -> bool {
    let listings: Vec<Vec<String>> = sweep_accounts(vault, Sweep::ChatGpt)
        .into_iter()
        .map(|(_, _, _, had)| had.into_iter().map(|model| model.id).collect())
        .collect();
    if listings.is_empty() {
        return false;
    }
    // A model counts as listed by its catalogue id or any other id the
    // harness knows it by (Codex's slug).
    let names = |id: &str| -> Vec<String> {
        std::iter::once(id.to_string())
            .chain(
                catalog
                    .aliases
                    .iter()
                    .filter(|(_, to)| *to == id)
                    .map(|(from, _)| from.clone()),
            )
            .collect()
    };
    let new: Vec<String> = catalog
        .models
        .iter()
        .map(|model| model.id.clone())
        .filter(|id| {
            let names = names(id);
            listings
                .iter()
                .any(|listed| !names.iter().any(|name| listed.contains(name)))
        })
        .collect();
    let mut news = CODEX_NEWS.lock().unwrap_or_else(PoisonError::into_inner);
    if !news.iter().any(|(room, _, _)| room == root) {
        news.push((root.to_path_buf(), None, Vec::new()));
    }
    let Some((_, last, asked)) = news.iter_mut().find(|(room, _, _)| room == root) else {
        return false;
    };
    let unasked: Vec<String> = new.into_iter().filter(|id| !asked.contains(id)).collect();
    if unasked.is_empty() || last.is_some_and(|last| last.elapsed() < NEWS_AGAIN_AFTER) {
        return false;
    }
    *last = Some(std::time::Instant::now());
    asked.extend(unasked);
    true
}

/// How long a ChatGPT sign-in waits on its first listing before it is
/// reported done without one; the sweep lists it again
/// ([`Sweep::Unlisted`]).
const SIGN_IN_LISTING_BOUND: Duration = Duration::from_secs(15);

/// A new ChatGPT sign-in's models, as ChatGPT lists them, or none when the
/// listing failed or took longer than [`SIGN_IN_LISTING_BOUND`]. A test
/// build lists nothing: no test may reach ChatGPT.
async fn sign_in_listing(
    token_dir: &Path,
) -> Option<Vec<crate::providers::discovery::ListedModel>> {
    if cfg!(feature = "test-support") {
        return None;
    }
    let listed = tokio::time::timeout(
        SIGN_IN_LISTING_BOUND,
        crate::providers::chatgpt::list_models(token_dir),
    )
    .await
    .unwrap_or_else(|_| Err("timed out".into()));
    match listed {
        Ok(models) if !models.is_empty() => Some(models),
        Ok(_) => None,
        Err(error) => {
            eprintln!("[models] a new ChatGPT sign-in was not listed: {error}");
            None
        }
    }
}

/// Records how a sign-in ended. A login that finished is kept, with
/// `listed`, its models as its provider listed them, kept before it is
/// reported done. Whether it was kept.
fn record_login(
    vault: Arc<Vault>,
    logins: Arc<Mutex<HashMap<String, LoginOutcome>>>,
    id: String,
    provider_id: String,
    label: String,
    result: Result<(), String>,
    listed: Option<Vec<crate::providers::discovery::ListedModel>>,
) -> bool {
    let mut logins = logins.lock().unwrap_or_else(PoisonError::into_inner);
    if !matches!(logins.get(&id), Some(LoginOutcome::Pending(cancel)) if !cancel.is_cancelled()) {
        let _ = vault.abandon_login(&id);
        return false;
    }
    let outcome = match result {
        Ok(()) => match vault.finish_login(&id, &provider_id, &label) {
            Ok(credential) => {
                if let Some(models) = listed
                    && let Err(error) = vault.cache_discovery(&credential.id, &models)
                {
                    eprintln!("[models] {provider_id}'s first list was not kept: {error}");
                }
                LoginOutcome::Done(credential)
            }
            Err(error) => {
                let _ = vault.abandon_login(&id);
                LoginOutcome::Failed(error.to_string())
            }
        },
        Err(error) => {
            let _ = vault.abandon_login(&id);
            LoginOutcome::Failed(error)
        }
    };
    let recorded = matches!(outcome, LoginOutcome::Done(_));
    logins.insert(id, outcome);
    recorded
}

async fn store_copilot_account_models(token_dir: &Path, log: &Log) {
    match fetch_copilot_account_models(token_dir).await {
        Ok(ids) => {
            if crate::vault::write_account_models(token_dir, &ids).is_err() {
                notice_unread_account_models(log);
            } else {
                crate::room::models_changed(log);
            }
        }
        Err(_) => notice_unread_account_models(log),
    }
}

fn notice_unread_account_models(log: &Log) {
    let _ = log.append(
        &StreamId::Room,
        &crate::room::room_event(
            "notice",
            json!({
                "id": uuid::Uuid::new_v4().to_string(),
                "ts": chrono::Utc::now().timestamp_millis(),
                "level": "warn",
                "text": "The GitHub Copilot model list could not be read. Refresh under Settings → Providers retries.",
            }),
        ),
    );
}

/// The Copilot account's model ids, from Rig. Tests never call this: they
/// write `models.json` beside a login themselves.
async fn fetch_copilot_account_models(token_dir: &Path) -> Result<Vec<String>, String> {
    Ok(crate::providers::discovery::copilot_models(token_dir)
        .await?
        .into_iter()
        .map(|model| model.id)
        .collect())
}

#[cfg(test)]
impl Desk {
    pub(crate) fn test_room(&self) -> Arc<Room> {
        self.room.clone()
    }
    pub(crate) fn test_vault(&self) -> Arc<Vault> {
        self.vault.clone()
    }
}

fn hotline_backend_choice() -> BackendChoice {
    BackendChoice {
        id: HOTLINE_BACKEND_ID.to_string(),
        name: "Hotline Agent".to_string(),
        description: "Hotline's own agent. Runs any model from the providers you connect."
            .to_string(),
        unavailable: None,
        models: None,
        modes: None,
        sign_in: None,
        checking: None,
        installed: None,
        link: None,
    }
}

#[cfg(test)]
mod tests {
    use super::Desk;
    use crate::contract::SkillPolicy;
    use crate::contract::{Attachment, McpPolicy, Persona, PolicyMode, Reach};
    use crate::driver::rig::Said;
    use crate::driver::{Driver, DriverInfo, Update};
    use crate::log::{Log, StreamId};
    use crate::mcp::server::TeammateTools;
    use crate::session::{Agents, ProviderAuth, ProviderKeys, Room};
    use crate::vault::Vault;
    use crate::wire::Door;
    use async_trait::async_trait;
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpStream;
    use tokio::sync::mpsc;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

    const TOKEN: &str = "desk-revocation-test-token";

    /// A deterministic agent seam for the real Desk and Door. The room still
    /// builds and owns the session tools; this test agent only keeps a clone
    /// so the wire can prove that a policy update revokes an old handle.
    #[derive(Default)]
    struct RetainingAgents {
        tools: Arc<Mutex<Vec<TeammateTools>>>,
    }

    struct TestDriver;

    #[async_trait]
    impl Driver for TestDriver {
        async fn start(&self, _persona: &Persona) -> Result<DriverInfo, String> {
            Ok(DriverInfo {
                agent_name: "Test agent".to_string(),
                ..DriverInfo::default()
            })
        }

        async fn prompt(
            &self,
            _text: String,
            _attachments: Vec<Attachment>,
            _reach: Reach,
        ) -> mpsc::Receiver<Update> {
            let (_sender, receiver) = mpsc::channel(1);
            receiver
        }

        fn cancel(&self) {}

        async fn set_model(&self, model_id: &str) -> Result<DriverInfo, String> {
            Ok(DriverInfo {
                agent_name: "Test agent".to_string(),
                current_model_id: model_id.to_string(),
                ..DriverInfo::default()
            })
        }
    }

    #[async_trait]
    impl Agents for RetainingAgents {
        fn agent(
            &self,
            _persona: &Persona,
            _preamble: String,
            _standing: String,
            _said: Vec<Said>,
            tools: TeammateTools,
            _extra_mcp: Vec<crate::mcp::McpServer>,
        ) -> Result<Arc<dyn Driver>, String> {
            self.tools.lock().unwrap().push(tools);
            Ok(Arc::new(TestDriver))
        }

        async fn complete(
            &self,
            _model_id: &str,
            _system: &str,
            _prompt: &str,
        ) -> Result<String, String> {
            Err("the desk revocation test does not summarize chapters".to_string())
        }
    }

    struct TestKeys;

    impl ProviderKeys for TestKeys {
        fn provider_auth(&self) -> HashMap<String, ProviderAuth> {
            HashMap::new()
        }
    }

    fn scratch() -> PathBuf {
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "hotline-desk-revocation-{}-{suffix}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn persona(root: &Path, id: &str, name: &str) -> Persona {
        Persona {
            cwd_identity: None,
            node: None,
            id: id.to_string(),
            name: name.to_string(),
            goal: "Keep the revocation test deterministic.".to_string(),
            avatar: None,
            team: None,
            bubble: None,
            backend_id: "hotline".to_string(),
            cwd: root.join(id).to_string_lossy().into_owned(),
            reach: Some(Reach::Workspace),
            model_id: None,
            mode_id: None,
            effort_id: None,
            config_choices: std::collections::BTreeMap::new(),
            effort_by_model: std::collections::BTreeMap::new(),
            harness_override: None,
            hop_notice: None,
            mcp_policy: McpPolicy {
                mode: PolicyMode::All,
                server_ids: Vec::new(),
            },
            skill_policy: SkillPolicy::default(),
            background_work: false,
            web_search_policy: None,
            folders: None,
            computer: None,
            secrets: None,
            secret_grants: None,
            voice: None,
            face_seed: None,
            session_checkpoints: Vec::new(),
            last_session_id: None,
            created_at: 1,
            updated_at: 1,
            archived_at: None,
        }
    }

    fn append_persona(log: &Log, persona: &Persona) {
        let event = crate::room::room_event("persona", json!(persona));
        log.append(&StreamId::Room, &event).unwrap();
    }

    /// The smallest wire client needed for a command response. The Desk's
    /// session broadcasts are intentionally ignored: command responses carry
    /// the synchronization point this test needs.
    struct Client {
        socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
        next_id: i64,
    }

    impl Client {
        async fn connect(port: u16) -> Self {
            let (socket, _) = connect_async(format!("ws://127.0.0.1:{port}/ws?token={TOKEN}"))
                .await
                .unwrap();
            Self { socket, next_id: 1 }
        }

        async fn read(&mut self) -> Value {
            loop {
                match self.socket.next().await.expect("the Door closed") {
                    Ok(Message::Text(text)) => return serde_json::from_str(&text).unwrap(),
                    Ok(_) => {}
                    Err(error) => panic!("the WebSocket failed: {error}"),
                }
            }
        }

        async fn call(&mut self, command: &str, params: Value) -> Value {
            let id = self.next_id;
            self.next_id += 1;
            self.socket
                .send(Message::text(
                    json!({ "id": id, "cmd": command, "params": params }).to_string(),
                ))
                .await
                .unwrap();
            loop {
                let frame = tokio::time::timeout(std::time::Duration::from_secs(5), self.read())
                    .await
                    .expect("the Door did not answer within five seconds");
                if frame.get("id").and_then(Value::as_i64) == Some(id) {
                    return frame;
                }
            }
        }
    }

    /// The tools of the newest session, once `at_least` have been built. A
    /// change is answered when it is saved and the old session revoked; the
    /// restart follows, at once or when the teammate's start gate is free.
    async fn built(agents: &RetainingAgents, at_least: usize) -> TeammateTools {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let so_far = {
                let tools = agents.tools.lock().unwrap();
                if tools.len() >= at_least {
                    return tools.last().cloned().unwrap();
                }
                tools.len()
            };
            assert!(
                tokio::time::Instant::now() < deadline,
                "only {so_far} of {at_least} sessions were built"
            );
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn persona_policy_update_over_live_desk_wire_revokes_old_tools() {
        let root = scratch();
        let log = Log::open(root.clone());
        append_persona(&log, &persona(&root, "ada", "Ada"));
        append_persona(&log, &persona(&root, "bob", "Bob"));

        let agents = Arc::new(RetainingAgents::default());
        let room = Room::with_agents(log.clone(), Arc::new(TestKeys), agents.clone());
        let gate = room.start_gate("ada");
        let vault = Arc::new(Vault::open(&root, log.clone()).unwrap());
        let desk = Desk {
            voice: crate::voice::Calls::new(
                log.clone(),
                crate::voice::room::RoomSide::new(Arc::downgrade(&room), vault.clone()),
                None,
            ),
            log: log.clone(),
            room,
            mcp_oauth: Arc::new(crate::mcp::McpOAuth::new(vault.clone())),
            vault,
            logins: Arc::new(Mutex::new(HashMap::new())),
        };
        let parts = desk.parts();
        let door = Door::bind(log, TOKEN.to_string(), Arc::new(desk), parts).unwrap();
        let port = door.port();
        tokio::spawn(door.run());
        let mut client = Client::connect(port).await;

        let started = client
            .call("session.start", json!({ "personaId": "ada" }))
            .await;
        assert_eq!(started["ok"], true, "{started}");

        let old_tools = agents.tools.lock().unwrap().first().cloned().unwrap();
        let before = old_tools.call("list_teammates", &json!({})).await.unwrap();
        assert!(before.contains("bob"), "{before}");

        // The start gate is busy, as it is when the teammate's inbox is being
        // looked at: the change is answered with the restart still to come.
        let busy = gate.lock_owned().await;
        let updated = client
            .call(
                "persona.update",
                json!({
                    "id": "ada",
                    "patch": { "mcpPolicy": { "mode": "none", "serverIds": [] } },
                }),
            )
            .await;
        assert_eq!(updated["ok"], true, "{updated}");

        let refused = old_tools
            .call("list_teammates", &json!({}))
            .await
            .expect_err("a policy update must revoke the retained handle");
        assert!(refused.to_lowercase().contains("revoked"), "{refused}");
        assert_eq!(agents.tools.lock().unwrap().len(), 1, "no restart yet");
        drop(busy);

        let fresh_tools = built(&agents, 2).await;
        let after = fresh_tools
            .call("list_teammates", &json!({}))
            .await
            .unwrap();
        assert!(after.contains("bob"), "{after}");

        let configured = client
            .call(
                "settings.update",
                json!({ "patch": { "mcpServers": [{
                "id": "oauth", "name": "OAuth", "type": "http",
                "url": "https://example.test/mcp", "auth": { "mode": "oauth" }
            }] } }),
            )
            .await;
        assert_eq!(configured["ok"], true, "{configured}");
        let active_tools = built(&agents, 3).await;
        let before = agents.tools.lock().unwrap().len();
        // A damaged vault makes sign-out fail. The request still revokes
        // authority and must not silently rebuild a usable session afterward.
        std::fs::create_dir_all(root.join("vault")).unwrap();
        std::fs::write(root.join("vault/mcp"), "not a directory").unwrap();
        let signed_out = client
            .call("mcp.auth_sign_out", json!({ "serverId": "oauth" }))
            .await;
        assert_eq!(signed_out["ok"], false, "{signed_out}");
        assert!(
            active_tools
                .call("list_teammates", &json!({}))
                .await
                .is_err()
        );
        assert_eq!(agents.tools.lock().unwrap().len(), before);
        std::fs::remove_file(root.join("vault/mcp")).unwrap();
        let retried = client
            .call("mcp.auth_sign_out", json!({ "serverId": "oauth" }))
            .await;
        assert_eq!(retried["ok"], true, "{retried}");
        built(&agents, before + 1).await;
    }

    /// The start lists again each account already on its provider's own
    /// listing, keeps what changed, and keeps the list it had when the
    /// provider answers with nothing or does not answer at all.
    #[tokio::test]
    async fn the_start_lists_accounts_again_and_never_empties_one() {
        use axum::{Router, routing::get};
        let tags = Arc::new(std::sync::Mutex::new(serde_json::json!({"models": [
            {"name": "llama3.1:8b", "model": "llama3.1:8b", "capabilities": ["completion"]},
        ]})));
        let answer = tags.clone();
        let app = Router::new().route(
            "/api/tags",
            get(move || {
                let body = answer.lock().unwrap().to_string();
                async move { body }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::tempdir().unwrap();
        let vault = Vault::open(root.path(), Log::open(root.path())).unwrap();
        let local = vault.connect_local(&url, &["old:latest".into()]).unwrap();
        let ids = |vault: &Vault| -> Vec<String> {
            vault
                .read_discovery(&local.id)
                .unwrap()
                .into_iter()
                .map(|model| model.id)
                .collect()
        };

        assert!(super::refresh_listings(&vault, super::Sweep::All).await);
        assert_eq!(ids(&vault), ["llama3.1:8b"]);
        assert!(!super::refresh_listings(&vault, super::Sweep::All).await);

        *tags.lock().unwrap() = serde_json::json!({"models": []});
        assert!(!super::refresh_listings(&vault, super::Sweep::All).await);
        assert_eq!(ids(&vault), ["llama3.1:8b"]);

        server.abort();
        let _ = server.await;
        assert!(!super::refresh_listings(&vault, super::Sweep::All).await);
        assert_eq!(ids(&vault), ["llama3.1:8b"]);
    }

    /// The start's listing is due once in half a day, by its own mark:
    /// never yet, half a day on, and a mark ahead of the clock are due.
    #[test]
    fn the_start_lists_at_most_twice_a_day_by_its_own_mark() {
        let root = tempfile::tempdir().unwrap();
        assert!(super::listings_due(root.path()));
        super::mark_listed(root.path());
        assert!(!super::listings_due(root.path()));
        let path = crate::paths::listings_at_path(root.path());
        let now = chrono::Utc::now().timestamp_millis();
        let half_a_day = i64::try_from(crate::models::live::AT_START.as_millis()).unwrap();
        std::fs::write(&path, (now - half_a_day - 1).to_string()).unwrap();
        assert!(super::listings_due(root.path()));
        std::fs::write(&path, (now + 60_000).to_string()).unwrap();
        assert!(super::listings_due(root.path()));
    }

    /// A local Ollama answering `/api/tags` with `models`, and its URL.
    async fn ollama_stub(
        models: Arc<std::sync::Mutex<Value>>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        use axum::{Router, routing::get};
        let app = Router::new().route(
            "/api/tags",
            get(move || {
                let body = models.lock().unwrap().to_string();
                async move { body }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, server)
    }

    fn tags(names: &[&str]) -> Value {
        json!({"models": names.iter().map(|name| json!({
            "name": name, "model": name, "capabilities": ["completion"],
        })).collect::<Vec<_>>()})
    }

    /// A sweep on an open desk lists the accounts again when the listing is
    /// due and asks no provider when it is not; once the mark is half a day
    /// old it lists again. A sweep that may not list (a test build's own
    /// timer) lists nothing even when due.
    #[tokio::test]
    async fn a_sweep_lists_the_accounts_when_due_and_not_otherwise() {
        let answer = Arc::new(std::sync::Mutex::new(tags(&["llama3.1:8b"])));
        let (url, server) = ollama_stub(answer.clone()).await;
        let root = tempfile::tempdir().unwrap();
        let vault = Vault::open(root.path(), Log::open(root.path())).unwrap();
        let local = vault.connect_local(&url, &["old:latest".into()]).unwrap();
        let ids = |vault: &Vault| -> Vec<String> {
            vault
                .read_discovery(&local.id)
                .unwrap()
                .into_iter()
                .map(|model| model.id)
                .collect()
        };

        assert!(!super::sweep_models(root.path(), false, &vault, false).await);
        assert_eq!(
            ids(&vault),
            ["old:latest"],
            "a test build's sweep lists nothing"
        );
        assert!(super::listings_due(root.path()));

        assert!(super::sweep_models(root.path(), false, &vault, true).await);
        assert_eq!(ids(&vault), ["llama3.1:8b"]);
        assert!(!super::listings_due(root.path()));

        *answer.lock().unwrap() = tags(&["qwen3:4b"]);
        assert!(!super::sweep_models(root.path(), false, &vault, true).await);
        assert_eq!(ids(&vault), ["llama3.1:8b"], "not due: not asked");

        let half_a_day = i64::try_from(crate::models::live::AT_START.as_millis()).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        std::fs::write(
            crate::paths::listings_at_path(root.path()),
            (now - half_a_day - 1).to_string(),
        )
        .unwrap();
        assert!(super::sweep_models(root.path(), false, &vault, true).await);
        assert_eq!(ids(&vault), ["qwen3:4b"]);
        server.abort();
        let _ = server.await;
    }

    /// A second start on the same room starts no second sweep timer.
    #[tokio::test]
    async fn the_sweep_timer_runs_once_per_room() {
        let log = Log::open(scratch());
        let room = Room::with_agents(
            log.clone(),
            Arc::new(TestKeys),
            Arc::new(RetainingAgents::default()),
        );
        let desk = Desk::with_room(log, room.clone());
        let timers = || {
            super::SWEEPING
                .lock()
                .unwrap()
                .iter()
                .filter(|one| std::ptr::eq(one.as_ptr(), Arc::as_ptr(&room)))
                .count()
        };
        desk.refresh_models_in_background();
        desk.refresh_models_in_background();
        assert_eq!(timers(), 1);
    }

    fn chatgpt_login(vault: &Vault, label: &str) -> String {
        let (id, _) = vault.begin_login().unwrap();
        vault.finish_login(&id, "openai-codex", label).unwrap();
        id
    }

    fn listed(id: &str) -> crate::providers::discovery::ListedModel {
        crate::providers::discovery::ListedModel {
            id: id.into(),
            name: None,
            context_limit: None,
            output_limit: None,
            efforts: Vec::new(),
            tiers: Vec::new(),
        }
    }

    /// A ChatGPT sign-in whose first listing failed shows the bundled
    /// models; every sweep asks it again until a listing succeeds, and the
    /// full sweep asks it like any listed account. Another account with no
    /// listing of its own is never asked.
    #[test]
    fn a_chatgpt_sign_in_never_listed_is_asked_again_by_every_sweep() {
        use super::Sweep;
        let root = tempfile::tempdir().unwrap();
        let vault = Vault::open(root.path(), Log::open(root.path())).unwrap();
        let never = chatgpt_login(&vault, "Work");
        let listed_once = chatgpt_login(&vault, "Personal");
        vault
            .cache_discovery(&listed_once, &[listed("gpt-6.2-sol")])
            .unwrap();
        let keyed = vault.create("anthropic", "Key", "secret").unwrap();
        let asked = |sweep: Sweep| -> Vec<String> {
            let mut ids: Vec<String> = super::sweep_accounts(&vault, sweep)
                .into_iter()
                .map(|(credential, _, _, _)| credential.id)
                .collect();
            ids.sort();
            ids
        };
        let mut both = vec![never.clone(), listed_once];
        both.sort();
        assert_eq!(asked(Sweep::All), both);
        assert_eq!(asked(Sweep::Unlisted), [never]);
        assert_eq!(asked(Sweep::ChatGpt), both);
        assert!(!asked(Sweep::All).contains(&keyed.id));
    }

    /// Tries at a sign-in with no list of its own wait twice as long after
    /// each that keeps none, from one sweep up to half a day, and a kept
    /// list starts it over.
    #[test]
    fn a_sign_in_that_will_not_list_is_tried_less_and_less_often() {
        use std::time::{Duration, Instant};
        let mut backoff = super::Backoff::default();
        let start = Instant::now();
        let mut at = start;
        let mut waits = Vec::new();
        for _ in 0..8 {
            assert!(backoff.may_try("a", at));
            backoff.failed("a", at);
            let (next, wait) = backoff.0["a"];
            assert!(!backoff.may_try("a", next.checked_sub(Duration::from_secs(1)).unwrap()));
            waits.push(wait.as_secs() / 60);
            at = next;
        }
        assert_eq!(waits, [30, 60, 120, 240, 480, 720, 720, 720]);
        assert!(backoff.may_try("b", start), "each sign-in waits on its own");
        backoff.forget("a");
        assert!(backoff.may_try("a", start));
        backoff.failed("a", start);
        assert_eq!(backoff.0["a"].1, Duration::from_mins(30));
    }

    /// A ChatGPT sign-in whose listing comes back empty has kept no list:
    /// that is a failed try, and the sweeps after it wait. One that lists
    /// keeps its list and is waited on no more.
    #[tokio::test]
    async fn an_empty_listing_is_a_failed_try_and_a_list_ends_the_wait() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        let root = tempfile::tempdir().unwrap();
        let vault = Vault::open(root.path(), Log::open(root.path())).unwrap();
        let login = chatgpt_login(&vault, "Work");
        let asked = AtomicUsize::new(0);
        let answer = Mutex::new(Vec::new());
        let list = |_: String, _: crate::models::Client, _: ProviderAuth| {
            asked.fetch_add(1, Ordering::SeqCst);
            let models = answer.lock().unwrap().clone();
            async move { Ok(models) }
        };
        let sweep =
            |now: Instant| super::refresh_listings_with(&vault, super::Sweep::Unlisted, now, &list);
        let start = Instant::now();
        assert!(!sweep(start).await);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert!(vault.read_discovery(&login).is_none());
        assert!(!sweep(start + Duration::from_mins(29)).await);
        assert_eq!(asked.load(Ordering::SeqCst), 1, "waiting");
        assert!(!sweep(start + Duration::from_mins(30)).await);
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        assert!(!sweep(start + Duration::from_mins(89)).await);
        assert_eq!(asked.load(Ordering::SeqCst), 2, "waiting twice as long");

        *answer.lock().unwrap() = vec![listed("gpt-6.3-astra")];
        assert!(sweep(start + Duration::from_mins(90)).await);
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        assert!(vault.read_discovery(&login).is_some());
        assert!(super::unlisted_backoff().may_try(&login, start));
    }

    /// A ChatGPT sign-in's first list, read as it signs in, is kept before
    /// the sign-in reads as done; one whose listing failed is done with none.
    #[test]
    fn a_chatgpt_sign_in_is_done_with_its_own_list_kept() {
        let root = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault::open(root.path(), Log::open(root.path())).unwrap());
        let logins = Arc::new(Mutex::new(HashMap::new()));
        let sign_in = |listed: Option<Vec<crate::providers::discovery::ListedModel>>| {
            let (id, _) = vault.begin_login().unwrap();
            logins.lock().unwrap().insert(
                id.clone(),
                super::LoginOutcome::Pending(tokio_util::sync::CancellationToken::new()),
            );
            assert!(super::record_login(
                vault.clone(),
                logins.clone(),
                id.clone(),
                "openai-codex".into(),
                "ChatGPT".into(),
                Ok(()),
                listed,
            ));
            match logins.lock().unwrap().get(&id) {
                Some(super::LoginOutcome::Done(credential)) => credential.id.clone(),
                _ => panic!("the sign-in is not done"),
            }
        };
        let first = sign_in(Some(vec![listed("gpt-6.3-astra"), listed("gpt-6.2-sol")]));
        assert_eq!(
            vault
                .read_discovery(&first)
                .unwrap()
                .into_iter()
                .map(|model| model.id)
                .collect::<Vec<_>>(),
            ["gpt-6.3-astra", "gpt-6.2-sol"]
        );
        let failed = sign_in(None);
        assert!(vault.read_discovery(&failed).is_none());
    }

    fn codex_catalog(ids: &[&str]) -> crate::driver::acp::catalog::Catalog {
        crate::driver::acp::catalog::Catalog {
            models: ids
                .iter()
                .map(|id| crate::contract::ConfigChoice {
                    id: (*id).to_string(),
                    name: (*id).to_string(),
                    description: None,
                    group: None,
                    account: None,
                    efforts: Some(Vec::new()),
                    default_effort: None,
                    fast: None,
                    speeds: None,
                })
                .collect(),
            aliases: std::collections::BTreeMap::new(),
            default_model: None,
            effort_id: "reasoning_effort".into(),
            effort_name: "Effort".into(),
        }
    }

    /// A Codex catalogue naming a model the ChatGPT sign-in's listing lacks
    /// has the sign-in listed again once; one naming only models it lists
    /// does not, by id or by Codex's slug, and neither does any catalogue
    /// on a desk with no ChatGPT sign-in. A second new model inside the hour
    /// waits for the next.
    #[test]
    fn a_codex_catalogue_with_a_new_model_lists_the_chatgpt_sign_in_once() {
        let root = tempfile::tempdir().unwrap();
        let vault = Vault::open(root.path(), Log::open(root.path())).unwrap();
        assert!(!super::codex_news(
            root.path(),
            &vault,
            &codex_catalog(&["gpt-6.3-astra"])
        ));

        let login = chatgpt_login(&vault, "Work");
        vault
            .cache_discovery(&login, &[listed("gpt-6.2-sol"), listed("gpt-6.2-terra")])
            .unwrap();
        assert!(!super::codex_news(
            root.path(),
            &vault,
            &codex_catalog(&["gpt-6.2-sol"])
        ));
        let mut slugged = codex_catalog(&["terra"]);
        slugged
            .aliases
            .insert("gpt-6.2-terra".into(), "terra".into());
        assert!(!super::codex_news(root.path(), &vault, &slugged));

        let astra = codex_catalog(&["gpt-6.2-sol", "gpt-6.3-astra"]);
        let nova = codex_catalog(&["gpt-6.3-astra", "gpt-6.4-nova"]);
        assert!(super::codex_news(root.path(), &vault, &astra));
        assert!(!super::codex_news(root.path(), &vault, &astra));
        assert!(
            !super::codex_news(root.path(), &vault, &nova),
            "inside the hour"
        );
        // An hour on, a model already asked about sets nothing off; a new
        // one does.
        for (room, last, _) in super::CODEX_NEWS.lock().unwrap().iter_mut() {
            if room == root.path() {
                *last = std::time::Instant::now().checked_sub(super::NEWS_AGAIN_AFTER);
            }
        }
        assert!(
            !super::codex_news(root.path(), &vault, &astra),
            "asked once"
        );
        assert!(super::codex_news(root.path(), &vault, &nova));
    }

    /// Listing backends scans the registry once, regardless of how many
    /// agents are in the cached catalogue.
    #[tokio::test]
    async fn backends_scans_registry_once_with_many_catalogue_agents() {
        use crate::wire::RoomHandle;

        let root = tempfile::tempdir().unwrap();
        let catalogue_path = crate::paths::acp_registry_path(root.path());
        std::fs::create_dir_all(catalogue_path.parent().unwrap()).unwrap();
        let target = json!({
            "archive": "https://example.com/agent.tar.gz",
            "cmd": "./agent"
        });
        let agents: Vec<Value> = (0..30)
            .map(|i| {
                json!({
                    "id": format!("catalogue-agent-{i}"),
                    "name": format!("Catalogue Agent {i}"),
                    "distribution": {
                        "binary": {
                            "darwin-aarch64": target,
                            "darwin-x86_64": target,
                            "linux-x86_64": target,
                            "linux-aarch64": target,
                            "windows-x86_64": target
                        }
                    }
                })
            })
            .collect();
        std::fs::write(
            &catalogue_path,
            serde_json::to_vec(&json!({
                "format": 2,
                "fetchedAt": chrono::Utc::now().timestamp_millis(),
                "agents": agents
            }))
            .unwrap(),
        )
        .unwrap();

        let log = Log::open(root.path());
        let room = Room::with_agents(
            log.clone(),
            Arc::new(TestKeys),
            Arc::new(RetainingAgents::default()),
        );
        let vault = Arc::new(Vault::open(root.path(), log.clone()).unwrap());
        let desk = Desk {
            voice: crate::voice::Calls::new(
                log.clone(),
                crate::voice::room::RoomSide::new(Arc::downgrade(&room), vault.clone()),
                None,
            ),
            log,
            room,
            mcp_oauth: Arc::new(crate::mcp::McpOAuth::new(vault.clone())),
            vault,
            logins: Arc::new(Mutex::new(HashMap::new())),
        };

        let _ = crate::driver::acp::registry::take_cached_backends_calls();
        let choices = desk.backends().await;
        let scans = crate::driver::acp::registry::take_cached_backends_calls();

        assert!(choices.iter().any(|b| b.id == "catalogue-agent-0"));
        assert_eq!(
            scans, 1,
            "Desk::backends() rescanned the registry {scans} times"
        );
    }

    /// Validating a single backend resolves only that entry without scanning
    /// the whole catalogue, and preserves alias rejection.
    #[tokio::test]
    async fn backend_lookup_skips_full_registry_scan() {
        use crate::wire::RoomHandle;

        let root = tempfile::tempdir().unwrap();
        let log = Log::open(root.path());
        let room = Room::with_agents(
            log.clone(),
            Arc::new(TestKeys),
            Arc::new(RetainingAgents::default()),
        );
        let vault = Arc::new(Vault::open(root.path(), log.clone()).unwrap());
        let desk = Desk {
            voice: crate::voice::Calls::new(
                log.clone(),
                crate::voice::room::RoomSide::new(Arc::downgrade(&room), vault.clone()),
                None,
            ),
            log,
            room,
            mcp_oauth: Arc::new(crate::mcp::McpOAuth::new(vault.clone())),
            vault,
            logins: Arc::new(Mutex::new(HashMap::new())),
        };

        let _ = crate::driver::acp::registry::take_cached_backends_calls();
        let hotline = desk
            .backend(crate::driver::HOTLINE_BACKEND_ID)
            .await
            .unwrap();
        assert_eq!(hotline.id, crate::driver::HOTLINE_BACKEND_ID);
        assert!(desk.backend("claude-acp").await.is_some());
        assert!(desk.backend("cursor").await.is_none());
        assert!(desk.backend("no-such-agent").await.is_none());
        assert_eq!(
            crate::driver::acp::registry::take_cached_backends_calls(),
            0,
            "Desk::backend() must not scan all backends"
        );
    }
}
