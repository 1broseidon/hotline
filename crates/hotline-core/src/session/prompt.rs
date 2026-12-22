//! Words into a session: the chapter a message lands in, the prompt funnel,
//! deliveries, nudges and retries, and how driver updates become tape events.

use super::exchanges::Cut;

/// How long an agent has to end a turn the person stopped before Hotline
/// ends the agent itself.
const STOP_GRACE: Duration = Duration::from_secs(5);
use super::*;
use crate::wire::commands::PromptClient;

impl Room {
    /// The session this message goes to, which is not always the one that was
    /// running.
    ///
    /// A chapter closes while nobody is being spoken to — on idle, on request,
    /// or because the agent asked — and the session that belonged to it still
    /// has the whole of it in its context. So the message before it reaches
    /// the agent is where the swap happens: the old session stops, a fresh one
    /// starts, and starting it opens the chapter this message will land in. A
    /// running session with an open chapter is left alone, which is every
    /// message but the first of a chapter. A chapter closed while its turn is
    /// still answering is swapped once that turn is over, and the message
    /// waits for it ([`Room::swap_chapter`]). A chapter that has gone quiet past
    /// the room's idle window closes here first, so the message that ends a
    /// long quiet is the first of the next chapter, not the last of the old.
    ///
    /// The whole of that decision is behind the teammate's start gate. Which
    /// session is running and which chapter it is in are only true together,
    /// and the swap is a stop and a start with a gap in the middle: two
    /// messages arriving on a closed chapter would each perform it, and the
    /// second stop would cancel the session the first had just brought up.
    /// Behind the gate the second message finds the chapter the first opened
    /// and joins it.
    ///
    /// The gate comes back with the session, and the caller holds it until
    /// the message has claimed its turn: a computer swap between turns takes
    /// the same gate, so it can never restart a session under a message that
    /// was just admitted to it.
    pub(super) async fn in_this_chapter(
        self: &Arc<Self>,
        persona_id: &str,
    ) -> Result<(Arc<Session>, tokio::sync::OwnedMutexGuard<()>), String> {
        let held = self.start_gate(persona_id).lock_owned().await;
        send_trace::gate_held(persona_id);
        // A message after a long quiet starts the next chapter: the stale one
        // closes before the line is written, so the line lands in the chapter
        // it begins rather than in the one the idle sweep would otherwise close
        // under it, taking the agent's memory of the reply along. Closing it
        // stops the agent, so a helper still waiting on the person's answer
        // keeps the chapter open, and the message is the next line in it.
        if self.went_quiet(persona_id, now_ms())
            && !self.mid_turn(persona_id)
            && !self.asking(persona_id)
        {
            self.close_chapter(persona_id, ChapterClose::Idle).await;
            send_trace::step("close");
        }
        let session = self.session(persona_id)?;
        // Hotline Agent that came up with no provider said so on its tape. A
        // message is refused while that stands, so the words go back to the
        // composer; once a provider is connected, the session starts again
        // on it and the message goes to that one.
        if session.backend_id == HOTLINE_BACKEND_ID && session.driver.startup_failure().is_some() {
            if self.keys.provider_auth().is_empty() {
                return Err(crate::driver::failure::NO_PROVIDER.to_string());
            }
            let capability = self.stop_with_capability(persona_id);
            send_trace::step("stop");
            self.start_now(persona_id, capability, false)
                .await
                .map_err(|error| self.say_refused_start(persona_id, error))?;
            return Ok((self.session(persona_id)?, held));
        }
        if self
            .log
            .chapter_activity(&StreamId::Tape(persona_id.to_string()))
            .0
            .is_some()
            && lock(&session.next_chapter).is_none()
        {
            return Ok((session, held));
        }
        // A message is waiting on this start, so a refusal is said where
        // whoever sent it reads.
        let session = self
            .swap_chapter(persona_id, NextChapter::default())
            .await
            .map_err(|error| self.say_refused_start(persona_id, error))?;
        Ok((session, held))
    }

    /// The chapter's swap, for a caller holding the start gate: the session
    /// that was running is replaced by one in the chapter the tape is in now.
    /// A turn that has claimed the session is never cut for it, since a
    /// chapter closes mid-turn when the agent or the person asks while it
    /// answers: the session is owed the swap instead, made once the turn is
    /// over ([`Room::next_chapter_when_idle`]), and a line said meanwhile
    /// waits for the session it brings up. `owed` is what that session is to
    /// hear first. Answers the session a line said now goes to.
    pub(super) async fn swap_chapter(
        self: &Arc<Self>,
        persona_id: &str,
        mut owed: NextChapter,
    ) -> Result<Arc<Session>, String> {
        let (capability, next) = loop {
            if let Some((capability, taken)) =
                self.swap_out_unless_claimed(persona_id, true, false, None)
            {
                let mut next = taken
                    .and_then(|taken| lock(&taken.next_chapter).take())
                    .unwrap_or_default();
                next.join(owed);
                break (capability, next);
            }
            // Looked at again with its turns locked: a turn that ended since
            // the swap's look is swapped now, on the next pass.
            let running = lock(&self.sessions).get(persona_id).cloned();
            if let Some(running) = running {
                // Revoked while its turn finishes: refused, as a start on it would be.
                running.capability.check()?;
                if running.owe_next_chapter(&mut owed) {
                    send_trace::step("owed");
                    return Ok(running);
                }
            }
        };
        send_trace::step("stop");
        self.start_in_next_chapter(persona_id, capability, next)
            .await?;
        self.session(persona_id)
    }

    /// Starts the session of the chapter the tape is in now, on `capability`,
    /// and hands it what waited for it, in order: the chapter a resume owed
    /// is reopened first, and its context is told what was said meanwhile
    /// before the lines that waited. The caller holds the start gate.
    pub(super) async fn start_in_next_chapter(
        self: &Arc<Self>,
        persona_id: &str,
        capability: CapabilityLease,
        next: NextChapter,
    ) -> Result<SessionInfo, String> {
        if let Some(reopen) = &next.reopen {
            self.reopen_chapter(persona_id, reopen).await;
        }
        let info = self.start_now(persona_id, capability, false).await?;
        // The new session still reads the note the wake block carries, so
        // the conversation goes on; the gap is the log's business.
        if next.reopen.is_some()
            && !info.context_restored
            && let Ok(persona) = self.persona(persona_id)
            && persona.backend_id != HOTLINE_BACKEND_ID
        {
            eprintln!(
                "{}: the previous chapter's context could not be reopened",
                persona.name
            );
        }
        if let Some(nudge) = &next.nudge
            && let Err(error) = self.nudge(persona_id, nudge)
        {
            eprintln!("{persona_id} was not told what was said in the meantime: {error}");
        }
        if !next.lines.is_empty() {
            let session = self.session(persona_id)?;
            for line in next.lines {
                self.dispatch(session.clone(), line);
            }
        }
        Ok(info)
    }

    /// Hands the teammate a message and returns at once: the turn runs on its
    /// own task and everything it does arrives as tape events and deltas. A
    /// message sent during a turn steers when the driver supports active input.
    ///
    /// `reply_to` is the id of the message this one answers, and the
    /// attachments are files the teammate is handed alongside the words.
    pub async fn prompt(
        self: &Arc<Self>,
        persona_id: &str,
        text: &str,
        reply_to: Option<String>,
        attachments: Option<Vec<Attachment>>,
    ) -> Result<(), String> {
        self.prompt_about(persona_id, text, reply_to, None, attachments)
            .await
    }

    /// [`Room::prompt`], for the person's line that follows up on an inbox
    /// item (`about_item`, their Ask a follow-up): the line is written
    /// naming the item, and the teammate is told which of its topics with a
    /// colleague it is about, so it can send it on into that topic. An item
    /// the teammate neither sent nor received is refused, and nothing is
    /// said.
    pub async fn prompt_about(
        self: &Arc<Self>,
        persona_id: &str,
        text: &str,
        reply_to: Option<String>,
        about_item: Option<String>,
        attachments: Option<Vec<Attachment>>,
    ) -> Result<(), String> {
        // Traced on the heap, so the message's future is no larger untraced.
        if send_trace::on() {
            Box::pin(send_trace::message(
                persona_id,
                self.say_from_person(persona_id, text, reply_to, about_item, attachments),
            ))
            .await
        } else {
            self.say_from_person(persona_id, text, reply_to, about_item, attachments)
                .await
        }
    }

    async fn say_from_person(
        self: &Arc<Self>,
        persona_id: &str,
        text: &str,
        reply_to: Option<String>,
        about_item: Option<String>,
        attachments: Option<Vec<Attachment>>,
    ) -> Result<(), String> {
        let _working = self.working()?;
        self.not_archived(persona_id)?;
        let told = match &about_item {
            None => None,
            Some(named) => Some(self.follow_up_line(persona_id, named)?),
        };
        if told.is_none()
            && let Some(answered) = &reply_to
            && let Some(from) = self.on_tape(persona_id, answered).and_then(|event| {
                serde_json::from_value::<crate::contract::DeliveryFrom>(event["from"].clone()).ok()
            })
            && matches!(
                from.kind,
                crate::contract::ThreadKind::Call | crate::contract::ThreadKind::Side
            )
        {
            let thread = from.thread();
            if self
                .link_of(&thread)
                .is_some_and(|link| link.persona_id.as_deref() == Some(persona_id))
            {
                return self
                    .prompt_side_replying(&thread.key, text, None, attachments)
                    .await;
            }
        }
        if told.is_none() && reply_to.is_some() {
            send_trace::step("reply");
        }
        let (session, _held) = self.in_this_chapter(persona_id).await?;
        self.heard_from_person(persona_id);
        if let Some(answered) = reply_to {
            mark(&session.pending_reply, answered);
        }
        // An empty list is no list: the record should not carry a field
        // saying nothing was attached.
        let attachments = attachments.filter(|attachments| !attachments.is_empty());
        // The follow-up's topic is said before the person's words, never in
        // place of them, and never on the line the person reads.
        let heard = match &told {
            Some(told) => format!("{told}\n\n{text}"),
            None => text.to_string(),
        };
        self.say(
            &session,
            Sending {
                shown: text.to_string(),
                about_item,
                wire: Wired {
                    text: self.with_name_news(&session.told_name, &heard),
                    attachments: attachments.clone().unwrap_or_default(),
                    steer: !crate::wire::commands::from_voice(),
                    said: None,
                    from: None,
                    voice: None,
                    spoken: crate::wire::commands::from_voice(),
                    unprompted: None,
                    retry: false,
                    wake: false,
                    back: false,
                    work_for: crate::session::ownership::WorkFor::Person,
                    starter: super::returns::Starter::Person,
                    quiet: false,
                    pick_up: false,
                    woke: Vec::new(),
                    request: None,
                    person: Some(super::marks::person(
                        text,
                        attachments.as_ref().is_some_and(|files| !files.is_empty()),
                    )),
                },
                attachments,
            },
        )
        .await;
        Ok(())
    }

    /// The person's words from a live call to this teammate, into its main
    /// conversation through the door a typed line uses: written as their line,
    /// marked as said on that call by its id, then steered into the turn in
    /// flight or queued behind it as typed input is. `instruction` (how a
    /// reply is said on the call) goes to the agent and is never shown. The
    /// line carries the call as its origin, so the turn's replies are said
    /// there while the call is up; ending the call ends nothing here.
    pub(crate) async fn say_from_call(
        self: &Arc<Self>,
        persona_id: &str,
        text: &str,
        origin: &crate::voice::Origin,
        instruction: &str,
    ) -> Result<hotline_voice::call_room::Told, String> {
        let _working = self.working()?;
        self.start(persona_id).await?;
        let (session, _held) = self.in_this_chapter(persona_id).await?;
        self.heard_from_person(persona_id);
        let told = if lock(&session.turns).running {
            let with = self
                .tape(persona_id)
                .iter()
                .rev()
                .find(|event| event["kind"] == "user")
                .and_then(|event| event["text"].as_str())
                .map_or_else(
                    || "its current turn".to_string(),
                    |text| crate::driver::clip(text, 120),
                );
            hotline_voice::call_room::Told::Busy { with }
        } else {
            hotline_voice::call_room::Told::Started
        };
        let heard = format!("{text}\n\n{instruction}");
        self.say(
            &session,
            Sending {
                shown: text.to_string(),
                about_item: None,
                wire: Wired {
                    text: self.with_name_news(&session.told_name, &heard),
                    steer: true,
                    voice: Some(origin.clone()),
                    spoken: true,
                    person: Some(super::marks::person(text, false)),
                    ..Wired::words(String::new())
                },
                attachments: None,
            },
        )
        .await;
        Ok(told)
    }

    /// The person's Stop of the main conversation's turn, said on a call:
    /// [`Room::cancel`]. Says whether a turn was running.
    pub(crate) fn stop_main_from_call(&self, persona_id: &str) -> Result<bool, String> {
        let Ok(session) = self.session(persona_id) else {
            return Ok(false);
        };
        let running = lock(&session.turns).running;
        if running {
            self.cancel(persona_id)?;
        }
        Ok(running)
    }

    pub(super) fn handoff_queued(&self, persona_id: &str, id: &str) -> bool {
        self.session(persona_id).is_ok_and(|session| {
            lock(&session.unread).iter().any(|v| v == id)
                || lock(&session.turns)
                    .waiting
                    .iter()
                    .any(|w| w.said.as_deref() == Some(id))
                || lock(&session.next_chapter)
                    .as_ref()
                    .is_some_and(|next| next.lines.iter().any(|w| w.said.as_deref() == Some(id)))
        })
    }

    /// Something for a teammate, into its own conversation: written to its
    /// tape first, so it survives a restart and is heard once, and then handed
    /// to the driver behind the turn in flight, or on a turn of its own if
    /// there is none. It never cuts into a turn, and a teammate that is not
    /// running is started for it.
    pub(super) async fn deliver_identified(
        self: &Arc<Self>,
        persona_id: &str,
        id: &str,
        cause: DeliveryCause,
        text: String,
    ) -> Result<(), String> {
        self.deliver_to_main(persona_id, id, cause, text, None, false)
            .await
            .map(|_| ())
    }

    /// [`Self::deliver_identified`], for a line whose turn answers a
    /// colleague's `request`. With `idle_only` it is handed over only while no
    /// turn holds the conversation: the queue is claimed for it under the
    /// start gate, before its line is written, so nothing lands between the
    /// look and the claim. Says whether it was handed over; one handed over
    /// already was.
    pub(super) async fn deliver_to_main(
        self: &Arc<Self>,
        persona_id: &str,
        id: &str,
        cause: DeliveryCause,
        text: String,
        request: Option<turns::RequestLine>,
        idle_only: bool,
    ) -> Result<bool, String> {
        let _working = self.working()?;
        if self.handoff_queued(persona_id, id) {
            return Ok(true);
        }
        let existing = self.tape(persona_id).into_iter().find(|v| v["id"] == id);
        if existing.as_ref().is_some_and(|v| v["receipt"] == "read") {
            return Ok(true);
        }
        self.start(persona_id).await?;
        let (session, _held) = self.in_this_chapter(persona_id).await?;
        if lock(&session.dispatched_deliveries).contains(id) {
            return Ok(true);
        }
        if idle_only {
            let mut turns = lock(&session.turns);
            // A session owed a chapter's swap is not idle: the line waits for the next one.
            if turns.running || lock(&session.next_chapter).is_some() {
                return Ok(false);
            }
            turns.running = true;
        }
        let ts = existing
            .as_ref()
            .and_then(|v| v["ts"].as_i64())
            .unwrap_or_else(now_ms);
        let wire = peers::delivery_wire(&cause, &text);
        let from = self.delivery_source(persona_id, &cause);
        if existing.is_none() {
            let event = TranscriptEvent::Delivery {
                id: id.into(),
                ts,
                from: Some(from.clone()),
                cause,
                text,
                receipt: Some(Receipt::Sent),
            };
            let written = serde_json::to_value(event)
                .map_err(|e| e.to_string())
                .and_then(|value| {
                    self.log
                        .append(&StreamId::Tape(persona_id.into()), &value)
                        .map_err(|e| e.to_string())
                });
            if let Err(error) = written {
                if idle_only {
                    lock(&session.turns).running = false;
                }
                return Err(error);
            }
        }
        let mut wired = Wired::words(timed(ts, &wire));
        wired.said = Some(id.into());
        wired.from = Some(from);
        wired.request = request;
        lock(&session.dispatched_deliveries).insert(id.into());
        if idle_only {
            // The queue is this line's already: its turn starts now.
            let working = self.lease().expect(
                "a dispatch caller holds a read lease, so restart cannot hold the write lease",
            );
            let room = self.clone();
            tokio::spawn(async move {
                let _working = working;
                room.run_queue(session, wired).await;
            });
        } else {
            self.dispatch_in_chapter(session, wired);
        }
        Ok(true)
    }

    /// Hotline's own words to a running teammate — a reopened chapter told what
    /// was said while it was away, never something a person typed.
    ///
    /// Queued like a prompt and never written down: the driver hears it, the
    /// record does not.
    pub fn nudge(self: &Arc<Self>, persona_id: &str, text: &str) -> Result<(), String> {
        let _working = self.working()?;
        let session = self.session(persona_id)?;
        self.dispatch(session, Wired::words(timed(now_ms(), text)));
        Ok(())
    }

    /// The person's Retry on a turn that failed: the same line goes to the
    /// driver again, and nothing new is written for it, so the conversation
    /// keeps the one message and its failure and gains only the new reply.
    /// Only the latest turn, when it failed and nothing was said after it,
    /// can be retried.
    pub async fn retry(self: &Arc<Self>, persona_id: &str) -> Result<(), String> {
        let Some(line) = failed_line(&self.tape(persona_id)) else {
            return Err("There is no failed turn to retry.".into());
        };
        let _working = self.working()?;
        self.start(persona_id).await?;
        let (session, _held) = self.in_this_chapter(persona_id).await?;
        self.dispatch_in_chapter(
            session,
            Wired {
                text: timed_from(
                    line.ts,
                    line.client
                        .map(|app| PromptClient {
                            app,
                            desk: line.client_desk,
                        })
                        .as_ref(),
                    &line.text,
                ),
                attachments: line.attachments,
                retry: true,
                ..Wired::words(String::new())
            },
        );
        Ok(())
    }

    /// The user's line onto the tape, and then the driver's turn. The order is
    /// the invariant: what was said is a fact the moment somebody said it, and
    /// a turn that fails must not lose the message that started it.
    async fn say(self: &Arc<Self>, session: &Arc<Session>, sending: Sending) {
        // A line from a live call is known as said on it by its id, which
        // names the call and its turn ([`crate::voice::Origin::from_event_id`]).
        // Desk calls retain their provenance until task-203 replaces the dispatcher.
        let id = if let Some(origin) = sending.wire.voice.as_ref().filter(|origin| origin.direct) {
            format!("voice:{}:{}:agent:{}", origin.call_id, origin.seq, new_id())
        } else if crate::wire::commands::from_voice() {
            format!("voice:{}", new_id())
        } else {
            new_id()
        };
        if let Some(attachments) = &sending.attachments {
            let root = self.log.root().to_path_buf();
            let persona_id = session.persona_id.clone();
            let event_id = id.clone();
            let attachments = attachments.clone();
            // Keep the bytes at send time, never on the phone's first read:
            // the source path may hold a different picture by then.
            if let Err(error) = tokio::task::spawn_blocking(move || {
                crate::sent::retain_user_images(&root, &persona_id, &event_id, &attachments);
            })
            .await
            {
                eprintln!("Could not retain user images for {id}: {error}");
            }
        }
        let ts = now_ms();
        let client = crate::wire::commands::prompt_client();
        self.append(
            session,
            TranscriptEvent::User {
                handoff_thread: None,
                id: id.clone(),
                ts,
                text: sending.shown,
                attachments: sending.attachments,
                reactions: None,
                reply_to: None,
                about_item: sending.about_item,
                scheduled: None,
                ring: None,
                receipt: Some(Receipt::Sent),
                client: client.as_ref().map(|c| c.app),
                client_desk: client.as_ref().and_then(|c| c.desk.clone()),
            },
        );
        send_trace::step("line");
        let mut wire = sending.wire;
        let posts = std::mem::take(&mut *lock(&session.pending_posts));
        if !posts.is_empty() {
            wire.text = super::post::posted_since(&posts, &wire.text);
        }
        wire.text = timed_from(ts, client.as_ref(), &wire.text);
        wire.said = Some(id);
        self.dispatch_in_chapter(session.clone(), wire);
        self.show_inbox_activity(session);
    }

    /// Stamps every line the driver has taken as read, now that the agent has
    /// produced something with it in context. Nothing un-reads.
    pub(super) fn mark_read(&self, session: &Session) {
        let taken: Vec<String> = std::mem::take(&mut *lock(&session.unread));
        if taken.is_empty() {
            return;
        }
        // Read and written under the line lock, so a reaction written in
        // between is kept.
        let _rewriting = lock(&self.person_lines);
        let tape = self.tape(&session.persona_id);
        for id in taken {
            let Some(line) = tape.iter().rev().find(|event| event["id"] == id.as_str()) else {
                continue;
            };
            let Ok(event) = serde_json::from_value::<TranscriptEvent>(line.clone()) else {
                continue;
            };
            self.write(&session.persona_id, &peers::stamped(event, Receipt::Read));
        }
    }

    /// The agent's reaction to what the person last said: one emoji on that
    /// message, never a message of its own. A reaction the message already
    /// carries is left as it is.
    pub fn react(&self, persona_id: &str, emoji: &str) -> Result<(), String> {
        let emoji = emoji.trim();
        if emoji.is_empty() || emoji.chars().count() > 4 || emoji.chars().any(char::is_alphanumeric)
        {
            return Err("react needs one emoji.".to_string());
        }
        let session = self.session(persona_id)?;
        let _rewriting = lock(&self.person_lines);
        let tape = self.tape(&session.persona_id);
        let line = tape
            .iter()
            .rev()
            .find(|event| event["kind"] == "user" && event.get("scheduled").is_none())
            .ok_or_else(|| "There is no message from the person to react to.".to_string())?;
        let TranscriptEvent::User {
            handoff_thread,
            id,
            ts,
            text,
            attachments,
            reactions,
            reply_to,
            about_item,
            scheduled,
            ring,
            receipt,
            client,
            client_desk,
        } = serde_json::from_value::<TranscriptEvent>(line.clone())
            .map_err(|error| format!("The last message could not be read: {error}"))?
        else {
            return Err("There is no message from the person to react to.".to_string());
        };
        let mut reactions = reactions.unwrap_or_default();
        if reactions.iter().any(|had| had == emoji) {
            return Ok(());
        }
        reactions.push(emoji.to_string());
        self.write(
            &session.persona_id,
            &TranscriptEvent::User {
                handoff_thread,
                id,
                ts,
                text,
                attachments,
                reactions: Some(reactions),
                reply_to,
                about_item,
                scheduled,
                ring,
                receipt,
                client,
                client_desk,
            },
        );
        Ok(())
    }

    /// Opens a web link in the person's own browser on this computer, their
    /// default or the one they named. Only while they are here: their last
    /// message came from the desktop app, so a tab never opens on a screen
    /// nobody is looking at.
    pub async fn open_link(
        &self,
        persona_id: &str,
        link: &str,
        browser: Option<&str>,
    ) -> Result<String, String> {
        let link = url::Url::parse(link.trim())
            .ok()
            .filter(|link| matches!(link.scheme(), "http" | "https"))
            .ok_or("open_link needs a full http or https link.")?;
        let session = self.session(persona_id)?;
        let here = self
            .tape(&session.persona_id)
            .iter()
            .rev()
            .find(|event| event["kind"] == "user" && event.get("scheduled").is_none())
            .is_some_and(|event| {
                event.get("client").and_then(Value::as_str) == Some("desktop")
                    && event.get("clientDesk").is_none()
            });
        if !here {
            return Err("The person is not at this computer, so nothing was opened. Put the link in your reply instead.".into());
        }
        open_in_browser(link.as_str(), browser).await
    }

    /// Hands the driver a line: on the turn in flight if there is one, on a
    /// new turn if there is not.
    pub(super) fn dispatch(self: &Arc<Self>, session: Arc<Session>, wire: Wired) {
        self.hand_over(session, wire, false);
    }

    /// [`Room::dispatch`] for a line that came through
    /// [`Room::in_this_chapter`]: on a session owed a chapter's swap it waits
    /// for the session the swap brings up, and never joins the turn the
    /// chapter before is still running.
    pub(super) fn dispatch_in_chapter(self: &Arc<Self>, session: Arc<Session>, wire: Wired) {
        self.hand_over(session, wire, true);
    }

    fn hand_over(self: &Arc<Self>, session: Arc<Session>, wire: Wired, in_chapter: bool) {
        let working = self
            .lease()
            .expect("a dispatch caller holds a read lease, so restart cannot hold the write lease");
        // Joining the queue and claiming an idle driver are one decision under
        // one lock, so a line can never be filed behind a turn that has
        // already stopped coming back for it.
        let claimed = {
            let mut turns = lock(&session.turns);
            // Under the queue's lock, so the stop's drain of it is either
            // before this (and `closing` is seen) or after (and takes it).
            if self.closing() {
                drop(turns);
                self.keep_late(&session.persona_id, vec![wire]);
                return;
            }
            if in_chapter && let Some(next) = lock(&session.next_chapter).as_mut() {
                next.lines.push(wire);
                return;
            }
            turns.claim(wire)
        };
        let Some(wire) = claimed else {
            session.input_ready.notify_one();
            return;
        };
        let room = self.clone();
        tokio::spawn(async move {
            let _working = working;
            room.run_queue(session, wire).await;
        });
    }

    /// The person's Stop of the turn in flight: as [`Room::cut_turn`], and a
    /// colleague's question the turn was answering fails with their word
    /// not to ask it again (`exchanges/stops.rs`).
    pub fn cancel(&self, persona_id: &str) -> Result<(), String> {
        let session = self.session(persona_id)?;
        *lock(&session.cut) = Some(Cut::Stop);
        self.cut_turn(&session, Cut::Stop);
        self.end_unless_it_stops(session);
        Ok(())
    }

    /// The person's Interrupt of the turn in flight, to say something
    /// instead: as [`Room::cut_turn`], and a question the turn was answering
    /// fails as interrupted, to be asked again if still needed, never as
    /// their stop. The main conversation has no thread to carry the answer
    /// on, and the person's next line must never become it.
    pub fn interrupt(&self, persona_id: &str) -> Result<(), String> {
        let session = self.session(persona_id)?;
        *lock(&session.cut) = Some(Cut::Interrupt);
        self.cut_turn(&session, Cut::Interrupt);
        self.end_unless_it_stops(session);
        Ok(())
    }

    /// A turn the person stopped whose agent has not ended it within
    /// [`STOP_GRACE`] is ended by Hotline, whatever the agent: an agent that
    /// does not answer its cancel would otherwise hold the teammate until
    /// its run was done. The session is swapped out as a chapter's rebuild
    /// swaps it, which ends the agent's process and leaves the teammate's
    /// threads and requests standing, and the teammate is started again in
    /// the same conversation, usable at once. The turn's own end takes the
    /// cut, so a turn that ended in time, and any turn after it, is left be.
    fn end_unless_it_stops(&self, session: Arc<Session>) {
        if !lock(&session.turns).running {
            return;
        }
        let Some(room) = lock(&self.me).upgrade() else {
            return;
        };
        tokio::spawn(async move {
            tokio::time::sleep(STOP_GRACE).await;
            let Ok(_working) = room.working() else {
                return;
            };
            let persona_id = session.persona_id.clone();
            let gate = room.start_gate(&persona_id);
            let _held = gate.lock().await;
            let still_going = {
                let turns = lock(&session.turns);
                turns.running && lock(&session.cut).is_some()
            };
            if !still_going {
                return;
            }
            let Some((capability, Some(_))) =
                room.swap_out_unless_claimed(&persona_id, false, false, Some(&session))
            else {
                return;
            };
            let name = super::switch::agent_name(room.log.root(), &session.backend_id);
            room.write(
                &persona_id,
                &TranscriptEvent::Notice {
                    id: new_id(),
                    ts: now_ms(),
                    level: NoticeLevel::Info,
                    text: format!("{name} didn't stop, so Hotline ended it."),
                },
            );
            if let Err(error) = room.start_again(&persona_id, capability).await {
                eprintln!("{persona_id} did not start again after a stop: {error}");
            }
        });
    }

    /// Stops the turn in flight and drops whatever was waiting behind it, a
    /// colleague's question included, which fails to its asker at once and
    /// is never handed over again. A permission card the turn left open
    /// expires; a first-contact card expires only with a Stop, since an
    /// Interrupt redirects the turn and decides nothing about a colleague.
    /// A restart's cut is a Stop that is not the person's: the session's
    /// `cut` is left unset, so an answer it cuts fails as uncertain.
    pub(super) fn cut_turn(&self, session: &Session, how: Cut) {
        self.end_desk_turn(&ThreadId::dm(&session.persona_id));
        let persona_id = session.persona_id.as_str();
        let dropped: Vec<Wired> = {
            let mut turns = lock(&session.turns);
            let mut dropped: Vec<Wired> = turns.waiting.drain(..).collect();
            // Lines waiting for the next chapter wait behind this turn too.
            let mut owed = lock(&session.next_chapter);
            if let Some(next) = owed.as_mut() {
                dropped.append(&mut next.lines);
                next.nudge = None;
                // The tape already says the chapter went back: that swap is still owed.
                if next.reopen.is_none() {
                    *owed = None;
                }
            }
            dropped
        };
        // The person said stop: nothing set aside is offered again after it.
        lock(&session.pick_up).disarm();
        lock(&session.unread).clear();
        lock(&session.dispatched_deliveries).clear();
        session.driver.cancel();
        match how {
            Cut::Stop => {
                self.settle_collaboration(persona_id);
                self.settle_permissions(persona_id);
            }
            Cut::Interrupt => self.settle_permissions_of_a_redirect(persona_id),
        }
        self.fail_dropped_questions(
            persona_id,
            dropped
                .iter()
                .filter_map(|line| line.request.as_ref())
                .map(|line| line.request.as_str()),
        );
    }
}

/// What a session owed a chapter's swap hands on to the session the swap
/// brings up ([`Room::swap_chapter`]).
#[derive(Default)]
pub(super) struct NextChapter {
    /// The chapter a resume reopens, written as the swap is made.
    pub(super) reopen: Option<super::chapters::Reopen>,
    /// Hotline's word to the reopened context of what was said meanwhile.
    pub(super) nudge: Option<String>,
    /// Lines said after the chapter moved on, in order. They wait rather than
    /// join the turn still running, which belongs to the chapter before.
    pub(super) lines: Vec<Wired>,
}

impl NextChapter {
    /// Adds what a later swap owes: a resume's reopen and nudge, and its
    /// lines ahead of these, being the ones queued behind the turn before.
    fn join(&mut self, owed: NextChapter) {
        if owed.reopen.is_some() {
            self.reopen = owed.reopen;
            self.nudge = owed.nudge;
        }
        let mut lines = owed.lines;
        lines.append(&mut self.lines);
        self.lines = lines;
    }
}

impl Session {
    /// Owes this session the chapter's swap while its turn runs, with what
    /// the session it brings up is to hear, under its turns lock, so the
    /// turn's end (`rest`) cannot miss the mark. Says whether the turn was
    /// running; `owed` is taken only when it was.
    fn owe_next_chapter(&self, owed: &mut NextChapter) -> bool {
        let turns = lock(&self.turns);
        if turns.running {
            lock(&self.next_chapter)
                .get_or_insert_with(NextChapter::default)
                .join(std::mem::take(owed));
        }
        turns.running
    }

    /// The lines waiting for the next chapter's session, taken out.
    pub(super) fn take_next_chapter_lines(&self) -> Vec<Wired> {
        lock(&self.next_chapter)
            .as_mut()
            .map(|next| std::mem::take(&mut next.lines))
            .unwrap_or_default()
    }
}

/// What the teammate and its agent have said to each other in the chapter the
/// agent is joining, for a driver that starts back into the conversation.
///
/// A chapter is one working context, so a session hears its own chapter and
/// not the ones before it: the wake block is what carries those. A tape with
/// no marker at all was written before this room divided anything, and reads
/// as one implicit chapter. A chapter that reopened an earlier one is that
/// earlier stretch plus anything said since, because Hotline Agent has no
/// checkpoint and the tape is its memory of the work.
///
/// The model said one thing; the tape may show it as several bubbles. Consecutive
/// agent events collapse back into one [`Said::Agent`], so the model sees one
/// thing again. A reply said on a call is shown to it as both its versions
/// ([`voiced`]). The Rig history is built from this, not from the tape, so it
/// does not need a second fold.
pub(super) fn said(events: &[Value]) -> Vec<Said> {
    let within: Vec<&Value> = match chapter_view::open_chapter(events) {
        Some(open) => {
            let mut lines = Vec::new();
            if let Some(from) = open.get("resumedFrom").and_then(Value::as_str)
                && let Some(origin) = events
                    .iter()
                    .find(|event| event.get("id").and_then(Value::as_str) == Some(from))
            {
                lines.extend(chapter_view::slice_of(events, origin));
            }
            lines.extend(chapter_view::slice_of(events, open));
            lines
        }
        None if chapter_view::chapters_of(events).is_empty() => events.iter().collect(),
        None => Vec::new(),
    };
    // A file sent without a caption is a message with no words; the model
    // remembers it by name.
    fold_said(voiced(within.iter().filter_map(|event| {
        event.get("text")?.as_str()?;
        let text = crate::sent::message_text(event);
        let spoken = event
            .get("spoken")
            .and_then(Value::as_str)
            .map(str::to_string);
        let said = match event.get("kind")?.as_str()? {
            "user" => Some(Said::User(match event.get("ts").and_then(Value::as_i64) {
                Some(ts) => timed_from(
                    ts,
                    event
                        .get("client")
                        .and_then(|client| serde_json::from_value(client.clone()).ok())
                        .map(|app| PromptClient {
                            app,
                            desk: event
                                .get("clientDesk")
                                .and_then(Value::as_str)
                                .map(str::to_owned),
                        })
                        .as_ref(),
                    &text,
                ),
                None => text,
            })),
            // A post from another thread is remembered with where it came
            // from, which its text no longer says.
            "agent" => Some(Said::Agent(match super::post::posted_from(event) {
                Some(origin) => format!("({origin}) {text}"),
                None => text,
            })),
            // What came back is remembered as it was heard.
            "delivery" => match serde_json::from_value((*event).clone()).ok()? {
                TranscriptEvent::Delivery {
                    ts,
                    cause,
                    text,
                    receipt,
                    ..
                } => {
                    // Queued work is not history: replay must pass exchange
                    // admission, so a restart cannot resurrect a stopped request.
                    if receipt != Some(Receipt::Read)
                        && matches!(
                            cause,
                            DeliveryCause::Handoff { .. }
                                | DeliveryCause::Peer {
                                    request_id: Some(_),
                                    ..
                                }
                        )
                    {
                        return None;
                    }
                    Some(Said::User(timed(ts, &peers::delivery_wire(&cause, &text))))
                }
                _ => None,
            },
            _ => None,
        }?;
        Some((said, spoken))
    })))
}

/// A reply said on a call, as the model is shown it again: its spoken
/// version and its written one, tagged as the call asked for them, so a
/// follow-up or a barge-in knows what was heard and what was only read. The
/// spoken version is kept on the reply's first bubble, and the bubbles after
/// it are the rest of the written version.
fn voiced(lines: impl IntoIterator<Item = (Said, Option<String>)>) -> Vec<Said> {
    let mut replies: Vec<(Said, Option<String>)> = Vec::new();
    for (line, spoken) in lines {
        match (replies.last_mut(), line) {
            (Some((Said::Agent(written), Some(_))), Said::Agent(next)) if spoken.is_none() => {
                written.push_str("\n\n");
                written.push_str(&next);
            }
            (_, line) => replies.push((line, spoken)),
        }
    }
    replies
        .into_iter()
        .map(|reply| match reply {
            (Said::Agent(written), Some(spoken)) => {
                Said::Agent(crate::voice::spoken::both(&spoken, &written))
            }
            (line, _) => line,
        })
        .collect()
}

/// Consecutive agent events are one thing the model said, shown as several
/// bubbles. Fold here so a teammate's tape and a peer thread put the pieces
/// back the same way.
pub(super) fn fold_said(lines: impl IntoIterator<Item = Said>) -> Vec<Said> {
    let mut out = Vec::new();
    for line in lines {
        match (out.last_mut(), line) {
            (Some(Said::Agent(already)), Said::Agent(next)) => {
                already.push_str("\n\n");
                already.push_str(&next);
            }
            (_, line) => out.push(line),
        }
    }
    out
}

/// What one driver update is, written down.
///
/// The one place an update becomes events, because a teammate's tape and a
/// peer thread must record the same turn the same way — the shapes are the
/// previous edition's, and there is nowhere for a second copy of them to drift
/// to. An empty vec is the one update that is never written: a delta, which
/// the message that follows it makes durable. An agent's message is split
/// into bubbles here so both kinds of agent and a peer thread get the same
/// ones. What is written of a message is its written version, without a tag
/// of the two versions a call asks for, whenever they come
/// ([`crate::voice::spoken`]); on a turn said on a call (`on_call`), the
/// reply's first bubble also keeps the version written to be heard.
pub(super) fn event_of(
    update: Update,
    in_flight: &mut HashMap<String, PendingTool>,
    on_call: bool,
    keep_written: bool,
) -> Vec<TranscriptEvent> {
    match update {
        Update::Chapter { boundary } => {
            boundary.finish(None);
            Vec::new()
        }
        Update::Delta { .. } | Update::Parked => Vec::new(),
        Update::Message { kind, id, text } => {
            let mut versions = crate::voice::spoken::versions(&text);
            if on_call
                && !keep_written
                && !crate::voice::spoken::carries_more(&versions.written)
                && let Some(spoken) = &versions.spoken
            {
                versions.written.clone_from(spoken);
                versions.lazy = None;
            }
            match kind {
                MessageKind::Agent => {
                    let mut spoken = versions.spoken.filter(|_| on_call);
                    if spoken.is_some()
                        && let Some(reason) = versions.lazy
                    {
                        eprintln!("[voice] the written version of {id} {reason}");
                    }
                    let ts = now_ms();
                    pacing::paced(&versions.written)
                        .into_iter()
                        .enumerate()
                        .map(|(i, text)| TranscriptEvent::Agent {
                            handoff_thread: None,
                            id: if i == 0 {
                                id.clone()
                            } else {
                                format!("{id}-{}", i + 1)
                            },
                            ts,
                            text,
                            attachments: None,
                            reactions: None,
                            ring: None,
                            receipt: None,
                            spoken: spoken.take(),
                            silent: None,
                            from: None,
                            scheduled: None,
                            from_item: None,
                        })
                        .collect()
                }
                MessageKind::Thought => vec![TranscriptEvent::Thought {
                    id,
                    ts: now_ms(),
                    text: versions.written,
                    said: None,
                }],
            }
        }
        Update::ToolFiles { call_id, files } => {
            if let Some(pending) = in_flight.get_mut(&call_id) {
                pending.files = Some(files);
            }
            Vec::new()
        }
        // Its own words are its glance from now on; the line is written again
        // so the card says them while the call still runs.
        Update::ToolSaid { call_id, words } => match in_flight.get_mut(&call_id) {
            Some(pending) => {
                pending.words = Some(words);
                vec![pending.event(&call_id, ToolStatus::InProgress, None)]
            }
            None => Vec::new(),
        },
        Update::ToolCall {
            call_id,
            title,
            kind,
        } => {
            // A call written again while it runs (its title or path only now
            // known) keeps when it started, its files and the agent's own
            // words for it: those came once and do not come again.
            let pending = match in_flight.remove(&call_id) {
                Some(known) => PendingTool {
                    title,
                    kind,
                    ..known
                },
                None => PendingTool {
                    ts: now_ms(),
                    files: None,
                    title,
                    kind,
                    words: None,
                },
            };
            let event = pending.event(&call_id, ToolStatus::InProgress, None);
            in_flight.insert(call_id, pending);
            vec![event]
        }
        Update::ToolResult {
            call_id,
            ok,
            output,
            images,
        } => {
            let Some(pending) = in_flight.remove(&call_id) else {
                return Vec::new();
            };
            let status = if ok {
                ToolStatus::Completed
            } else {
                ToolStatus::Failed
            };
            // A step that failed read nothing: its address is no source.
            let sources = if ok {
                crate::glance::sources_of(&pending.title, &pending.kind, &output)
            } else {
                Vec::new()
            };
            let output = ToolOutput::Text {
                text: clip(&output, TOOL_OUTPUT_CHARS),
            };
            let mut event = pending.event(&call_id, status, Some(output));
            if let TranscriptEvent::Tool {
                ended_ts,
                sources: found,
                ..
            } = &mut event
            {
                *ended_ts = Some(now_ms());
                *found = (!sources.is_empty()).then_some(sources);
            }
            let mut events = vec![event];
            if crate::computer::is_computer_tool(&pending.kind, &pending.title) {
                for image in images {
                    // Whole here: its writer keeps the capture as a file
                    // and puts a thumbnail in its place (`frames.rs`).
                    events.push(TranscriptEvent::ComputerFrame {
                        id: new_id(),
                        ts: now_ms(),
                        data_url: image.data_url(),
                        whole: None,
                    });
                }
            }
            events
        }
        Update::Permission {
            request_id,
            title,
            options,
        } => vec![TranscriptEvent::Permission {
            teammate_ask: None,
            from: None,
            // The card is superseded by this id when it is answered, so the
            // decision lands on the line already drawn rather than adding a
            // second one below it.
            id: format!("perm:{request_id}"),
            ts: now_ms(),
            request_id,
            title,
            options,
            decision: None,
            decided_option_name: None,
            // The main conversation's witness names the item that woke a
            // quiet turn's card (`dm.rs`).
            from_item: None,
        }],
        // The same card by the same id, so it is superseded where it stands,
        // settled as an answered card is: the outcome, and its words, which
        // are the room's for a wait nobody answered (`peers`, `browser`).
        Update::PermissionExpired {
            request_id,
            title,
            options,
        } => vec![TranscriptEvent::Permission {
            teammate_ask: None,
            from: None,
            id: format!("perm:{request_id}"),
            ts: now_ms(),
            request_id,
            title,
            options,
            decision: Some("expired".to_string()),
            decided_option_name: Some("Expired unanswered".to_string()),
            from_item: None,
        }],
        Update::Turn { stop_reason, usage } => vec![TranscriptEvent::Turn {
            id: new_id(),
            ts: now_ms(),
            stop_reason,
            usage,
            quiet: None,
        }],
        Update::Notice { level, text } => vec![TranscriptEvent::Notice {
            id: new_id(),
            ts: now_ms(),
            level,
            text,
        }],
    }
}

/// A tool call the agent has made and not yet heard back about. The tape event
/// is written again by id when it does, so the call's own timestamp and title
/// have to outlive the call; the finished line adds when it ended and the web
/// pages its output names.
pub(super) struct PendingTool {
    ts: i64,
    title: String,
    pub(super) kind: String,
    files: Option<Vec<crate::contract::ChangedFile>>,
    /// The agent's own few words for the call, when it gave them.
    words: Option<String>,
}

impl PendingTool {
    pub(super) fn event(
        &self,
        call_id: &str,
        status: ToolStatus,
        output: Option<ToolOutput>,
    ) -> TranscriptEvent {
        TranscriptEvent::Tool {
            id: format!("tool:{call_id}"),
            ts: self.ts,
            tool_call_id: call_id.to_string(),
            title: self.title.clone(),
            tool_kind: Some(self.kind.clone()),
            status,
            locations: None,
            files: self.files.clone(),
            output: output.map(|output| vec![output]),
            said: Some(crate::glance::step_said(
                &self.title,
                &self.kind,
                self.words.as_deref(),
            )),
            ended_ts: None,
            sources: None,
        }
    }
}

/// What the tape writes down in place of the event the room handed it: a
/// person's line, with the message it answers.
pub(super) fn stamped(session: &Session, mut event: TranscriptEvent, now: i64) -> TranscriptEvent {
    if let TranscriptEvent::User { reply_to, .. } = &mut event {
        *reply_to = take_fresh(&session.pending_reply, now);
    }
    event
}
