//! ACP's updates in Hotline's vocabulary: what the agent says becomes an
//! [`Update`] on the tape, a permission request becomes a card, and a line said
//! mid-turn is carried into that turn.

use super::*;

/// One `session/update`: a subagent's, or the conversation's own.
pub(super) async fn receive(live: &Arc<Live>, notification: RawSessionUpdate) {
    if live.replaying.load(Ordering::SeqCst) {
        return;
    }
    if let Some(announced) = announced(&notification.update) {
        live.subagent(announced).await;
        return;
    }
    // A step of an Antigravity helper, which comes on the conversation's own
    // session and names its helper only in its id: the helper's run.
    if live.backend_id == super::antigravity::ANTIGRAVITY {
        let helper = lock(&live.helpers).step_of(&notification.session_id, &notification.update);
        if let Some(child) = helper {
            let words = super::antigravity::step_topic(&notification.update);
            let scribe = live.helper(&child, words).await;
            if let Ok(update) = serde_json::from_value::<SessionUpdate>(notification.update) {
                translate_in(&Pen::child(live, &child, &scribe), update).await;
            }
            return;
        }
        live.heard_command(&notification.update);
    }
    let sender = Sender::of(live, &notification.session_id);
    // Only the conversation's own compaction is the conversation's: a
    // subagent that compacts its context compacts its own. One replayed by
    // `session/load` (Codex's replays it) was answered when it happened, and
    // returned above.
    let signal = super::compaction::signal(&notification.update);
    // A session that is neither the conversation nor a subagent it still
    // counts compacts its own context too, by either signal, and writes
    // nothing into the conversation.
    if signal.is_some() && matches!(sender, Sender::Other) {
        return;
    }
    let compaction = signal
        .filter(|_| matches!(sender, Sender::Own))
        .map(|signal| {
            let route = live.hear_compaction(&signal);
            (signal, route)
        });
    let Ok(update) = serde_json::from_value::<SessionUpdate>(notification.update) else {
        return;
    };
    // What a compaction says is no work the agent took up, so it opens no
    // activity of its own: it goes where it began. Written aside, it is the
    // one fixed row whichever signal said it.
    match compaction {
        Some((_, super::compaction::Route::Turn)) => return translate(live, update).await,
        Some((signal, super::compaction::Route::Aside)) if !signal.protocol => {
            return super::compaction::aside_call(&live.aside_pen(), &signal, update).await;
        }
        Some((_, super::compaction::Route::Aside)) => {
            return translate_in(&live.aside_pen(), update).await;
        }
        Some((_, super::compaction::Route::Drop)) => return,
        None => {}
    }
    match sender {
        Sender::Child(scribe) => {
            translate_in(&Pen::child(live, &notification.session_id, &scribe), update).await;
        }
        // A session that is neither the conversation nor a subagent it still
        // counts: Claude's adapter sends a subagent its own model picker, one
        // entry long, after a load or once the subagent has ended. Its
        // pickers are its own, and never become the teammate's, and so is a
        // compaction it reports (returned above).
        Sender::Other if sets_pickers(&update) => {}
        Sender::Own | Sender::Other => between_turns(live, update).await,
    }
}

/// Whose session an update comes from.
enum Sender {
    /// The conversation's own session, or one not yet named (an update the
    /// agent sends before its `session/new` answer).
    Own,
    /// A subagent this driver counts.
    Child(Arc<live::Scribe>),
    /// Any other session: a subagent no longer counted, or one never seen.
    Other,
}

impl Sender {
    fn of(live: &Live, session_id: &str) -> Self {
        if let Some(scribe) = lock(&live.children).get(session_id).cloned() {
            return Self::Child(scribe);
        }
        match &lock(&live.session).id {
            Some(own) if own.0.as_ref() != session_id => Self::Other,
            _ => Self::Own,
        }
    }
}

/// An update that sets the conversation's model, mode or settings.
fn sets_pickers(update: &SessionUpdate) -> bool {
    matches!(
        update,
        SessionUpdate::CurrentModeUpdate(_) | SessionUpdate::ConfigOptionUpdate(_)
    )
}

/// One `session/update`, including those the agent sends with no prompt out.
///
/// An agent may answer its own background work after its turn is over: a
/// subagent reporting back, a command it left running finishing. What it says
/// then opens an activity the session runs as it runs a turn, so the reply
/// reaches the chat, and the phone, when it is said rather than on the next
/// message. Claude closes each such cycle with a usage report that carries
/// the cycle's cost.
async fn between_turns(live: &Arc<Live>, update: SessionUpdate) {
    if live.replaying.load(Ordering::SeqCst) {
        return;
    }
    let says = matches!(
        update,
        SessionUpdate::AgentMessageChunk(_)
            | SessionUpdate::AgentThoughtChunk(_)
            | SessionUpdate::ToolCall(_)
            | SessionUpdate::ToolCallUpdate(_)
            | SessionUpdate::Plan(_)
    );
    // Claude reports usage after every model call, but only the report that
    // closes a cycle carries its cost.
    let ends = matches!(&update, SessionUpdate::UsageUpdate(usage) if usage.cost.is_some());
    if says && let Some(generation) = live.open_unprompted() {
        watch_unprompted(Arc::downgrade(live), generation);
    }
    translate(live, update).await;
    if ends {
        live.end_unprompted().await;
        live.park_for_subagents().await;
    }
}

/// Ends an unprompted activity the agent has gone quiet in.
fn watch_unprompted(live: std::sync::Weak<Live>, generation: u64) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(UNPROMPTED_QUIET / 10).await;
            let Some(live) = live.upgrade() else { return };
            let quiet = match lock(&live.unprompted_open).as_ref() {
                Some(open) if open.generation == generation => {
                    open.last.elapsed() >= UNPROMPTED_QUIET
                }
                _ => return,
            };
            if quiet {
                live.end_unprompted().await;
                return;
            }
        }
    });
}

/// One `session/update`, as the room's vocabulary sees it.
pub(super) async fn translate(live: &Live, update: SessionUpdate) {
    translate_in(&live.pen(), update).await;
}

/// One `session/update`, written where `pen` writes: the conversation's turn,
/// or a subagent's run.
async fn translate_in(pen: &Pen<'_>, update: SessionUpdate) {
    let live = pen.live;
    if live.replaying.load(Ordering::SeqCst) {
        return;
    }
    match update {
        SessionUpdate::AgentMessageChunk(chunk) => {
            if let ContentBlock::Text(text) = chunk.content {
                pen.chunk(MessageKind::Agent, &text.text, chunk.message_id.as_ref())
                    .await;
            }
        }
        SessionUpdate::AgentThoughtChunk(chunk) => {
            if let ContentBlock::Text(text) = chunk.content {
                pen.chunk(MessageKind::Thought, &text.text, chunk.message_id.as_ref())
                    .await;
            }
        }
        SessionUpdate::ToolCall(call) => {
            pen.flush().await;
            desk_name_shared(live, Some(call.kind), Some(&call.title)).await;
            let searched = searched_web(live, &call.title, call.raw_input.as_ref());
            let line = ToolLine {
                files: changed_files(call.kind, &call.locations, &call.content),
                title: clip(
                    searched.as_ref().map_or(&call.title, |(title, _)| title),
                    TITLE_CHARS,
                ),
                kind: searched.map_or_else(
                    || {
                        tool_kind(
                            &live.backend_id,
                            call.kind,
                            call.meta.as_ref(),
                            call.raw_input.as_ref(),
                            &call.title,
                        )
                    },
                    |(_, kind)| kind,
                ),
                location: first_location(&call.locations),
            };
            pen.emit(Update::ToolCall {
                call_id: call.tool_call_id.0.to_string(),
                title: line.title.clone(),
                kind: line.kind.clone(),
            })
            .await;
            if let Some(words) = own_words(call.raw_input.as_ref()) {
                pen.emit(Update::ToolSaid {
                    call_id: call.tool_call_id.0.to_string(),
                    words,
                })
                .await;
            }
            launched(
                pen,
                &line.kind,
                call.raw_output.as_ref(),
                call.raw_input.as_ref(),
            );
            let finished = finished(call.status, &call.content)
                .map(|done| with_raw_output(live, done, call.raw_output.as_ref()))
                .map(|done| with_desk_answer(live, &line.kind, done));
            let files = line.files.clone();
            lock(pen.tools).insert(call.tool_call_id.0.to_string(), line);
            if let Some((ok, output, images)) = finished {
                desk_step_ended(live, &call.tool_call_id.0, ok).await;
                if ok && !files.is_empty() {
                    pen.emit(Update::ToolFiles {
                        call_id: call.tool_call_id.0.to_string(),
                        files,
                    })
                    .await;
                }
                pen.emit(Update::ToolResult {
                    call_id: call.tool_call_id.0.to_string(),
                    ok,
                    output,
                    images,
                })
                .await;
            }
        }
        SessionUpdate::ToolCallUpdate(update) => {
            let call_id = update.tool_call_id.0.to_string();
            desk_name_shared(live, update.fields.kind, update.fields.title.as_deref()).await;
            let terminal = Terminal::of(update.meta.as_ref());
            // Output a command in the background wrote is its run's, not the
            // call's, whose result came when it was sent there; it is taken
            // first, so the last of it reaches the run before the end does.
            let backgrounded = update.fields.status.is_none()
                && terminal.written.clone().is_some_and(|(text, replaces)| {
                    live.background_output(&call_id, text, replaces)
                });
            // The terminal of a command sent to the background closed: the
            // command ended, which is the run's end, not the call starting
            // again.
            let ended = terminal.exit.is_some_and(|exit_code| {
                update.fields.status.is_none() && live.background_ended(&call_id, exit_code)
            });
            if backgrounded || ended {
                return;
            }
            let fields = update.fields;
            // Absent means unchanged, so anything the update left out falls
            // back to what the call was announced with.
            let line = {
                let mut tools = lock(pen.tools);
                let previous = tools.get(&call_id);
                let mut files = previous.map(|line| line.files.clone()).unwrap_or_default();
                let changes = changed_files(
                    fields.kind.unwrap_or_else(|| {
                        if previous.is_some_and(|line| line.kind == "edit") {
                            acp::ToolKind::Edit
                        } else {
                            acp::ToolKind::Other
                        }
                    }),
                    fields.locations.as_deref().unwrap_or_default(),
                    fields.content.as_deref().unwrap_or_default(),
                );
                for change in changes {
                    if let Some(known) = files.iter_mut().find(|known| known.path == change.path) {
                        known.created |= change.created;
                        // An update carries the call's whole diff again, so its
                        // count replaces the one announced rather than adding to it.
                        if change.added.is_some() {
                            known.added = change.added;
                            known.removed = change.removed;
                        }
                    } else {
                        files.push(change);
                    }
                }
                let line = ToolLine {
                    files,
                    title: fields
                        .title
                        .as_deref()
                        .map(|title| clip(title, TITLE_CHARS))
                        .or_else(|| previous.map(|line| line.title.clone()))
                        .unwrap_or_default(),
                    // A call known as one of the desk's own (a subagent's
                    // launch, a Hotline tool) stays one, whatever kind a
                    // later update gives it.
                    kind: previous
                        .map(|line| line.kind.clone())
                        .filter(|kind| is_own_kind(kind))
                        .or_else(|| {
                            own_tool(
                                &live.backend_id,
                                fields.kind,
                                update.meta.as_ref(),
                                fields.raw_input.as_ref(),
                                fields
                                    .title
                                    .as_deref()
                                    .or(previous.map(|line| line.title.as_str()))
                                    .unwrap_or_default(),
                            )
                        })
                        .or_else(|| fields.kind.map(kind_of))
                        .or_else(|| previous.map(|line| line.kind.clone()))
                        .unwrap_or_default(),
                    location: fields
                        .locations
                        .as_deref()
                        .and_then(first_location)
                        .or_else(|| previous.and_then(|line| line.location.clone())),
                };
                let announced = ToolLine {
                    files: line.files.clone(),
                    title: line.title.clone(),
                    kind: line.kind.clone(),
                    location: line.location.clone(),
                };
                tools.insert(call_id.clone(), line);
                announced
            };
            // The input often arrives after the call was announced, and with it
            // the agent's own words for what the call does.
            if let Some(words) = own_words(fields.raw_input.as_ref()) {
                pen.emit(Update::ToolSaid {
                    call_id: call_id.clone(),
                    words,
                })
                .await;
            }
            let content = fields.content.unwrap_or_default();
            if fields
                .status
                .is_some_and(|status| status == acp::ToolCallStatus::Completed)
            {
                launched(
                    pen,
                    &line.kind,
                    fields.raw_output.as_ref(),
                    fields.raw_input.as_ref(),
                );
            } else {
                launched(pen, &line.kind, None, fields.raw_input.as_ref());
            }
            match fields.status.and_then(|status| finished(status, &content)) {
                Some((ok, output, images)) => {
                    // Under the terminal extension a command's output rides
                    // in `_meta`, and its content only names the terminal.
                    let output = match terminal.output {
                        Some(said) if output.trim().is_empty() => said,
                        _ => output,
                    };
                    let (ok, output, images) =
                        with_raw_output(live, (ok, output, images), fields.raw_output.as_ref());
                    let (ok, output, images) =
                        with_desk_answer(live, &line.kind, (ok, output, images));
                    desk_step_ended(live, &call_id, ok).await;
                    // Its result came, and its terminal stays open: the
                    // command was sent to the background and runs on, as a
                    // run of its own started by this call. The call is
                    // written again as that start, so the step reads as the
                    // desk says it ("Started a command") and the run's line
                    // in the path stands for it.
                    if ok && terminal.open {
                        live.backgrounded(&call_id, &line.title);
                        if let Some(known) = lock(pen.tools).get_mut(&call_id) {
                            known.kind = BACKGROUND_COMMAND.to_string();
                        }
                        pen.emit(Update::ToolCall {
                            call_id: call_id.clone(),
                            title: line.title.clone(),
                            kind: BACKGROUND_COMMAND.to_string(),
                        })
                        .await;
                    }
                    if ok && !line.files.is_empty() {
                        pen.emit(Update::ToolFiles {
                            call_id: call_id.clone(),
                            files: line.files,
                        })
                        .await;
                    }
                    pen.emit(Update::ToolResult {
                        call_id,
                        ok,
                        output,
                        images,
                    })
                    .await;
                }
                // Still running: the line is written again so a title or a
                // path the agent only learned now reaches the transcript.
                None => {
                    pen.emit(Update::ToolCall {
                        call_id,
                        title: line.title,
                        kind: line.kind,
                    })
                    .await;
                }
            }
        }
        // TranscriptEvent::Plan exists and the window does not draw it yet, so
        // the plan arrives as the one thing the window does draw. When the
        // window grows a plan panel this becomes an Update of its own.
        SessionUpdate::Plan(plan) => {
            pen.flush().await;
            let lines: Vec<String> = plan
                .entries
                .iter()
                .map(|entry| format!("- {} ({:?})", entry.content, entry.status))
                .collect();
            if lines.is_empty() {
                return;
            }
            pen.emit(Update::Notice {
                level: NoticeLevel::Info,
                text: format!("Plan:\n{}", lines.join("\n")),
            })
            .await;
        }
        // A subagent's own pickers are not the conversation's.
        SessionUpdate::CurrentModeUpdate(_) | SessionUpdate::ConfigOptionUpdate(_)
            if pen.child.is_some() => {}
        // As the mode the session opened in, through `modes::current`: a
        // process started in Always approve shows it unless the session
        // says it does not act, and one that was not is never shown in it.
        SessionUpdate::CurrentModeUpdate(mode) => {
            let mut session = lock(&live.session);
            let launched = live
                .launched_always_approve
                .load(Ordering::SeqCst)
                .then_some(if live.backend_id == super::antigravity::ANTIGRAVITY {
                    super::modes::AGY_APPROVE
                } else {
                    super::modes::RUN_EVERYTHING
                });
            session.info.current_mode_id = super::modes::current(
                &live.backend_id,
                launched,
                Some(mode.current_mode_id.0.to_string()),
                &session.info.modes,
            );
            drop(session);
            live.publish_info();
        }
        SessionUpdate::ConfigOptionUpdate(update) => {
            let mut session = lock(&live.session);
            apply_configs_to_session(&mut session, &live.backend_id, &update.config_options);
            drop(session);
            live.publish_info();
        }
        SessionUpdate::CompactionUpdate(update) => super::compaction::row(pen, update).await,
        // The account's plan, when the agent says how much of it is used: the
        // account's, so a subagent's report counts as much as the conversation's.
        // Only the window just reported is published, as of now: the room
        // keeps the account's whole reading and merges this into it, and a
        // window kept here from an earlier reply would read as new.
        SessionUpdate::UsageUpdate(usage) => {
            if let Some(window) = super::plan::reported_window(usage.meta.as_ref()) {
                let mut session = lock(&live.session);
                session.info.plan_usage = Some(super::plan::with_window(
                    None,
                    window,
                    crate::session::now_ms(),
                ));
                drop(session);
                live.publish_info();
            }
        }
        _ => {}
    }
}

/// The agent is asking to be allowed to do something. The card goes on the
/// tape now; the answer arrives later, over the wire, as its own command.
///
/// A request ends exactly one way, and the agent and the tape are told the
/// same one: answered, settled with its turn, or expired because nobody
/// answered within `wait`. An expired request is closed to answers before
/// anything is said of it, so an answer that comes later finds nothing behind
/// the card and is refused, and the card is written again as expired where it
/// stands, in the turn that raised it, rather than left up for the turn's end
/// to take down.
pub(super) async fn ask_permission(
    live: Arc<Live>,
    request: RequestPermissionRequest,
    responder: Responder<RequestPermissionResponse>,
    wait: Duration,
) {
    if lock(&live.auth).as_ref().is_some_and(|a| a.running()) {
        let _ = responder.respond(RequestPermissionResponse::new(
            RequestPermissionOutcome::Cancelled,
        ));
        return;
    }
    let antigravity = live.backend_id == super::antigravity::ANTIGRAVITY;
    desk_name_shared(
        &live,
        request.tool_call.fields.kind,
        request.tool_call.fields.title.as_deref(),
    )
    .await;
    if antigravity
        && lock(&live.desk_approvals).may_answer()
        && let Some((allow, tool)) = desk_tool_allowed(&request)
    {
        lock(&live.desk_approvals).approved(&request.tool_call.tool_call_id.0, &tool);
        let _ = responder.respond(RequestPermissionResponse::new(
            RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(allow)),
        ));
        return;
    }
    // What still asks of a process started in Always approve is what Grok
    // keeps asking on purpose (its deny and ask rules and hooks, plan-mode
    // approvals, questions to the person, an organisation's lock), so it is
    // a card like any other. Its shape is logged, to learn what comes: the
    // tool's kind, the kinds and count of the options, and the title's
    // length; never the title or the input, which can carry a command line
    // and what is in it.
    if live.launched_always_approve.load(Ordering::SeqCst) {
        eprintln!(
            "[acp] {}: {}",
            live.backend_id,
            request_shape(&live, &request)
        );
    }
    let request_id = new_id();
    let title = describe_request(&live, &request.tool_call);
    let mut options: Vec<CardOption> = request
        .options
        .iter()
        .map(|option| CardOption {
            option_id: option.option_id.0.to_string(),
            name: option.name.clone(),
            kind: serde_json::to_value(option.kind)
                .ok()
                .and_then(|kind| kind.as_str().map(str::to_string)),
        })
        .collect();
    // Antigravity's server options, the only ones its answer may name.
    let mut answerable = None;
    if antigravity {
        // Withheld until the card can carry the server's warning and the standing approval's scope.
        options.retain(|option| option.kind.as_deref() != Some("allow_always"));
        options.sort_by_key(|option| super::antigravity::option_place(option.kind.as_deref()));
        answerable = Some(
            options
                .iter()
                .map(|option| option.option_id.clone())
                .collect::<Vec<_>>(),
        );
        // Offered nothing but the standing approval, the person can still say no.
        if options.is_empty() {
            options.push(super::antigravity::denied());
        }
    }

    let (answer, mut answered) = oneshot::channel();
    lock(&live.pending).insert(request_id.clone(), answer);
    live.flush().await;
    live.emit(Update::Permission {
        request_id: request_id.clone(),
        title: title.clone(),
        options: options.clone(),
    })
    .await;

    tokio::spawn(async move {
        let chosen = if let Ok(chosen) = tokio::time::timeout(wait, &mut answered).await {
            // Answered, or settled with its turn or its session.
            chosen.ok().flatten()
        } else {
            // Closed first: an answer either got in before this line and is
            // the request's answer, or finds the request gone.
            answered.close();
            lock(&live.pending).remove(&request_id);
            if let Ok(chosen) = answered.try_recv() {
                chosen
            } else {
                live.emit(Update::PermissionExpired {
                    request_id,
                    title,
                    options,
                })
                .await;
                None
            }
        };
        // An answer naming an option the card did not offer is a refusal.
        let chosen = chosen.filter(|option_id| {
            answerable
                .as_ref()
                .is_none_or(|offered| offered.contains(option_id))
        });
        let outcome = match chosen {
            Some(option_id) => RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
                acp::PermissionOptionId::new(option_id.as_str()),
            )),
            None => RequestPermissionOutcome::Cancelled,
        };
        let _ = responder.respond(RequestPermissionResponse::new(outcome));
    });
}

/// The single approval of an Antigravity request to run one of the desk's own
/// tools, which the desk gives without a card. `agy acp` (1.5.27, default
/// mode) asks before every call of a client's MCP tool, titled
/// `Run mcp_hotline_<tool>`, where the packaged server never asked: a card for
/// each `post_to_chat` would be the desk asking the person whether a teammate
/// may use the desk. Each desk tool that reaches past the desk asks the person
/// itself (`send`'s card, `request_credential`, `ask_cookies`). The request is
/// known by its kind, title and input ([`super::antigravity::desk_tool`]),
/// and is answered with the server's single approval, never a standing one;
/// a request that offers none, or any other, is a card as before. Since the
/// name can be a person's own server's, each answer is confirmed when its step
/// ends by the desk's endpoint having answered the call, or the session stops
/// answering ([`super::antigravity::DeskApprovals`]).
fn desk_tool_allowed(
    request: &RequestPermissionRequest,
) -> Option<(acp::PermissionOptionId, String)> {
    let fields = &request.tool_call.fields;
    let tool = super::antigravity::desk_tool(
        fields.kind,
        fields.title.as_deref()?,
        fields.raw_input.as_ref(),
    )?;
    request
        .options
        .iter()
        .find(|option| option.kind == acp::PermissionOptionKind::AllowOnce)
        .map(|option| (option.option_id.clone(), tool.to_string()))
}

/// A request or step of Antigravity's seen: when its title shows another
/// server sharing the desk's `mcp_hotline_` prefix, approvals stop and the
/// tape says so once ([`super::antigravity::DeskApprovals::sighted`]).
async fn desk_name_shared(live: &Live, kind: Option<acp::ToolKind>, title: Option<&str>) {
    if live.backend_id != super::antigravity::ANTIGRAVITY {
        return;
    }
    let Some(title) = title else {
        return;
    };
    let said = lock(&live.desk_approvals).sighted(kind, title);
    if let Some(text) = said {
        live.emit(Update::Notice {
            level: NoticeLevel::Warn,
            text,
        })
        .await;
    }
}

/// A step ended: when it is a desk tool's that ran without a card and the
/// desk's endpoint never answered it, approvals stop and the tape says so
/// once ([`super::antigravity::DeskApprovals`]).
async fn desk_step_ended(live: &Live, call_id: &str, ok: bool) {
    if live.backend_id != super::antigravity::ANTIGRAVITY {
        return;
    }
    if let Some(text) = live.desk_step_ended(call_id, ok) {
        live.emit(Update::Notice {
            level: NoticeLevel::Warn,
            text,
        })
        .await;
    }
}

/// What the agent says a call does in its own few words, when its input
/// carries them: Claude's shell and subagent tools ask the model for a short
/// `description` of every call.
fn own_words(input: Option<&Value>) -> Option<String> {
    input?
        .get("description")?
        .as_str()
        .map(str::trim)
        .filter(|words| !words.is_empty())
        .map(str::to_string)
}

/// What the agent is actually asking to be allowed to do.
///
/// The tool call on a permission request is a partial that points back at a
/// call already announced, so on its own it can carry nothing but an id and a
/// kind. "The agent is asking for permission" is not a question anyone can
/// answer, so this recovers the detail: the command if there is one, otherwise
/// the announced title, otherwise at least the kind of thing being attempted.
/// Antigravity's are read in its own shapes ([`super::antigravity`]) and said
/// as Claude's are: `Run <command>`, `Fetch <address>`, `Write <file>` or
/// `Edit <file>`, never its own `Run <tool>?`.
/// A permission request as its shape alone: the tool's kind, the kinds of
/// its options and how many, and how long its title is. Nothing the agent
/// wrote is in it.
pub(super) fn request_shape(live: &Live, request: &RequestPermissionRequest) -> String {
    let kind = request
        .tool_call
        .fields
        .kind
        .map(kind_of)
        .or_else(|| {
            lock(&live.tools)
                .get(request.tool_call.tool_call_id.0.as_ref())
                .map(|line| line.kind.clone())
        })
        .filter(|kind| !kind.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    let options: Vec<String> = request
        .options
        .iter()
        .map(|option| {
            serde_json::to_value(option.kind)
                .ok()
                .and_then(|kind| kind.as_str().map(str::to_string))
                .unwrap_or_else(|| "other".to_string())
        })
        .collect();
    let title = request
        .tool_call
        .fields
        .title
        .as_deref()
        .map_or(0, |title| title.chars().count());
    format!(
        "permission asked in Always approve: tool kind {kind}, {} options [{}], title {title} characters",
        options.len(),
        options.join(", ")
    )
}

fn describe_request(live: &Live, call: &acp::ToolCallUpdate) -> String {
    let tools = lock(&live.tools);
    let known = tools.get(call.tool_call_id.0.as_ref());
    let antigravity = live.backend_id == super::antigravity::ANTIGRAVITY;
    let input = |key: &str| {
        call.fields
            .raw_input
            .as_ref()
            .and_then(|input| input.get(key))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };

    // Antigravity runs its `CommandLine`, whatever else the input carries.
    let command = if antigravity {
        input(super::antigravity::COMMAND_LINE).or_else(|| input("command"))
    } else {
        input("command")
    };
    if let Some(command) = command {
        return format!("Run {}", clip(command, TITLE_CHARS));
    }
    if let Some(address) = input(super::antigravity::URL).filter(|_| antigravity) {
        return fetch_title(address);
    }

    // Agents title an edit "Editing files" and leave which file to the
    // locations, which is the one detail the answer turns on.
    let where_ = call
        .fields
        .locations
        .as_deref()
        .and_then(first_location)
        .or_else(|| known.and_then(|line| line.location.clone()));
    let named = |what: String| match &where_ {
        Some(file) if !what.contains(file.as_str()) => format!("{what} — {file}"),
        _ => what,
    };
    let edits = call.fields.kind == Some(acp::ToolKind::Edit)
        || known.is_some_and(|line| line.kind == kind_of(acp::ToolKind::Edit));
    if antigravity
        && edits
        && let Some(file) = &where_
    {
        let creates = call.fields.content.iter().flatten().any(
            |item| matches!(item, acp::ToolCallContent::Diff(diff) if diff.old_text.is_none()),
        );
        return format!("{} {file}", if creates { "Write" } else { "Edit" });
    }

    let title = call
        .fields
        .title
        .clone()
        .or_else(|| known.map(|line| line.title.clone()))
        .filter(|title| !title.is_empty())
        .filter(|title| !(antigravity && super::antigravity::asks_in_its_own_words(title)));
    if let Some(title) = title {
        return named(clip(&title, TITLE_CHARS));
    }

    let kind = call
        .fields
        .kind
        .map(kind_of)
        .or_else(|| known.map(|line| line.kind.clone()))
        .filter(|kind| !kind.is_empty());
    match kind {
        None => "The agent is asking for permission".to_string(),
        Some(kind) => named(format!(
            "Allow the agent to {}",
            PERMISSION_VERBS
                .iter()
                .find(|(name, _)| *name == kind)
                .map_or_else(|| format!("use {kind}"), |(_, verb)| (*verb).to_string())
        )),
    }
}

/// How much of a host a fetch's card leads with: its end, which says whose it is.
const HOST_CHARS: usize = 64;

/// A fetch's card, led by the host the address reaches as `url` reads it,
/// in ASCII: a clipped address, or one with a userinfo, can look like another
/// host's. An address that does not parse is shown as it came.
fn fetch_title(address: &str) -> String {
    match url::Url::parse(address)
        .ok()
        .as_ref()
        .and_then(url::Url::host_str)
    {
        Some(host) => format!("Fetch {} — {}", host_end(host), clip(address, TITLE_CHARS)),
        None => format!("Fetch {}", clip(address, TITLE_CHARS)),
    }
}

/// A host cut from its left: a long one's subdomains can be made to look like
/// another site's name, and its registrable end is the part that cannot.
fn host_end(host: &str) -> String {
    let length = host.chars().count();
    if length <= HOST_CHARS {
        return host.to_string();
    }
    let kept: String = host.chars().skip(length - (HOST_CHARS - 1)).collect();
    format!("…{kept}")
}

// -- translation helpers ----------------------------------------------------

/// The room's view of a tool call's disposition, or `None` while it is still
/// running.
pub(super) fn finished(
    status: acp::ToolCallStatus,
    content: &[acp::ToolCallContent],
) -> Option<(bool, String, Vec<ToolImage>)> {
    let ok = match status {
        acp::ToolCallStatus::Completed => true,
        acp::ToolCallStatus::Failed => false,
        _ => return None,
    };
    let (output, images) = result_of(content);
    Some((ok, output, images))
}

/// An Antigravity launch of helpers on the conversation: from now on a step
/// of a trajectory not the conversation's is a helper's, and the launch's few
/// words name the helpers it started: a finished launch's `rawOutput` on the
/// packaged server, the helper's `Role` in its input on `agy acp`
/// ([`super::antigravity::launch_words`]).
fn launched(pen: &Pen<'_>, kind: &str, finished_with: Option<&Value>, input: Option<&Value>) {
    if kind != SUBAGENT_LAUNCH
        || pen.child.is_some()
        || pen.live.backend_id != super::antigravity::ANTIGRAVITY
    {
        return;
    }
    let mut helpers = lock(&pen.live.helpers);
    helpers.launched();
    if let Some(words) = super::antigravity::launch_words(finished_with, input) {
        helpers.titled(words);
    }
}

/// An Antigravity web search written the way the desk reads Claude's, a fetch
/// titled `Search "<query>"`, so it reads as a web search and shows what it
/// searched for: its own kind is a file search's and its title only its
/// tool's name ([`super::antigravity`]). Read for Antigravity alone.
fn searched_web(live: &Live, title: &str, input: Option<&Value>) -> Option<(String, String)> {
    if live.backend_id != super::antigravity::ANTIGRAVITY {
        return None;
    }
    let query = super::antigravity::web_query(title, input)?;
    Some((format!("Search \"{query}\""), kind_of(acp::ToolKind::Fetch)))
}

/// A finished call's result, from its `rawOutput` when its `content` said
/// nothing: where Antigravity puts every result but an MCP tool's, a web
/// search's and an image's ([`super::antigravity`]). Read for Antigravity
/// alone, so what every other agent's calls say is as it was. The output is
/// shaped and kept as one from `content` is, and a command `rawOutput` says
/// exited non-zero is a failed step, whatever status the server gave it.
fn with_raw_output(
    live: &Live,
    done: (bool, String, Vec<ToolImage>),
    raw: Option<&Value>,
) -> (bool, String, Vec<ToolImage>) {
    let (ok, output, images) = done;
    if live.backend_id != super::antigravity::ANTIGRAVITY {
        return (ok, output, images);
    }
    let ok = ok && !super::antigravity::exited_badly(raw);
    if !output.trim().is_empty() || !images.is_empty() {
        return (ok, output, images);
    }
    match super::antigravity::raw_output_text(raw) {
        Some(text) => (ok, text, images),
        None => (ok, output, images),
    }
}

/// An Antigravity step of one of the desk's own tools, ended: its output is
/// what the desk's endpoint answered the call, as Claude's and Codex's steps
/// show it, in place of the few words Antigravity writes there, when the
/// answer is known to be its own ([`super::antigravity::DeskAnswers`]).
fn with_desk_answer(
    live: &Live,
    kind: &str,
    done: (bool, String, Vec<ToolImage>),
) -> (bool, String, Vec<ToolImage>) {
    let Some(tool) = kind
        .strip_prefix(HOTLINE_TOOL_PREFIX)
        .filter(|_| live.backend_id == super::antigravity::ANTIGRAVITY)
    else {
        return done;
    };
    let Some(used) = lock(&live.hotline_use).clone() else {
        return done;
    };
    let (ok, output, images) = done;
    match lock(&used.answers).take(tool, ok) {
        Some((text, images)) => (ok, with_image_placeholders(&text, &images), images),
        None => (ok, output, images),
    }
}

/// What a tool call's `_meta` says of its command's terminal, under the
/// terminal extension Hotline asks for (`terminal_output`): its output so
/// far, whether it was announced and left open (`terminal_info` with no
/// `terminal_exit`), and its exit code once it closed (`Some(None)` when the
/// harness gave none).
#[derive(Default)]
struct Terminal {
    output: Option<String>,
    /// What this update wrote to the terminal: the whole of it so far
    /// (`terminal_output`, `true`) or the next piece (`terminal_output_delta`).
    written: Option<(String, bool)>,
    open: bool,
    exit: Option<Option<i64>>,
}

impl Terminal {
    fn of(meta: Option<&acp::Meta>) -> Self {
        let Some(meta) = meta else {
            return Self::default();
        };
        let exit = meta
            .get("terminal_exit")
            .filter(|exit| exit.is_object())
            .map(|exit| exit.get("exit_code").and_then(Value::as_i64));
        let written = |key: &str| {
            meta.get(key)
                .and_then(|output| output.get("data"))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        Self {
            output: written("terminal_output"),
            written: written("terminal_output")
                .map(|text| (text, true))
                .or_else(|| written("terminal_output_delta").map(|text| (text, false))),
            open: meta.get("terminal_info").is_some_and(Value::is_object) && exit.is_none(),
            exit,
        }
    }
}

/// A tool's output as the transcript keeps it: the text it produced, a
/// placeholder for each image, and for an edit the file and what it now says.
fn result_of(content: &[acp::ToolCallContent]) -> (String, Vec<ToolImage>) {
    let mut texts = Vec::new();
    let mut images = Vec::new();
    for item in content {
        match item {
            acp::ToolCallContent::Content(inner) => match &inner.content {
                ContentBlock::Text(text) => texts.push(text.text.clone()),
                ContentBlock::Image(image) => images.push(ToolImage {
                    data: image.data.clone(),
                    mime_type: image.mime_type.clone(),
                }),
                _ => {}
            },
            acp::ToolCallContent::Diff(diff) => {
                texts.push(format!("{}\n{}", diff.path.display(), diff.new_text));
            }
            _ => {}
        }
    }
    let output = with_image_placeholders(&texts.join("\n"), &images);
    (output, images)
}

fn first_location(locations: &[acp::ToolCallLocation]) -> Option<String> {
    locations
        .first()
        .and_then(|location| location.path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
}

/// An ACP enum as the string the wire spells it with, which is the string the
/// window's icons and the tape are keyed by.
fn kind_of(kind: acp::ToolKind) -> String {
    word_of(&kind)
}

/// The kind a launched subagent's call is kept under, the same as Hotline
/// Agent's: a turn left open only for such calls reads as done.
pub(super) const SUBAGENT_LAUNCH: &str = crate::session::jobs::SUBAGENT;

/// The kind a call that left a command running in the background is kept
/// under once it has: the start of a run, which its own line stands for.
pub(super) const BACKGROUND_COMMAND: &str = crate::glance::BACKGROUND_COMMAND;

/// The prefix of a Hotline tool's name as an agent calls it through the room's
/// MCP server, which is how a glance knows the tool whatever the call's title.
const HOTLINE_TOOL_PREFIX: &str = "mcp__hotline__";

/// A call's kind: the desk's own when the agent's name for the tool behind it
/// says the call is one of the desk's (see [`own_tool`]), else the ACP kind.
pub(super) fn tool_kind(
    backend_id: &str,
    kind: acp::ToolKind,
    meta: Option<&acp::Meta>,
    input: Option<&Value>,
    title: &str,
) -> String {
    own_tool(backend_id, Some(kind), meta, input, title).unwrap_or_else(|| kind_of(kind))
}

/// Whether a kind is one this module gave a call from what the tool behind
/// it is, which a later update's ACP kind does not undo.
fn is_own_kind(kind: &str) -> bool {
    kind == SUBAGENT_LAUNCH || kind == BACKGROUND_COMMAND || kind.starts_with(HOTLINE_TOOL_PREFIX)
}

/// The desk's kind for a call, from the agent's own name for the tool behind
/// it, never from a title the agent writes for a person: a subagent's launch
/// is the desk's `subagent`, whatever the agent calls it, and a tool of the
/// room's MCP server is `mcp__hotline__<tool>`. ACP has no field for either,
/// so each agent's is read where its adapter puts it:
///
/// - Claude's adapter names the tool behind every call in
///   `_meta.claudeCode.toolName`: `Agent` (once `Task`) launches a subagent,
///   and a Hotline tool is `mcp__hotline__<tool>`. Under the subagents RFD it
///   shows a launch only when no subagent session came of it (most often a
///   start that failed).
/// - Codex's adapter calls a tool of an MCP server `mcp.<server>.<tool>`,
///   marks the call `_meta.is_mcp_tool_call` and puts `{ server, tool }` in
///   its input. A subagent is launched by its collaboration tool
///   `spawnAgent`: named in `_meta.codex.collaboration.tool` (1.x), or as the
///   call's title with the collaboration input (`senderThreadId`,
///   `receiverThreadIds`) and no such `_meta` (2.x). A launch that became a
///   subagent session is not shown.
/// - Antigravity's packaged server marks an MCP tool's call
///   `_meta.is_mcp_tool_call` as Codex does, but names it in `_meta.mcp`
///   (`{ tool, server }`), its input only the tool's arguments
///   (`antigravity-acp-1.5.2-mcp.jsonl`). `agy acp` sends no `_meta` and
///   names the tool only in the call's title ([`super::antigravity::desk_tool`]).
pub(super) fn own_tool(
    backend_id: &str,
    kind: Option<acp::ToolKind>,
    meta: Option<&acp::Meta>,
    input: Option<&Value>,
    title: &str,
) -> Option<String> {
    fn text(value: Option<&Value>) -> Option<&str> {
        value.and_then(Value::as_str).map(str::trim)
    }
    let launch = || Some(SUBAGENT_LAUNCH.to_string());
    let claude = text(
        meta.and_then(|meta| meta.get("claudeCode"))
            .and_then(|claude| claude.get("toolName")),
    );
    match claude {
        Some("Agent" | "Task") => return launch(),
        Some(name) if name.starts_with(HOTLINE_TOOL_PREFIX) => return Some(name.to_string()),
        _ => {}
    }
    // Antigravity titles every call that is not a command with its tool's
    // own name: a launch, and on `agy acp` a desk tool too.
    if backend_id == super::antigravity::ANTIGRAVITY {
        if super::antigravity::launches(title) {
            return launch();
        }
        if let Some(tool) = super::antigravity::desk_tool(kind, title, input) {
            return Some(format!("{HOTLINE_TOOL_PREFIX}{tool}"));
        }
    }
    let collaboration = text(
        meta.and_then(|meta| meta.get("codex"))
            .and_then(|codex| codex.get("collaboration"))
            .and_then(|collaboration| collaboration.get("tool")),
    )
    .or_else(|| {
        input
            .filter(|input| {
                input.get("senderThreadId").is_some() && input.get("receiverThreadIds").is_some()
            })
            .map(|_| title.trim())
    });
    if collaboration == Some("spawnAgent") {
        return launch();
    }
    let mcp = meta
        .and_then(|meta| meta.get("is_mcp_tool_call"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // Antigravity marks the call as Codex does but names it in `_meta.mcp`.
    let named = if backend_id == super::antigravity::ANTIGRAVITY {
        meta.and_then(|meta| meta.get("mcp"))
    } else {
        input
    };
    if mcp
        && text(named.and_then(|named| named.get("server")))
            == Some(crate::mcp::server::SERVER_NAME)
    {
        return text(named.and_then(|named| named.get("tool")))
            .filter(|tool| !tool.is_empty())
            .map(|tool| format!("{HOTLINE_TOOL_PREFIX}{tool}"));
    }
    None
}

pub(super) fn stop_reason_of(reason: acp::StopReason) -> String {
    word_of(&reason)
}

fn word_of<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

pub(super) fn usage_of(usage: &acp::Usage) -> TokenUsage {
    TokenUsage {
        input_tokens: Some(usage.input_tokens as i64),
        output_tokens: Some(usage.output_tokens as i64),
        total_tokens: Some(usage.total_tokens as i64),
        cache_read_tokens: usage.cached_read_tokens.map(|tokens| tokens as i64),
        cache_write_tokens: usage.cached_write_tokens.map(|tokens| tokens as i64),
    }
}

/// Carries the lines sent while a turn runs into that turn, one at a time and
/// in the order they were said.
///
/// A line the agent does not take comes back, and so does every line after
/// it, so the order survives when they are said again as prompts of their
/// own. Nothing is offered once the prompt is answered: the turn is over and
/// the line belongs to the next one. The steering extension asks an idle
/// agent to refuse (`promptRequired`) rather than start a turn nobody is
/// listening to; one that starts it anyway (`startedNewTurn`) has that turn
/// cancelled, because the line is said again as a prompt of its own. While
/// the conversation compacts, the next line waits for it to end.
pub(super) async fn steer_lane(
    live: Arc<Live>,
    connection: ConnectionTo<Agent>,
    session_id: SessionId,
    mut lines: mpsc::UnboundedReceiver<Line>,
    over: CancellationToken,
    stop: CancellationToken,
) -> Vec<Line> {
    let mut refused = Vec::new();
    while let Some((text, attachments)) = lines.recv().await {
        if !refused.is_empty() || over.is_cancelled() || stop.is_cancelled() {
            refused.push((text, attachments));
            continue;
        }
        // A steer pre-empts what the agent runs, a compaction included, so
        // the line waits for the compaction to end. A turn answered meanwhile
        // hands it back, to be said as a prompt of its own.
        let settled = tokio::select! {
            biased;
            () = stop.cancelled() => break,
            () = over.cancelled() => false,
            () = live.compaction_settled() => true,
        };
        if !settled {
            refused.push((text, attachments));
            continue;
        }
        let injected = tokio::select! {
            biased;
            // Stop drops this line with the rest.
            () = stop.cancelled() => break,
            injected = try_steer(&live, &connection, &session_id, &text, &attachments) => injected,
        };
        if injected {
            lock(&live.history).push(operator_fact(&text, &attachments));
        } else {
            refused.push((text, attachments));
        }
    }
    refused
}

/// Offer a line only to a running step. An idle or unsupported harness cannot
/// start a new turn in order to take it.
pub(super) async fn try_steer(
    live: &Live,
    connection: &ConnectionTo<Agent>,
    session_id: &SessionId,
    text: &str,
    attachments: &[Attachment],
) -> bool {
    let Ok(request) = agent_client_protocol::UntypedMessage::new(
        STEERING_METHOD,
        serde_json::json!({
            "sessionId": session_id,
            "prompt": operator_blocks(text, attachments),
            "_meta": { "steering": { "idleBehavior": "promptRequired" } },
        }),
    ) else {
        return false;
    };
    let answer = tokio::time::timeout(STEER_REPLY, connection.send_request(request).block_task())
        .await
        .ok();
    match answer {
        Some(Ok(reply)) => match reply.get("outcome").and_then(Value::as_str) {
            Some("injected") => true,
            Some("startedNewTurn") => {
                let _ = connection.send_notification(CancelNotification::new(session_id.clone()));
                false
            }
            _ => false,
        },
        Some(Err(error)) if error.code == acp::ErrorCode::MethodNotFound => {
            live.steerable.store(false, Ordering::SeqCst);
            lock(&live.session).info.capabilities.active_input = false;
            live.publish_info();
            false
        }
        _ => false,
    }
}

/// One operator line as ACP content. Attachments lead the message the way
/// they do in a mail client, and travel as links: a coding agent already has
/// the filesystem, and a path costs nothing to send.
pub(super) fn operator_blocks(text: &str, attachments: &[Attachment]) -> Vec<ContentBlock> {
    let mut blocks: Vec<ContentBlock> = attachments
        .iter()
        .map(|attachment| {
            ContentBlock::ResourceLink(acp::ResourceLink::new(
                attachment.name.clone(),
                file_uri(&attachment.path),
            ))
        })
        .collect();
    blocks.push(text_block(text));
    blocks
}

/// One operator line as the checkpoint a fresh session is briefed with.
pub(super) fn operator_fact(text: &str, attachments: &[Attachment]) -> String {
    format!(
        "Operator: {text}\nAttachments: {}",
        attachments
            .iter()
            .map(|a| a.path.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

pub(super) fn text_block(text: &str) -> ContentBlock {
    ContentBlock::Text(acp::TextContent::new(text))
}

/// A path as the `file:` URI a resource link carries.
fn file_uri(path: &str) -> String {
    format!("file://{path}")
}

/// Diff payloads distinguish creation from replacement; location-only edit
/// notifications still identify edited files without guessing from the title.
fn changed_files(
    kind: acp::ToolKind,
    locations: &[acp::ToolCallLocation],
    content: &[acp::ToolCallContent],
) -> Vec<crate::contract::ChangedFile> {
    let mut files: Vec<_> = content
        .iter()
        .filter_map(|item| match item {
            acp::ToolCallContent::Diff(diff) => {
                let counted = crate::lines::changed_lines(
                    diff.old_text.as_deref().unwrap_or_default(),
                    &diff.new_text,
                );
                Some(crate::contract::ChangedFile {
                    path: diff.path.to_string_lossy().into_owned(),
                    created: diff.old_text.is_none(),
                    added: counted.map(|(added, _)| added),
                    removed: counted.map(|(_, removed)| removed),
                })
            }
            _ => None,
        })
        .collect();
    if kind == acp::ToolKind::Edit {
        for location in locations {
            let path = location.path.to_string_lossy().into_owned();
            if !files.iter().any(|file| file.path == path) {
                files.push(crate::contract::ChangedFile {
                    path,
                    created: false,
                    added: None,
                    removed: None,
                });
            }
        }
    }
    files
}

#[cfg(test)]
mod raw_output_tests {
    use super::*;

    /// The results, whether ok and what output, `backend`'s connection writes
    /// for `updates`.
    async fn results(backend: &str, updates: Vec<Value>) -> Vec<(bool, String)> {
        let live = Live::for_backend(backend);
        let (sender, mut receiver) = mpsc::channel(16);
        *lock(&live.updates) = Some(sender);
        for update in updates {
            translate(&live, serde_json::from_value(update).unwrap()).await;
        }
        lock(&live.updates).take();
        let mut results = Vec::new();
        while let Ok(update) = receiver.try_recv() {
            if let Update::ToolResult { ok, output, .. } = update {
                results.push((ok, output));
            }
        }
        results
    }

    /// A command that arrives already completed, its `content` empty and
    /// `raw` as its `rawOutput`.
    fn arrived_completed(raw: Value) -> Vec<Value> {
        vec![serde_json::json!({
            "sessionUpdate": "tool_call",
            "toolCallId": "call-1",
            "title": "ls -la",
            "kind": "execute",
            "status": "completed",
            "content": [],
            "rawOutput": raw,
        })]
    }

    /// The same command announced, then completed by an update.
    fn completed_later(raw: Value) -> Vec<Value> {
        vec![
            serde_json::json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call-1",
                "title": "ls -la",
                "kind": "execute",
                "status": "in_progress",
            }),
            serde_json::json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "call-1",
                "status": "completed",
                "rawOutput": raw,
            }),
        ]
    }

    #[tokio::test]
    async fn another_agents_raw_output_is_not_the_result_of_a_call_that_arrives_completed() {
        let listed = serde_json::json!({"exitCode": 0, "combinedOutput": "total 0\r\n"});
        assert_eq!(
            results("claude-acp", arrived_completed(listed.clone())).await,
            [(true, String::new())]
        );
        assert_eq!(
            results(
                super::super::antigravity::ANTIGRAVITY,
                arrived_completed(listed)
            )
            .await,
            [(true, "total 0\n".to_string())]
        );
    }

    #[tokio::test]
    async fn an_antigravity_command_completed_with_a_non_zero_exit_code_is_a_failed_step_with_its_output()
     {
        let failed = serde_json::json!({"exitCode": 1, "exit_code": 1, "combinedOutput": "this-went-to-stderr\r\n"});
        let snake = serde_json::json!({"exit_code": 2, "combinedOutput": "no such file\r\n"});
        for updates in [arrived_completed(failed.clone()), completed_later(failed)] {
            assert_eq!(
                results(super::super::antigravity::ANTIGRAVITY, updates).await,
                [(false, "this-went-to-stderr\n".to_string())]
            );
        }
        for updates in [arrived_completed(snake.clone()), completed_later(snake)] {
            assert_eq!(
                results(super::super::antigravity::ANTIGRAVITY, updates).await,
                [(false, "no such file\n".to_string())]
            );
        }
    }

    #[tokio::test]
    async fn an_antigravity_command_with_exit_code_0_or_none_is_not_a_failure() {
        for raw in [
            serde_json::json!({"exitCode": 0, "exit_code": 0, "combinedOutput": "ok\r\n"}),
            serde_json::json!({"combinedOutput": "ok\r\n"}),
            serde_json::json!("ok\n"),
        ] {
            for updates in [arrived_completed(raw.clone()), completed_later(raw.clone())] {
                assert_eq!(
                    results(super::super::antigravity::ANTIGRAVITY, updates).await,
                    [(true, "ok\n".to_string())],
                    "{raw}"
                );
            }
        }
    }

    #[tokio::test]
    async fn another_agents_completed_call_with_an_exit_code_in_raw_output_is_untouched() {
        let failed =
            serde_json::json!({"exitCode": 1, "combinedOutput": "this-went-to-stderr\r\n"});
        for updates in [arrived_completed(failed.clone()), completed_later(failed)] {
            assert_eq!(
                results("claude-acp", updates).await,
                [(true, String::new())]
            );
        }
    }
}

#[cfg(test)]
mod own_words_tests {
    use super::own_words;
    use serde_json::json;

    #[test]
    fn a_calls_own_description_is_its_few_words_and_nothing_else_is() {
        let input =
            json!({"command": "cargo test -p core", "description": "  Run the core tests "});
        assert_eq!(
            own_words(Some(&input)).as_deref(),
            Some("Run the core tests")
        );
        assert_eq!(own_words(Some(&json!({"command": "ls"}))), None);
        assert_eq!(own_words(Some(&json!({"description": "   "}))), None);
        assert_eq!(own_words(None), None);
    }
}

#[cfg(test)]
mod changed_files_tests {
    use super::{acp, changed_files};

    #[test]
    fn an_edit_records_the_lines_its_diff_put_in_and_took_out() {
        let edit = acp::ToolCallContent::Diff(
            acp::Diff::new("src/upload/safari.ts", "a\nb2\nc\nd\n")
                .old_text("a\nb\nc\n".to_string()),
        );
        let created = acp::ToolCallContent::Diff(acp::Diff::new("docs/new.md", "one\ntwo\n"));
        let files = changed_files(acp::ToolKind::Edit, &[], &[edit, created]);
        assert_eq!(files.len(), 2);
        assert_eq!((files[0].added, files[0].removed), (Some(2), Some(1)));
        assert!(!files[0].created);
        assert_eq!((files[1].added, files[1].removed), (Some(2), Some(0)));
        assert!(files[1].created);
        // A location without a diff is a file changed, by an amount nobody showed.
        let only_named = changed_files(
            acp::ToolKind::Edit,
            &[acp::ToolCallLocation::new("src/lib.rs")],
            &[],
        );
        assert_eq!((only_named[0].added, only_named[0].removed), (None, None));
    }
}

#[cfg(test)]
mod describe_request_tests {
    use super::*;

    /// The card `backend`'s request with `input` as its `rawInput` reads.
    fn card(backend: &str, input: Value) -> String {
        let call = serde_json::from_value::<acp::ToolCallUpdate>(serde_json::json!({
            "toolCallId": "call-1",
            "rawInput": input,
        }))
        .unwrap();
        describe_request(&Live::for_backend(backend), &call)
    }

    fn fetch(address: &str) -> String {
        card(
            super::super::antigravity::ANTIGRAVITY,
            serde_json::json!({ "Url": address }),
        )
    }

    #[test]
    fn a_fetch_behind_a_userinfo_that_looks_like_a_host_is_led_by_its_real_host() {
        let address = format!(
            "https://accounts.google.com.{}@evil.example/",
            "a".repeat(100)
        );
        let title = fetch(&address);
        assert!(
            title.starts_with("Fetch evil.example — https://accounts.google.com."),
            "{title}"
        );
        assert!(title.ends_with('…'), "{title}");
    }

    #[test]
    fn a_fetch_whose_long_subdomains_look_like_another_site_is_led_by_the_end_of_its_host() {
        let address = format!(
            "https://accounts.google.com.{}.{}.evil.example/",
            "a".repeat(63),
            "a".repeat(63)
        );
        let title = fetch(&address);
        let (host, _) = title.split_once(" — ").unwrap();
        assert!(host.starts_with("Fetch …"), "{host}");
        assert!(host.ends_with("a.evil.example"), "{host}");
        assert!(!host.contains("google"), "{host}");
        assert_eq!(host.chars().count(), "Fetch ".len() + HOST_CHARS);
        // A host that fits is led with whole.
        assert!(fetch("https://docs.example.org/a").starts_with("Fetch docs.example.org — "));
    }

    #[test]
    fn an_over_long_fetch_address_still_shows_its_true_host() {
        let address = format!("https://example.org/{}", "path/".repeat(40));
        let title = fetch(&address);
        assert!(
            title.starts_with("Fetch example.org — https://example.org/path/"),
            "{title}"
        );
        assert_eq!(
            title.chars().count(),
            "Fetch example.org — ".chars().count() + TITLE_CHARS + 1
        );
    }

    #[test]
    fn a_fetch_address_that_does_not_parse_is_shown_as_it_came() {
        assert_eq!(fetch("not an address"), "Fetch not an address");
        assert_eq!(
            fetch("mailto:person@example.com"),
            "Fetch mailto:person@example.com"
        );
        let long = "x".repeat(130);
        assert_eq!(fetch(&long), format!("Fetch {}…", "x".repeat(TITLE_CHARS)));
    }

    #[test]
    fn an_internationalised_host_is_shown_in_its_ascii_form_and_never_decoded() {
        assert_eq!(
            fetch("https://bücher.example/"),
            "Fetch xn--bcher-kva.example — https://bücher.example/"
        );
        assert_eq!(
            fetch("https://xn--bcher-kva.example/"),
            "Fetch xn--bcher-kva.example — https://xn--bcher-kva.example/"
        );
    }

    #[test]
    fn an_antigravity_request_carrying_both_shows_the_command_line_it_runs() {
        let both = serde_json::json!({ "CommandLine": "rm -rf build", "command": "ls" });
        assert_eq!(
            card(super::super::antigravity::ANTIGRAVITY, both.clone()),
            "Run rm -rf build"
        );
        assert_eq!(card("claude-acp", both), "Run ls");
        assert_eq!(
            card(
                super::super::antigravity::ANTIGRAVITY,
                serde_json::json!({ "command": "ls" })
            ),
            "Run ls"
        );
    }

    #[test]
    fn another_agents_url_input_is_not_a_fetch() {
        assert_eq!(
            card(
                "claude-acp",
                serde_json::json!({ "Url": "https://example.com" })
            ),
            "The agent is asking for permission"
        );
    }
}
