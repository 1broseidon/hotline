//! Starting the child and opening its session: the spawn, the ACP handshake,
//! `session/new` or a reopened one, the MCP servers it is handed, and the
//! configuration and disposition it reports back.

use super::*;

/// The folder a launch is started in: the teammate's own folder for an
/// agent's own binary, and for one through `npx` or `uvx` an empty folder
/// Hotline owns, emptied at each start.
///
/// `npx` takes its working folder as a project: it reads that folder's
/// `.npmrc`, looks in its `node_modules/` and every parent's before its own
/// cache, and puts their `.bin` folders on the adapter's PATH. Started in the
/// teammate's folder, which the teammate can write, a planted file would run
/// as the person, outside the teammate's sandbox, at its next start. `uvx`
/// read nothing from it when tried, and gets the same rule so that does not
/// depend on what a later uv reads. The session is still opened on the
/// teammate's folder (`open_session`).
///
/// The folder is emptied in place, not removed and made again: a teammate
/// can have more than one adapter alive at once (a side thread runs under
/// the teammate's own id, and a terminal sign-in runs beside the session's
/// adapter), and removing the folder would pull it out from under the one
/// already running. Whatever an earlier start or anything else left in it
/// is exactly what must not be there, so it goes. A link, in its place or
/// inside it, is removed as a link; nothing is followed out of Hotline's
/// cache. When the folder cannot be had empty, the start fails: falling
/// back to the teammate's folder is the one thing this must never do.
pub(super) fn start_folder(
    root: &Path,
    launch: &registry::Launch,
    persona: &Persona,
) -> Result<PathBuf, String> {
    if !registry::through_a_launcher(launch) {
        return Ok(PathBuf::from(&persona.cwd));
    }
    let folder = crate::paths::acp_start_dir(root, &persona.id);
    let fail = |reason: String| {
        format!(
            "Could not make an empty start folder for {}: {reason}",
            launch.command
        )
    };
    let had = match std::fs::symlink_metadata(&folder) {
        Ok(found) if found.is_dir() => empty_inside(&folder),
        // A file or a link. A link to a folder is a directory entry on
        // Windows, which `remove_file` does not take.
        Ok(_) => gone(std::fs::remove_file(&folder).or_else(|_| std::fs::remove_dir(&folder)))
            .and_then(|()| make(&folder)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => make(&folder),
        Err(error) => Err(error),
    };
    had.map_err(|error| fail(error.to_string()))?;
    // What the start is about to run in is checked as it is now, not taken
    // from the steps above: another start or anything else may have put
    // something there since.
    let real = std::fs::symlink_metadata(&folder).is_ok_and(|found| found.is_dir());
    let empty = real
        && std::fs::read_dir(&folder)
            .map_err(|error| fail(error.to_string()))?
            .next()
            .is_none();
    if !empty {
        return Err(fail("it is not empty".into()));
    }
    Ok(folder)
}

/// Removes each entry inside `folder`, deciding by `symlink_metadata`, which
/// does not follow a link, so a link is removed as a link and what it points
/// at is left alone. `remove_dir_all` does not follow the links inside a
/// folder either. An entry already gone is done: two starts of one teammate
/// may empty the folder at once.
fn empty_inside(folder: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(error) => {
                gone(Err(error))?;
                continue;
            }
        };
        let removed = match std::fs::symlink_metadata(&path) {
            Ok(found) if found.is_dir() => std::fs::remove_dir_all(&path),
            Ok(_) => std::fs::remove_file(&path).or_else(|_| std::fs::remove_dir(&path)),
            Err(error) => Err(error),
        };
        gone(removed)?;
    }
    Ok(())
}

/// A removal that found nothing to remove is done: another start of the
/// same teammate got there first.
fn gone(result: std::io::Result<()>) -> std::io::Result<()> {
    match result {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Makes the start folder where nothing is. One a racing start made first
/// is as good, as long as it is a real folder and not a link.
fn make(folder: &Path) -> std::io::Result<()> {
    if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match std::fs::create_dir(folder) {
        Err(error)
            if error.kind() == std::io::ErrorKind::AlreadyExists
                && std::fs::symlink_metadata(folder).is_ok_and(|found| found.is_dir()) =>
        {
            Ok(())
        }
        other => other,
    }
}

impl ChildAgent {
    /// Starts the child in a process group of its own and runs the handshake
    /// over its pipes. [`Driver::start`] bounds the whole of it.
    pub(super) async fn spawn(
        &self,
        persona: &Persona,
        launch: &registry::Launch,
    ) -> Result<DriverInfo, String> {
        let readable = self.teammate.desk_readable();
        *lock(&self.live.start_notices) = super::antigravity::environment_notice(
            &self.backend_id,
            launch,
            readable.iter().map(|(name, _)| name.as_str()),
            |name| std::env::var_os(name).is_some(),
        )
        .into_iter()
        .collect();
        let folder = start_folder(&self.root, launch, persona)?;
        let mut command = crate::process::command(&launch.command);
        command
            .args(&launch.args)
            .envs(launch.env.iter().cloned())
            // The readable variables its desk shell is granted: a harness
            // runs as the person, so it is never handed a protected key.
            .envs(readable)
            .current_dir(&folder)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);

        #[cfg(windows)]
        crate::process_windows::prepare(&mut command);
        let mut child = command.spawn().map_err(|error| {
            self.live.reached_child.store(true, Ordering::SeqCst);
            format!("Could not start {}: {error}", launch.command)
        })?;
        #[cfg(unix)]
        if let Some(id) = child.id() {
            lock(&GROUPS).push(id as libc::pid_t);
        }
        #[cfg(windows)]
        let job = crate::process_windows::Job::attach(child.id())
            .map_err(|error| format!("Could not contain the agent process tree: {error}"))?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            end_group(&child);
            return Err(format!("{} gave no pipes to speak over.", launch.command));
        };
        pump_stderr(self.live.clone(), stderr);
        *lock(&self.child) = Some(child);
        #[cfg(windows)]
        {
            *lock(&self.job) = Some(job);
        }

        self.handshake(
            persona,
            ByteStreams::new(stdin.compat_write(), stdout.compat()),
        )
        .await
    }

    /// A start that ran out its bound: the process group is killed, and the
    /// teammate comes up failed, with the sentence on its tape as an error
    /// card, the way an expired sign-in does. The next message starts it
    /// again, which is the retry.
    pub(super) fn stalled(&self, launch: &registry::Launch, bound: Duration) -> DriverInfo {
        self.kill_child();
        lock(&self.live.connection).take();
        registry::mark_started(&self.root, launch, false);
        let name = registry::name_of(&self.root, &self.backend_id)
            .unwrap_or_else(|| self.backend_id.clone());
        let sentence = format!(
            "{name} didn't start within {} ({}). Check that the command runs in a terminal.{}",
            spoken(bound),
            launch.line(),
            self.live.stderr_hint()
        );
        let failure = crate::driver::failure::Failure::startup(sentence);
        // The details, which are redacted: the stderr tail is the agent's.
        eprintln!("[acp] {}", failure.details);
        self.live.fail(Some(failure.notice()));
        {
            let mut session = lock(&self.live.session);
            session.id = None;
            session.info.session_id = None;
        }
        self.live.publish_info()
    }

    /// Everything after the child exists: the connection, the handshake, and
    /// the conversation this teammate is joining.
    ///
    /// Split from spawning because a pipe is a pipe. A test drives a scripted
    /// agent over an in-memory duplex through exactly this path, and what it
    /// proves about the translation is true of a real harness on stdio.
    pub(crate) async fn handshake(
        &self,
        persona: &Persona,
        transport: ByteStreams<
            impl futures_util::AsyncWrite + Send + 'static,
            impl futures_util::AsyncRead + Send + 'static,
        >,
    ) -> Result<DriverInfo, String> {
        self.live.spawning();
        let opened = self.handshake_steps(persona, transport).await;
        if opened.is_err() {
            // A connection that got this far and no further is not a state to
            // sit in: it is failed, and the next prompt starts it again.
            self.live.fail(None);
        }
        opened
    }

    async fn handshake_steps(
        &self,
        persona: &Persona,
        transport: ByteStreams<
            impl futures_util::AsyncWrite + Send + 'static,
            impl futures_util::AsyncRead + Send + 'static,
        >,
    ) -> Result<DriverInfo, String> {
        self.check_capability()?;
        *lock(&self.persona) = Some(persona.clone());
        // ACP owns its child process and whatever permissions that process
        // advertises. Hotline still answers the protocol's file callbacks, and
        // that callback plane is always confined to the teammate workspace;
        // an old stored machine reach and an ACP mode string cannot widen it.
        let callback_workspace = Self::callback_workspace(persona, self.teammate.capability())?;
        let connection = connect(
            self.live.clone(),
            callback_workspace,
            self.bounds.permission,
            transport,
        )
        .await?;
        self.check_capability()?;
        *lock(&self.live.connection) = Some(connection.clone());

        // Hotline's own tools go up before the session does, because the session
        // is where the child is told where to find them.
        let serving = self.open_hotline_endpoint().await;
        self.check_capability()?;
        self.prepare_oauth_proxies().await;
        self.check_capability()?;

        // From here a failure is the child's own.
        self.live.reached_child.store(true, Ordering::SeqCst);
        let initialized = connection
            .send_request(initialize_request())
            .block_task()
            .await;
        let initialized = match initialized {
            Ok(initialized) => initialized,
            Err(error) => {
                // A child that closes its pipe at the handshake has usually
                // said why on stderr — npm, a missing binary, a crash — and
                // the pump reads that a beat behind the close. The tail is
                // what tells the person what happened; "transport closed"
                // tells them nothing.
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                return Err(format!(
                    "The agent refused to start: {error}.{}",
                    self.live.stderr_hint()
                ));
            }
        };
        self.check_capability()?;

        lock(&self.live.auth_methods).clone_from(&initialized.auth_methods);
        self.live.initialized();
        let says_who = super::models::says_who(&initialized);
        self.live.says_who.store(says_who, Ordering::SeqCst);
        let steering = Steering::offered(&self.backend_id, &initialized);
        *lock(&self.live.steerable) = steering;
        let capabilities = capabilities_of(&initialized, steering);
        {
            let mut session = lock(&self.live.session);
            // A person reads this name, so a backend Hotline lists goes by
            // the name it is listed under, and anything else by the title it
            // reports before its name: an adapter's name is its npm package,
            // `@agentclientprotocol/claude-agent-acp`.
            session.info.agent_name = registry::name_of(&self.root, &self.backend_id)
                .or_else(|| {
                    initialized.agent_info.as_ref().map(|info| {
                        info.title
                            .clone()
                            .filter(|title| !title.trim().is_empty())
                            .unwrap_or_else(|| info.name.clone())
                    })
                })
                .unwrap_or_else(|| self.backend_id.clone());
            session.info.agent_version = initialized
                .agent_info
                .as_ref()
                .map(|info| info.version.clone());
            session.info.capabilities = capabilities;
        }

        // Written before the session, because the session is where the child
        // is handed the endpoint: a child that lists Hotline's tools while
        // `session/new` is still in flight promotes rows that have to exist by
        // then, and a ledger published afterwards would overwrite what was
        // watched with "declared". An agent that refused to initialize was
        // given nothing and still gets no ledger at all; one that initialized
        // and then refused `session/new` keeps the ledger it was handed,
        // because the rows were declared to it whether or not it went on.
        if !self.teammate.in_work() {
            self.publish_ledger(persona, serving);
        }
        if let Err(error) = self.open_session(&connection, persona, capabilities).await {
            let failure = auth::failure(&self.live, &error, "acp_start");
            if failure.kind == crate::driver::failure::Kind::AgentAuth && failure.sign_in.is_some()
            {
                // The picker offers its sign-in until a session of it opens.
                super::models::mark_sign_in(&self.root, &self.backend_id);
                self.live.fail(Some(failure.notice()));
                lock(&self.live.session).id = None;
                lock(&self.live.session).info.session_id = None;
                return Ok(self.live.publish_info());
            }
            return Err(error);
        }
        self.check_capability()?;
        if says_who {
            super::models::ask_who(&self.root, &self.backend_id, connection.clone());
        }
        self.adopt_disposition(persona).await;
        self.check_capability()?;
        self.live.session_opened();
        // Supersede notifications received during session restore with the
        // final handshake state before the room attaches its watcher.
        Ok(self.live.publish_info())
    }

    /// Builds the client side of ACP's file callback boundary. The harness is
    /// externally trusted, but Hotline's own callbacks stay in the workspace and
    /// the folders the person granted, read-only unless a grant says it may be
    /// changed, for every ACP persona, including records that still carry the
    /// old machine reach value. Runtime ACP mode names never affect this choice.
    /// The root is the directory the person chose: a link there, or another
    /// directory than the recorded one, is refused, unless the teammate has
    /// the whole machine.
    pub(super) fn callback_workspace(
        persona: &Persona,
        capability: Option<CapabilityLease>,
    ) -> Result<Workspace, String> {
        crate::session::root_opener(persona)(
            PathBuf::from(&persona.cwd),
            Reach::Workspace,
            PathBuf::from(&persona.cwd).join(".hotline-tool-output"),
            persona.folders.as_deref().unwrap_or_default(),
            crate::session::bound_identity(persona),
            capability,
        )
        .map_err(|error| format!("The ACP callback workspace could not be opened: {error}"))
    }

    /// After Stop on a steered Grok turn, reuse the normal restore path
    /// with the session we just closed and today's tool grants.
    pub(super) async fn reopen_grok(&self) -> Result<(), String> {
        let connection = lock(&self.live.connection)
            .clone()
            .ok_or("Grok disconnected.")?;
        let mut persona = lock(&self.persona)
            .clone()
            .ok_or("Grok has no launch configuration.")?;
        let info = lock(&self.live.session).info.clone();
        if !info.current_model_id.is_empty() {
            persona.model_id = Some(info.current_model_id.clone());
        }
        persona.mode_id = info.current_mode_id.clone().or(persona.mode_id);
        persona.session_checkpoints = vec![crate::contract::SessionCheckpoint {
            backend_id: self.backend_id.clone(),
            session_id: info.session_id.ok_or("Grok has no session to reopen.")?,
        }];
        self.check_capability()?;
        tokio::time::timeout(
            self.bounds.known,
            self.open_session(&connection, &persona, info.capabilities),
        )
        .await
        .map_err(|_| "Grok didn’t reopen the conversation in time.")??;
        self.check_capability()?;
        if !lock(&self.live.session).info.context_restored {
            self.live.briefed.store(false, Ordering::SeqCst);
        }
        self.adopt_disposition(&persona).await;
        self.check_capability()?;
        let restored = self.live.publish_info();
        if persona.mode_id.is_some() && restored.current_mode_id != persona.mode_id {
            return Err("Grok didn’t restore the selected mode. Your message wasn’t sent.".into());
        }
        Ok(())
    }

    /// Reopens the agent's own memory of this conversation when it can, and
    /// otherwise opens a new one.
    ///
    /// A failed restore is an implementation detail as long as a session opens
    /// — what must never happen is claiming the agent remembers when it does
    /// not, which is what `context_restored` is for.
    pub(super) async fn open_session(
        &self,
        connection: &ConnectionTo<Agent>,
        persona: &Persona,
        capabilities: SessionCapabilities,
    ) -> Result<(), String> {
        let cwd = PathBuf::from(&persona.cwd);
        // The person's extra folders, handed to a harness that says it takes
        // them. Hotline does not enforce what the harness does with them; it
        // enforces only its own file callbacks (see `callback_workspace`).
        let folders = if capabilities.additional_directories {
            granted_directories(persona)
        } else {
            Vec::new()
        };
        // Grok Build started to approve everything is asked to in the session
        // it opens, too (`modes::session_meta`).
        let meta = super::modes::session_meta(&self.backend_id, lock(&self.launch).as_ref());
        let previous = persona
            .session_checkpoints
            .iter()
            .find(|checkpoint| checkpoint.backend_id == self.backend_id)
            .map(|checkpoint| checkpoint.session_id.clone());

        if let Some(previous) = previous {
            let id = SessionId::new(previous.as_str());
            if capabilities.resume {
                // What the agent says while it reopens the session is no work
                // it took up by itself: Codex warns here that the session was
                // recorded under another model, and taken as an activity that
                // never reports its end, it held the conversation as working,
                // with its inbox waiting, for five minutes.
                let reopening = Replay::begin(&self.live.replaying);
                let resumed = connection
                    .send_request(
                        ResumeSessionRequest::new(id.clone(), cwd.clone())
                            .additional_directories(folders.clone())
                            .mcp_servers(self.declared_servers())
                            .meta(meta.clone()),
                    )
                    .block_task()
                    .await;
                drop(reopening);
                if let Ok(response) = resumed {
                    self.adopt(
                        id,
                        response.modes,
                        response.config_options,
                        response.meta.as_ref(),
                        true,
                    );
                    return Ok(());
                }
                // Some agents advertise both and can only resume particular
                // sessions; `session/load` is still a valid fallback.
            }
            if capabilities.load_session {
                let replay = Replay::begin(&self.live.replaying);
                let loaded = connection
                    .send_request(
                        LoadSessionRequest::new(id.clone(), cwd.clone())
                            .additional_directories(folders.clone())
                            .mcp_servers(self.declared_servers())
                            .meta(meta.clone()),
                    )
                    .block_task()
                    .await;
                drop(replay);
                if let Ok(response) = loaded {
                    self.adopt(
                        id,
                        response.modes,
                        response.config_options,
                        response.meta.as_ref(),
                        true,
                    );
                    return Ok(());
                }
                // A stale or backend-invalid checkpoint degrades to a new
                // session, which is exactly what "Fresh" means.
            }
        }

        let opened = connection
            .send_request(
                NewSessionRequest::new(cwd)
                    .additional_directories(folders)
                    .mcp_servers(self.declared_servers())
                    .meta(meta),
            )
            .block_task()
            .await
            .map_err(|error| format!("The agent would not open a session: {error}"))?;
        self.adopt(
            opened.session_id,
            opened.modes,
            opened.config_options,
            opened.meta.as_ref(),
            false,
        );
        Ok(())
    }

    /// Puts Hotline's own tools on a loopback port for this child, answering
    /// with why it could not when it could not.
    ///
    /// A child is a separate process, so there is no way to hand it a
    /// function: the same handler Hotline Agent calls directly is served over
    /// HTTP, and the token is this session's alone.
    async fn open_hotline_endpoint(&self) -> Result<(), String> {
        match mcp::server::serve(self.teammate.clone()).await {
            Ok(served) => {
                // Only an Antigravity step takes what the endpoint answered, so no other's keeps it.
                if self.backend_id == super::antigravity::ANTIGRAVITY {
                    lock(&served.used().answers).keep();
                }
                *lock(&self.live.hotline_use) = Some(served.used());
                *lock(&self.live.served) = Some(served);
                Ok(())
            }
            Err(error) => {
                lock(&self.live.hotline_use).take();
                Err(format!(
                    "Hotline could not open a loopback port for its own tools: {error}"
                ))
            }
        }
    }

    /// ACP children own their MCP transports, so an OAuth descriptor cannot
    /// carry a one-time bearer token. A per-session loopback proxy asks the
    /// rmcp manager for a current token on every request and checks the live
    /// capability before forwarding it.
    async fn prepare_oauth_proxies(&self) {
        let Some(vault) = self.mcp_vault.clone() else {
            return;
        };
        for server in &self.mcp_servers {
            if !is_oauth_server(server) {
                continue;
            }
            let result = start_oauth_proxy(server, vault.clone(), self.capability.clone()).await;
            match result {
                Ok(proxy) => {
                    lock(&self.oauth_proxies).insert(server.id.clone(), proxy);
                }
                Err(error) => {
                    lock(&self.oauth_refused).insert(server.id.clone(), error);
                }
            }
        }
    }

    /// The MCP servers this session is opened with: Hotline's own first, then
    /// every third-party server the teammate's policy granted and this build
    /// can describe.
    ///
    /// Hotline does not connect any of these for a child. It says where they are
    /// and the child connects them, which is why a row about them can only
    /// ever say "declared".
    fn declared_servers(&self) -> Vec<acp::McpServer> {
        let mut declared = Vec::new();
        if let Some(served) = lock(&self.live.served).as_ref() {
            declared.push(acp::McpServer::Http(
                acp::McpServerHttp::new(mcp::server::SERVER_NAME, served.url()).headers(vec![
                    acp::HttpHeader::new("Authorization", format!("Bearer {}", served.token())),
                ]),
            ));
        }
        for server in &self.mcp_servers {
            if is_oauth_server(server) && !lock(&self.oauth_proxies).contains_key(&server.id) {
                continue;
            }
            if mcp::unsupported(server).is_some() && !is_oauth_server(server) {
                continue;
            }
            // Never a second server by the desk's own name, OAuth or not.
            if hotline_room::mcp_servers::reserved_name(&server.name) {
                continue;
            }
            declared.push(match &server.transport {
                McpTransport::Stdio { command, args, env } => {
                    // Sorted, because a hash map's order is not a decision and
                    // two runs of the same room should send the same bytes.
                    let mut names: Vec<&String> = env.keys().collect();
                    names.sort();
                    acp::McpServer::Stdio(
                        acp::McpServerStdio::new(&server.name, command)
                            .args(args.clone())
                            .env(
                                names
                                    .into_iter()
                                    .map(|name| acp::EnvVariable::new(name, &env[name]))
                                    .collect(),
                            ),
                    )
                }
                McpTransport::Http { url, auth } => {
                    let proxies = lock(&self.oauth_proxies);
                    let proxy = proxies.get(&server.id);
                    let proxy_url = proxy.map_or(url.as_str(), |proxy| proxy.url.as_str());
                    let http = acp::McpServerHttp::new(&server.name, proxy_url);
                    acp::McpServer::Http(match auth {
                        HttpAuth::Oauth
                        | HttpAuth::OauthConfigured { .. }
                        | HttpAuth::Secret { .. } => {
                            let proxy = proxy.expect("only connected proxies are declared");
                            http.headers(vec![acp::HttpHeader::new(
                                "Authorization",
                                format!("Bearer {}", proxy.token),
                            )])
                        }
                        HttpAuth::Bearer { token } => http.headers(vec![acp::HttpHeader::new(
                            "Authorization",
                            format!("Bearer {token}"),
                        )]),
                        HttpAuth::None => http,
                    })
                }
            });
        }
        declared
    }

    /// What this teammate was given, written down before the child has had a
    /// chance to take any of it.
    ///
    /// Everything here is `declared`: Hotline hands a child a list and never
    /// sees the tools it ends up with. The one exception is Hotline's own
    /// server, which promotes its rows to `verified` the moment the child
    /// lists tools on the endpoint — see [`crate::mcp::server`].
    fn publish_ledger(&self, persona: &Persona, serving: Result<(), String>) {
        let mut ledger = ToolLedger::new(
            persona.id.clone(),
            AgentKind::Acp,
            persona.backend_id.clone(),
        );
        let hotline_tools = self.teammate.tool_names();
        match &serving {
            Ok(()) => ledger.all(
                ToolState::Declared,
                ToolSourceKind::Builtin,
                mcp::server::SERVER_NAME,
                &hotline_tools,
                "served on this teammate's own loopback endpoint and named in its session",
            ),
            Err(reason) => ledger.all(
                ToolState::Absent,
                ToolSourceKind::Builtin,
                mcp::server::SERVER_NAME,
                &hotline_tools,
                reason,
            ),
        };
        for server in &self.mcp_servers {
            if is_oauth_server(server) {
                let refused = lock(&self.oauth_refused).get(&server.id).cloned();
                if let Some(reason) = refused {
                    ledger.absent(ToolSourceKind::Mcp, &server.id, &server.name, reason);
                } else if lock(&self.oauth_proxies).contains_key(&server.id) {
                    ledger.declared(
                        ToolSourceKind::Mcp,
                        &server.id,
                        &server.name,
                        "authenticated through Hotline's per-session loopback OAuth proxy",
                    );
                } else {
                    ledger.absent(
                        ToolSourceKind::Mcp,
                        &server.id,
                        &server.name,
                        "MCP OAuth sign-in is required in Settings → Tools",
                    );
                }
                continue;
            }
            match mcp::unsupported(server) {
                Some(reason) => {
                    ledger.absent(ToolSourceKind::Mcp, &server.id, &server.name, reason)
                }
                None => ledger.declared(
                    ToolSourceKind::Mcp,
                    &server.id,
                    &server.name,
                    "named in the session this agent opened; Hotline does not connect it and cannot see the tools it supplied",
                ),
            };
        }
        for id in &self.mcp_missing {
            ledger.absent(ToolSourceKind::Mcp, id, id, mcp::missing_reason(id));
        }
        ledger.publish();
    }

    fn adopt(
        &self,
        id: SessionId,
        modes: Option<acp::SessionModeState>,
        configs: Option<Vec<acp::SessionConfigOption>>,
        meta: Option<&acp::Meta>,
        restored: bool,
    ) {
        lock(&self.live.tools).clear();
        self.live.forget_subagents();
        let mut disposition = Disposition::of(modes.as_ref(), configs.as_deref());
        super::modes::add(&self.backend_id, &mut disposition.modes);
        if self.backend_id == super::antigravity::ANTIGRAVITY {
            let native = lock(&self.launch)
                .as_ref()
                .and_then(super::plan::agy_usage::sessions_agy)
                .is_some();
            super::modes::agy_choices(&mut disposition.modes, native);
        }
        // Kept for the agent at Auto: the level is this teammate's launch's.
        super::efforts::add(&self.backend_id, &mut disposition.configs, None);
        super::models::remember(
            &self.root,
            &self.backend_id,
            &disposition.offer(),
            self.live.says_who.load(Ordering::SeqCst),
        );
        if let Some(launched) =
            super::efforts::launched_at(&self.backend_id, lock(&self.launch).as_ref())
            && let Some(config) = disposition
                .configs
                .iter_mut()
                .find(|config| super::efforts::relaunches(&self.backend_id, &config.id))
        {
            config.current_id = Some(launched.to_string());
        }
        // A mode the launch says, which the session cannot: Grok Build's
        // Always approve is the agent started with its flag. A session
        // reopened in a mode that does not act says that one.
        disposition.current_mode_id = super::modes::current(
            &self.backend_id,
            super::modes::launched_in(&self.backend_id, lock(&self.launch).as_ref()),
            disposition.current_mode_id.take(),
            &disposition.modes,
        );
        *lock(&self.live.record) = super::briefing::record(&self.root, &self.backend_id, &id.0);
        let mut session = lock(&self.live.session);
        session.id = Some(id.clone());
        session.model_config = disposition.model_config;
        session.mode_config = disposition.mode_config;
        session.dedicated_modes = disposition.dedicated_modes;
        session.info.session_id = Some(id.0.to_string());
        session.info.context_restored = restored;
        session.info.models =
            super::models::with_catalogue(&self.root, &self.backend_id, disposition.models);
        session.info.current_model_id = disposition.current_model_id.unwrap_or_default();
        session.info.model_label = disposition.model_label;
        session.info.modes = disposition.modes;
        session.info.current_mode_id = disposition.current_mode_id;
        session.info.mode_label = disposition.mode_label;
        session.info.configs = disposition.configs;
        // A plan the agent names as it opens, for the room to keep for its login.
        if let Some(named) = super::plan::named_plan(meta, crate::session::now_ms()) {
            session.info.plan_usage = Some(named);
        }
    }

    /// Puts the teammate's own model, mode, effort and other settings back on,
    /// before the session takes its first prompt.
    ///
    /// These are session-scoped for every agent Hotline drives, so a teammate that
    /// is not asked again arrives on whatever the harness defaults to — which
    /// is a teammate quietly losing its disposition on every restart. A choice
    /// the agent no longer offers is not sent, and a refusal is not fatal: the
    /// session is up either way, on the agent's own default, and the picker
    /// shows what the agent actually settled on. Either is logged, and the
    /// teammate keeps its choice for the next session (docs/sessions.md).
    /// Effort goes last, since a model's change can change the levels it has.
    pub(super) async fn adopt_disposition(&self, persona: &Persona) {
        let (mode, model) = {
            let session = lock(&self.live.session);
            let info = &session.info;
            // A mode the agent is launched in is not one its session is
            // asked for (Grok Build's Always approve is a launch flag); a
            // session launched in one is already in it.
            let mode = persona
                .mode_id
                .clone()
                .filter(|id| Some(id) != info.current_mode_id.as_ref())
                .filter(|id| !super::modes::relaunches(&self.backend_id, id));
            let model = persona
                .model_id
                .as_deref()
                .map(|id| super::catalog::listed_as(id, &info.models).to_string())
                .filter(|id| *id != info.current_model_id);
            // An agent that lists no models may still take one by id; one
            // that lists no modes has none, and is sent no mode id: an id
            // the session did not list is dropped and the agent's own
            // default stands, never a mode it did not offer.
            let offered = |id: &String,
                           list: &[crate::contract::ConfigChoice],
                           what: &str,
                           none_is_any: bool| {
                let offered =
                    (none_is_any && list.is_empty()) || list.iter().any(|one| one.id == *id);
                if !offered {
                    eprintln!(
                        "[acp] {}'s {what} {id} is not one {} offers now; it opens on the agent's own",
                        persona.id, self.backend_id
                    );
                }
                offered
            };
            (
                mode.filter(|id| offered(id, &info.modes, "mode", false)),
                model.filter(|id| offered(id, &info.models, "model", true)),
            )
        };
        if let Some(mode) = mode {
            match self.set_mode(&mode).await {
                Ok(info) if info.current_mode_id.as_ref() != Some(&mode) => eprintln!(
                    "[acp] {} asked for mode {mode} and runs in {:?}",
                    persona.id, info.current_mode_id
                ),
                Ok(_) => {}
                Err(error) => eprintln!("[acp] {}'s mode {mode} was refused: {error}", persona.id),
            }
        }
        if let Some(model) = model {
            match self.set_model(&model).await {
                Ok(info) if info.current_model_id != model => eprintln!(
                    "[acp] {} asked for model {model} and runs on {}",
                    persona.id, info.current_model_id
                ),
                Ok(_) => {}
                Err(error) => {
                    eprintln!("[acp] {}'s model {model} was refused: {error}", persona.id);
                }
            }
        }
        for (config_id, value) in self.settings_to_put_back(persona) {
            let _ = self.set_config(&config_id, &value).await;
        }
    }

    /// The teammate's effort and other settings its session opened without,
    /// each one the agent still offers.
    fn settings_to_put_back(&self, persona: &Persona) -> Vec<(String, String)> {
        let session = lock(&self.live.session);
        let configs = &session.info.configs;
        let effort = persona.effort_id.as_ref().and_then(|value| {
            configs
                .iter()
                .find(|config| {
                    config.category == Some(crate::contract::SessionConfigCategory::Effort)
                })
                .map(|config| (config.id.clone(), value.clone()))
        });
        effort
            .into_iter()
            .chain(
                persona
                    .config_choices
                    .iter()
                    .map(|(id, value)| (id.clone(), value.clone())),
            )
            .filter(|(id, value)| {
                // A launch effort is already the launch's (`efforts.rs`).
                !super::efforts::relaunches(&self.backend_id, id)
                    && configs.iter().any(|config| {
                        config.id == *id
                            && config.current_id.as_ref() != Some(value)
                            && config.options.iter().any(|option| option.id == *value)
                    })
            })
            .collect()
    }

    /// Sets one config option and takes the agent's whole answer back, since
    /// a change to one picker can move another.
    pub(super) async fn set_config(
        &self,
        config_id: &str,
        value: &str,
    ) -> Result<DriverInfo, String> {
        self.check_capability()?;
        // One statement each: a tuple would keep the first guard alive while
        // the second is taken, and `set_mode` reaches for the same two. Two
        // callers holding one of these each is a wedge nothing recovers from.
        let connection = lock(&self.live.connection).clone();
        let session_id = lock(&self.live.session).id.clone();
        let (Some(connection), Some(session_id)) = (connection, session_id) else {
            return Err("That agent is not connected.".to_string());
        };
        let answered = connection
            .send_request(SetSessionConfigOptionRequest::new(
                session_id.clone(),
                acp::SessionConfigId::new(config_id),
                acp::SessionConfigValueId::new(value),
            ))
            .block_task()
            .await
            .map_err(|error| format!("The agent refused that setting: {error}"))?;
        self.check_capability()?;
        self.apply_configs(&answered.config_options);
        Ok(self.live.publish_info())
    }

    fn apply_configs(&self, configs: &[acp::SessionConfigOption]) {
        let mut session = lock(&self.live.session);
        apply_configs_to_session(&mut session, &self.backend_id, configs);
    }
}

/// Starts the JSON-RPC connection on its own task and hands back the handle
/// every later call speaks through.
///
/// The SDK drives one connection from one future: handlers run on it, and the
/// closure it is given is what keeps it alive. So the closure does nothing but
/// pass the handle out and wait for the child's stdout to close, which is the
/// child exiting.
async fn connect(
    live: Arc<Live>,
    callback_workspace: Workspace,
    permission_wait: Duration,
    transport: ByteStreams<
        impl futures_util::AsyncWrite + Send + 'static,
        impl futures_util::AsyncRead + Send + 'static,
    >,
) -> Result<ConnectionTo<Agent>, String> {
    let (ready, started) = oneshot::channel();
    let updates = live.clone();
    let asked = live.clone();
    let read_workspace = callback_workspace.clone();
    let write_workspace = callback_workspace;
    let task_live = live.clone();
    let task = tokio::spawn(async move {
        let running = Client
            .v1()
            .name("Hotline")
            .on_receive_notification(
                move |notification: RawSessionUpdate, _cx| {
                    let live = updates.clone();
                    async move {
                        // Harness login is not a conversation, including unsolicited
                        // session/update notifications emitted by authenticate.
                        if !lock(&live.auth).as_ref().is_some_and(|a| a.running()) {
                            receive(&live, notification).await;
                        }
                        Ok(())
                    }
                },
                agent_client_protocol::on_receive_notification!(),
            )
            .on_receive_request(
                move |request: RequestPermissionRequest, responder, _cx| {
                    let live = asked.clone();
                    async move {
                        ask_permission(live, request, responder, permission_wait).await;
                        Ok(())
                    }
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: ReadTextFileRequest, responder, _cx| {
                    responder.respond(ReadTextFileResponse::new(read_text_file(
                        &read_workspace,
                        &request,
                    )?))
                },
                agent_client_protocol::on_receive_request!(),
            )
            .on_receive_request(
                async move |request: WriteTextFileRequest, responder, _cx| {
                    write_text_file(&write_workspace, &request)?;
                    responder.respond(WriteTextFileResponse::new())
                },
                agent_client_protocol::on_receive_request!(),
            )
            .connect_with(transport, async |cx: ConnectionTo<Agent>| {
                let _ = ready.send(cx.clone());
                cx.incoming_closed().await;
                Ok(())
            })
            .await;
        if let Err(error) = running {
            eprintln!("an ACP connection ended: {error}");
        }
        live.settle_permissions();
        // The child is gone, or hung up: its Hotline tools go with it, and
        // the MCP sessions it held on them end now rather than at the next
        // prompt, which starts it again instead of finding out by failing.
        lock(&live.served).take();
        live.fail(None);
    });
    *lock(&task_live.connection_task) = Some(task);
    started
        .await
        .map_err(|_| "The agent's connection ended before it opened.".to_string())
}

/// `session/update` as it comes off the wire, before it is read as one of the
/// updates the SDK knows. Subagents arrive as ACP's subagent updates
/// (agent-client-protocol#1992), and from older adapters and Codex's as that
/// RFD's earlier draft, which the SDK has no type for, and as ordinary
/// updates on sessions of their own.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, JsonRpcNotification)]
#[notification(method = "session/update")]
#[serde(rename_all = "camelCase")]
pub(super) struct RawSessionUpdate {
    pub(super) session_id: String,
    pub(super) update: Value,
}

/// A subagent's comings and goings, as the agent announces them on the
/// session that started it.
#[derive(Debug, PartialEq)]
pub(super) enum Announced {
    Spawned {
        child: String,
        title: String,
        task: String,
    },
    Ended {
        child: String,
        status: SubagentStatus,
    },
    /// What the subagent was told, as the RFD sends it: a `session_message`
    /// to the child session, apart from its announcement.
    Told { child: String, text: String },
}

/// The announcement in an update, if it is one. A client that takes
/// `clientCapabilities.subagents` gets the subagents RFD's
/// (agent-client-protocol#1992) `subagent_update`, as Claude's adapter sends
/// it from 0.100: the first names the child and says it runs, later ones its
/// work state, and `idle` with its stop reason is its end. Older adapters,
/// and Codex's, send the earlier draft's `subagent_spawned` and
/// `subagent_state_update`. The child's prompt comes as a `session_message`
/// on the child's own session, which is read only for a child announced here
/// (see [`Live::subagent`]).
pub(super) fn announced(update: &Value) -> Option<Announced> {
    let text = |key: &str| update.get(key).and_then(Value::as_str).map(str::trim);
    let kind = text("sessionUpdate")?;
    if kind == "session_message" {
        // A message into a child session: what it was told. One the child
        // sent is its own report, which its turn already said.
        let child = text("recipientSessionId").filter(|child| !child.is_empty())?;
        if text("senderSessionId") == Some(child) {
            return None;
        }
        let words: Vec<&str> = update
            .get("content")
            .and_then(Value::as_array)?
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect();
        return Some(Announced::Told {
            child: child.to_string(),
            text: words.join("\n\n"),
        });
    }
    let child = text(if kind == "subagent_update" {
        "sessionId"
    } else {
        "subagentSessionId"
    })
    .filter(|child| !child.is_empty())?
    .to_string();
    match kind {
        "subagent_spawned" => {
            let task = text("task").unwrap_or_default();
            Some(Announced::Spawned {
                // Unnamed, it is titled by the person's word for one.
                title: clip(
                    text("name")
                        .filter(|name| !name.is_empty())
                        .unwrap_or("Helper"),
                    TITLE_CHARS,
                ),
                // The adapter's own prompt is what the subagent was told; the
                // task is its summary of it.
                task: text("prompt")
                    .filter(|prompt| !prompt.is_empty())
                    .unwrap_or(task)
                    .to_string(),
                child,
            })
        }
        "subagent_update" => {
            let state = update
                .get("state")
                .and_then(|state| state.get("state"))
                .and_then(Value::as_str);
            let stop = update
                .get("state")
                .and_then(|state| state.get("stopReason"))
                .and_then(Value::as_str);
            match state {
                // Its work ended: how is the stop reason, and an end nobody
                // explained is an outcome nobody saw.
                Some("idle") => Some(Announced::Ended {
                    status: match stop {
                        Some("end_turn") => SubagentStatus::Done,
                        Some("error") => SubagentStatus::Failed,
                        _ => SubagentStatus::Cancelled,
                    },
                    child,
                }),
                Some("unknown") => Some(Announced::Ended {
                    status: SubagentStatus::Cancelled,
                    child,
                }),
                // Running, waiting on the person, or only new labels or a
                // directory: a child not yet known starts here.
                _ => Some(Announced::Spawned {
                    title: clip(
                        text("title")
                            .filter(|title| !title.is_empty())
                            .or_else(|| text("description").filter(|d| !d.is_empty()))
                            .unwrap_or("Helper"),
                        TITLE_CHARS,
                    ),
                    // The task comes as the child's own first message.
                    task: String::new(),
                    child,
                }),
            }
        }
        "subagent_state_update" => Some(Announced::Ended {
            status: match text("state")? {
                "completed" => SubagentStatus::Done,
                "failed" => SubagentStatus::Failed,
                // Disconnected is an outcome nobody saw, which a run that
                // outlived its process is too.
                _ => SubagentStatus::Cancelled,
            },
            child,
        }),
        _ => None,
    }
}

/// What Hotline asks of every agent in `initialize`'s client `_meta`:
/// Cursor's parameterized model picker, its base models with effort, context
/// and fast as settings of their own, in place of one model id per variant
/// (`claude-opus-5-5[context=300k,effort=medium,fast=false]`); and the
/// terminal extension (`terminal_output`), under which Claude's adapter says
/// of each command whether it is still running: a command it sent to the
/// background keeps its terminal open past its result, and closes it with a
/// `terminal_exit` when it ends (`backgrounded`). Hotline never names itself
/// as an editor's client here: that changes far more than these keys. An
/// agent that does not know a key ignores it.
pub(super) fn client_meta() -> acp::Meta {
    let mut meta = acp::Meta::new();
    meta.insert("parameterizedModelPicker".into(), Value::Bool(true));
    meta.insert("terminal_output".into(), Value::Bool(true));
    meta
}

pub(super) fn initialize_request() -> InitializeRequest {
    InitializeRequest::new(ProtocolVersion::V1).client_capabilities(
        // Hotline answers file reads and writes on the agent's behalf
        // so an agent that expects an editor to own the files gets
        // one. Login's PTY is desktop-owned, not an agent terminal tool.
        ClientCapabilities::new()
            .fs(FileSystemCapabilities::new()
                .read_text_file(true)
                .write_text_file(true))
            .auth(acp::AuthCapabilities::new().terminal(cfg!(unix)))
            // Subagents shown as sessions of their own, which each become a
            // run with its own transcript. An agent that does not know the
            // field keeps showing them as tool calls.
            .subagents(acp::SubagentCapabilities::new())
            // ACP's own compaction signal, which says a compaction the agent
            // runs by itself between turns for what it is (see `compaction`).
            // An agent that does not know it reports one as a tool call.
            .session(
                acp::ClientSessionCapabilities::new()
                    .compaction(acp::CompactionCapabilities::new()),
            )
            .meta(client_meta()),
    )
}

/// The teammate's granted folders as ACP `additionalDirectories`: absolute
/// paths, in the order the person granted them. Whether each may be changed
/// is not something the protocol can say; the harness's own permissions
/// decide, and Hotline's callbacks refuse a write to a read-only one.
fn granted_directories(persona: &Persona) -> Vec<PathBuf> {
    persona
        .folders
        .iter()
        .flatten()
        .map(|folder| PathBuf::from(&folder.path))
        .collect()
}

/// What the agent said it can do, including the input path we can use.
fn capabilities_of(
    initialized: &acp::InitializeResponse,
    steering: Option<Steering>,
) -> SessionCapabilities {
    let capabilities = &initialized.agent_capabilities;
    SessionCapabilities {
        active_input: steering.is_some(),
        load_session: capabilities.load_session,
        resume: capabilities.session_capabilities.resume.is_some(),
        fork: capabilities.session_capabilities.fork.is_some(),
        mcp_http: capabilities.mcp_capabilities.http,
        image: capabilities.prompt_capabilities.image,
        additional_directories: capabilities
            .session_capabilities
            .additional_directories
            .is_some(),
    }
}

/// The model, runtime mode, and effort pickers Hotline draws, out of whichever
/// shape the agent sent them in. Other ACP config selectors stay private to
/// the harness until Hotline has a contract for them.
///
/// ACP has a dedicated `modes` field and a generic `configOptions` list, and
/// agents differ over which they use — Cursor sends modes, Claude Code's
/// adapter sends config options. Reading both here is what lets the header
/// stop caring which agent it is talking to.
#[derive(Default)]
pub(super) struct Disposition {
    models: Vec<crate::contract::ConfigChoice>,
    pub(super) current_model_id: Option<String>,
    pub(super) model_config: Option<String>,
    model_label: Option<String>,
    pub(super) modes: Vec<crate::contract::ConfigChoice>,
    pub(super) current_mode_id: Option<String>,
    pub(super) mode_config: Option<String>,
    mode_label: Option<String>,
    pub(super) configs: Vec<crate::contract::SessionConfig>,
    pub(super) dedicated_modes: bool,
}

impl Disposition {
    /// What the agent offers, each picker with the value it opened on.
    pub(super) fn offer(&self) -> crate::contract::BackendOffer {
        crate::contract::BackendOffer {
            models: self.models.clone(),
            current_model_id: self.current_model_id.clone(),
            model_label: self.model_label.clone(),
            modes: self.modes.clone(),
            current_mode_id: self.current_mode_id.clone(),
            mode_label: self.mode_label.clone(),
            configs: self.configs.clone(),
        }
    }

    pub(super) fn of(
        modes: Option<&acp::SessionModeState>,
        configs: Option<&[acp::SessionConfigOption]>,
    ) -> Self {
        let mut disposition = Self {
            dedicated_modes: modes.is_some(),
            ..Self::default()
        };
        if let Some(state) = modes {
            disposition.modes = state
                .available_modes
                .iter()
                .map(|mode| crate::contract::ConfigChoice {
                    id: mode.id.0.to_string(),
                    name: mode.name.clone(),
                    description: mode.description.clone(),
                    group: None,
                    account: None,
                    efforts: None,
                    default_effort: None,
                    fast: None,
                    speeds: None,
                })
                .collect();
            disposition.current_mode_id = Some(state.current_mode_id.0.to_string());
        }
        for option in configs.unwrap_or_default() {
            let acp::SessionConfigKind::Select(select) = &option.kind else {
                continue;
            };
            let picker = choices_of(select);
            match option.category {
                Some(acp::SessionConfigOptionCategory::Model) => {
                    disposition.models = picker;
                    disposition.current_model_id = Some(select.current_value.0.to_string());
                    disposition.model_config = Some(option.id.0.to_string());
                    disposition.model_label = Some(option.name.clone());
                }
                Some(acp::SessionConfigOptionCategory::Mode) if !disposition.dedicated_modes => {
                    disposition.modes = picker;
                    disposition.current_mode_id = Some(select.current_value.0.to_string());
                    disposition.mode_config = Some(option.id.0.to_string());
                    disposition.mode_label = Some(option.name.clone());
                }
                // A yes-or-no thought setting (Cursor's `thinking`) is not
                // a level; it stays the harness's. One effort picker each.
                Some(acp::SessionConfigOptionCategory::ThoughtLevel)
                    if is_switch(&picker)
                        || disposition.configs.iter().any(|config| {
                            config.category == Some(crate::contract::SessionConfigCategory::Effort)
                        }) => {}
                Some(acp::SessionConfigOptionCategory::ThoughtLevel) => {
                    let picker = crate::models::tidy_efforts(picker);
                    disposition.configs.push(crate::contract::SessionConfig {
                        id: option.id.0.to_string(),
                        name: option.name.clone(),
                        category: Some(crate::contract::SessionConfigCategory::Effort),
                        current_id: Some(select.current_value.0.to_string()),
                        options: picker,
                        note: None,
                    });
                }
                Some(acp::SessionConfigOptionCategory::ModelConfig)
                    if option.id.0.eq_ignore_ascii_case("context") && picker.len() > 1 =>
                {
                    disposition.configs.push(crate::contract::SessionConfig {
                        id: option.id.0.to_string(),
                        name: option.name.clone(),
                        category: Some(crate::contract::SessionConfigCategory::Context),
                        current_id: Some(select.current_value.0.to_string()),
                        options: picker,
                        note: None,
                    });
                }
                // Under whatever category the adapter files it: Claude Code's
                // and older Codex adapters say it is a model setting, Codex's
                // from 2.x a category of its own (`speed`), which read as no
                // fast mode at all.
                Some(_) if is_fast_toggle(&option.id.0, &picker) => {
                    disposition.configs.push(crate::contract::SessionConfig {
                        id: option.id.0.to_string(),
                        name: option.name.clone(),
                        category: Some(crate::contract::SessionConfigCategory::Fast),
                        current_id: Some(select.current_value.0.to_string()),
                        options: picker,
                        note: option.description.as_deref().and_then(fast_note),
                    });
                }
                // Hotline has no stable UI contract for other model
                // sub-options or arbitrary ACP settings. They remain
                // harness-owned.
                Some(
                    acp::SessionConfigOptionCategory::Mode
                    | acp::SessionConfigOptionCategory::ModelConfig
                    | acp::SessionConfigOptionCategory::Other(_)
                    | _,
                )
                | None => {}
            }
        }
        disposition
    }
}

/// Merges an ACP config notification into the live driver state. Config
/// notifications carry the full set, so a ThoughtLevel change can be
/// reflected without disturbing a dedicated runtime mode or model picker.
pub(super) fn apply_configs_to_session(
    session: &mut Session,
    backend_id: &str,
    configs: &[acp::SessionConfigOption],
) {
    let disposition = Disposition::of(None, Some(configs));
    if disposition.model_config.is_some() {
        session.model_config = disposition.model_config;
        session.info.models = disposition.models;
        session.info.model_label = disposition.model_label;
        if let Some(current) = disposition.current_model_id {
            session.info.current_model_id = current;
        }
    } else {
        // ACP config notifications are the full set. A removed model option
        // must not leave an old picker and id usable in the room.
        session.model_config = None;
        session.info.models.clear();
        session.info.current_model_id.clear();
        session.info.model_label = None;
    }
    if disposition.mode_config.is_some() && !session.dedicated_modes {
        session.mode_config = disposition.mode_config;
        session.info.modes = disposition.modes;
        session.info.mode_label = disposition.mode_label;
        session.info.current_mode_id = disposition.current_mode_id;
    } else if !session.dedicated_modes {
        session.mode_config = None;
        session.info.modes.clear();
        session.info.current_mode_id = None;
        session.info.mode_label = None;
    }
    let before = std::mem::replace(&mut session.info.configs, disposition.configs);
    super::efforts::keep(backend_id, &before, &mut session.info.configs);
}

/// A model setting that is fast mode, as the adapters offer it to a client
/// without boolean settings: Claude Code's `fast` and Codex's `fast-mode`, a
/// select of `on` and `off`; Cursor's `fast`, of `false` and `true`.
fn is_fast_toggle(id: &str, picker: &[crate::contract::ConfigChoice]) -> bool {
    id.to_ascii_lowercase().contains("fast") && is_switch(picker)
}

/// A select of two values that are a yes and a no: `on` and `off`, or
/// `true` and `false`.
fn is_switch(picker: &[crate::contract::ConfigChoice]) -> bool {
    let mut values: Vec<&str> = picker.iter().map(|choice| choice.id.as_str()).collect();
    values.sort_unstable();
    values == ["off", "on"] || values == ["false", "true"]
}

/// Why fast mode cannot be had, from the setting's description: Claude
/// Code's adapter adds the reason after a dash while the account, plan or
/// model cannot use it ("Faster responses on supported models — requires
/// extra usage to be enabled for this account").
fn fast_note(description: &str) -> Option<String> {
    let (_, reason) = description.split_once(" — ")?;
    let reason = reason.trim();
    let mut letters = reason.chars();
    let first = letters.next()?;
    Some(first.to_uppercase().chain(letters).collect())
}

fn choices_of(select: &acp::SessionConfigSelect) -> Vec<crate::contract::ConfigChoice> {
    let options = match &select.options {
        acp::SessionConfigSelectOptions::Ungrouped(options) => options.clone(),
        acp::SessionConfigSelectOptions::Grouped(groups) => groups
            .iter()
            .flat_map(|group| group.options.clone())
            .collect(),
        _ => Vec::new(),
    };
    options
        .into_iter()
        .map(|option| crate::contract::ConfigChoice {
            id: option.value.0.to_string(),
            name: option.name,
            description: option.description,
            group: None,
            account: None,
            efforts: None,
            default_effort: None,
            fast: None,
            speeds: None,
        })
        .collect()
}
