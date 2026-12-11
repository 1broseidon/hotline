//! A call's turn: hearing the person, answering through the dispatcher or a
//! teammate, and keeping what was said.

use super::acknowledgement::own_words;
use super::call_room::Handed;
use super::dispatcher::Context;
use super::heard::Words;
use super::ledger::{self, Kind};
use super::metering::BUDGET_ERROR;
use super::record::Speaker;
use super::speech::{self, Clip};
use super::spoken::sentences;
use super::synthesis::{goodbye, speech_ready};
use super::{
    BUDGET_LINE, Calls, Delivery, ERROR_LINE, IN_THE_CHAT, MAX_FAILURES, NOTHING_SAID, RETRY_LINE,
    REWRITE_WAIT, Reply, TranscriptSource, Voiced, Work, lock, realtime, routing, spoken,
};
use hotline_contract::{VoiceEndReason, VoiceEvent, VoiceState};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// The reason a transcribed utterance is dropped because the person moved
/// on: they spoke over the call, held it, or said something newer first.
const SUPERSEDED: &str = "dropped: the person spoke over the call, held it or spoke again first";

/// Where the person's words of turn `seq` went: one line in the log for every
/// utterance heard, so a report of words that got no answer can be read from
/// the log.
fn routed(id: &str, seq: u32, place: impl std::fmt::Display) {
    eprintln!("[voice] call {id}: utterance {seq}: {place}");
}

impl Calls {
    /// Playback context for the next call-thread turn, separate from the caller's words.
    pub fn take_interruption(&self, id: &str) -> Option<String> {
        self.change(id, |call| Ok(call.speech_line.pending.take()))
            .ok()
            .flatten()
    }

    pub fn file_posted(&self, thread: &hotline_contract::ThreadId, name: &str) {
        if let Some(origin) = self.thread_origin(thread) {
            let _ = self.change(&origin.call_id, |call| {
                call.conversation.file_sent(name);
                Ok(())
            });
        }
    }

    /// State travels with each Turn by turn exchange, outside the saved caller
    /// words, and so does the news that the desk will acknowledge this turn
    /// ([`Self::acknowledge`]), which changes the contract: taken here, so
    /// only the prompt that carries it is told.
    pub fn turn_instruction(&self, id: &str) -> String {
        self.change(id, |call| {
            let contract = if std::mem::take(&mut call.acknowledging) {
                spoken::ACKNOWLEDGED_CONTRACT
            } else {
                spoken::CONTRACT
            };
            Ok(format!(
                "{contract}\n{}",
                call.conversation.instruction(false)
            ))
        })
        .unwrap_or_else(|_| spoken::CONTRACT.into())
    }

    /// What a line from a live call tells the main conversation's agent,
    /// after the person's words and never on the line the person reads: the
    /// voice on the call already acknowledged the request, so the reply goes
    /// straight to the work or the answer, in the spoken contract.
    pub(crate) fn live_work_instruction(&self, id: &str) -> String {
        let recent = self
            .change(id, |call| Ok(call.conversation.instruction(false)))
            .unwrap_or_default();
        format!(
            "[Said on a live call with you; the person may hang up while you work, and you keep going either way. {} Your reply is said on the call while it is up and stays in this chat. The call's transcript is thread call:{id}: read it with read_thread when these words point at something said on the call.]\n{}\n{recent}",
            super::front::BRIEF_RULE,
            spoken::ACKNOWLEDGED_CONTRACT
        )
    }

    fn narration_instruction(&self, id: Option<&str>, written: &str) -> String {
        id.and_then(|id| {
            self.change(id, |call| {
                let pointer = call.conversation.pointer(written);
                Ok(call.conversation.instruction(pointer))
            })
            .ok()
        })
        .unwrap_or_else(|| spoken::CallContext::default().instruction(false))
    }

    pub(super) fn emit(&self, id: &str, event: VoiceEvent) {
        let _ = self.change(id, |call| {
            if let VoiceEvent::Said { id, text } = &event {
                call.last_line = Some(id.clone());
                if call.front.is_none() {
                    call.speech_line.update(id, text);
                }
            }
            let _ = call.events.send(event);
            Ok(())
        });
    }

    pub(super) fn system_line(
        &self,
        id: &str,
        text: &str,
        audio: &[u8],
        interrupted: Option<&CancellationToken>,
    ) {
        let line = self.keep(id, Speaker::Voice, text);
        self.emit(
            id,
            VoiceEvent::Said {
                id: line.clone(),
                text: text.into(),
            },
        );
        self.clip(
            id,
            &line,
            0,
            true,
            &Clip {
                mime: "audio/wav".into(),
                bytes: audio.to_vec(),
            },
            interrupted,
            Words::sentence(text),
        );
    }

    pub(super) async fn run(
        self: Arc<Self>,
        id: String,
        context: Context,
        mut work: mpsc::Receiver<Work>,
    ) {
        // Hearing and speaking fail apart: the ears' failures in a row,
        // which a step that worked clears, and the voice's refusals in a row,
        // which only speech that worked clears, since a direct call hears
        // without speaking. Either ends the call at MAX_FAILURES.
        let mut failures = 0u8;
        let mut unspoken = 0u8;
        // The person is told the voice refused once a call, not per answer.
        let mut told_unspoken = false;
        let mut cards = tokio::time::interval(Duration::from_millis(250));
        loop {
            let next = tokio::select! { biased;
                () = context.cancel.cancelled() => None,
                work = work.recv() => work,
                _ = cards.tick(), if !self.fronted(&id) => {
                    if let Some(text) = self.next_card(&id) {
                        let speech = self.change(&id, |call| {
                            call.speech = CancellationToken::new();
                            Ok(call.speech.clone())
                        });
                        if let Ok(speech) = speech {
                            let _ = self.say(&id, &text, &speech, &context.cancel).await;
                            let _ = self.change(&id, |call| { call.state(call.resting(), None); Ok(()) });
                        }
                    }
                    continue;
                }
            };
            let Some(next) = next else {
                break;
            };
            let _ = self.change(&id, |call| {
                call.voiced = Voiced::Silent;
                Ok(())
            });
            let result = match &next {
                Work::Text {
                    seq,
                    text,
                    source,
                    speech,
                } => {
                    self.respond(
                        &id,
                        &context.for_utterance(),
                        *seq,
                        text.clone(),
                        *source,
                        speech,
                    )
                    .await
                }
                Work::Live {
                    seq,
                    input,
                    committed,
                    stt,
                    speech,
                } => {
                    let receiver = lock(input).take().expect("one live consumer");
                    let transcribed = tokio::select! {
                        () = context.cancel.cancelled() => Ok(String::new()),
                        () = speech.cancelled() => Ok(String::new()),
                        result = tokio::time::timeout(Duration::from_secs(50), stt.transcribe_live(receiver, 16_000)) =>
                            result.map_err(|_| "The live voice input timed out.".to_string()).and_then(|r| r.map_err(|e| e.to_string())),
                    };
                    let bytes = committed.load(Ordering::SeqCst);
                    match transcribed {
                        Ok(text) if bytes != 0 && !speech.is_cancelled() => {
                            let _ = self.change(&id, |call| {
                                if let Some(timing) = &mut call.turn_timing {
                                    timing.mark_stt();
                                }
                                Ok(())
                            });
                            self.respond(
                                &id,
                                &context.for_utterance(),
                                *seq,
                                text,
                                TranscriptSource::Audio {
                                    duration: bytes / 32,
                                    bytes: bytes as usize,
                                },
                                speech,
                            )
                            .await
                        }
                        Ok(_) => {
                            routed(
                                &id,
                                *seq,
                                if context.cancel.is_cancelled() {
                                    "dropped: the call ended"
                                } else if speech.is_cancelled() {
                                    SUPERSEDED
                                } else {
                                    "dropped: its audio stopped before its last piece came"
                                },
                            );
                            Ok(())
                        }
                        Err(error) => {
                            routed(&id, *seq, format_args!("not heard: {error}"));
                            Err(error)
                        }
                    }
                }
                Work::Utterance {
                    seq,
                    clip,
                    duration,
                    speech,
                } => {
                    self.hear(
                        &id,
                        &context.for_utterance(),
                        *seq,
                        clip.clone(),
                        *duration,
                        speech,
                    )
                    .await
                }
                Work::Delivery(delivery, speech) | Work::Notice(delivery, speech) => {
                    let held = self
                        .change(&id, |c| Ok(c.state == VoiceState::Held))
                        .unwrap_or(true);
                    if held || speech.is_cancelled() {
                        self.push(delivery, &delivery.text);
                        Ok(())
                    } else if matches!(next, Work::Notice(..)) && self.fronted(&id) {
                        self.front_notice(&id, &delivery.text).await
                    } else if matches!(next, Work::Notice(..)) {
                        self.say(&id, &delivery.text, speech, &context.cancel).await
                    } else {
                        self.narrate(&id, &context, delivery, speech).await
                    }
                }
                Work::Answer {
                    event,
                    chunks,
                    speech,
                    posted,
                } => {
                    let chunks = lock(chunks).take().expect("one answer consumer");
                    let said = self
                        .answer(&id, event, chunks, speech, &context.cancel)
                        .await;
                    // Said whole: a posted result is done. Anything less and
                    // it is pushed as it is dropped (`Posted`).
                    if let (Ok(true), Some(posted)) = (&said, posted) {
                        posted.said();
                    }
                    said.map(|_| ())
                }
                Work::TurnOver(seq) => self.turn_over(&id, *seq, &context.cancel).await,
            };
            let voiced = self
                .change(&id, |call| Ok(std::mem::take(&mut call.voiced)))
                .unwrap_or_default();
            if let Err(error) = &result {
                eprintln!("[voice] call {id}: {} failed: {error}", next.step());
            }
            // A refused reservation is what ends a call on its budget.
            let budget_failed = result.as_ref().err().is_some_and(|e| e == BUDGET_ERROR);
            if !context.cancel.is_cancelled() {
                let interrupted = next.speech();
                if budget_failed {
                    self.system_line(&id, BUDGET_LINE, include_bytes!("assets/budget.wav"), None);
                    let _ = self.finish(&id, VoiceEndReason::Budget);
                } else if let Err(error) = &result {
                    // A voice that would not speak is no reason to ask the
                    // person to say it again: they were heard, and what would
                    // have been said is on screen.
                    let refused = match voiced {
                        Voiced::Refused(why) => Some(why),
                        _ if next.speaks() => Some(error.clone()),
                        _ => None,
                    };
                    if let Some(why) = refused {
                        unspoken += 1;
                        if unspoken >= MAX_FAILURES {
                            let line = format!("{why} Please continue by text.");
                            self.system_line(&id, &line, include_bytes!("assets/error.wav"), None);
                            let _ = self.finish(&id, VoiceEndReason::Error);
                        } else if !told_unspoken {
                            // The clip says "I can't speak right now. My answer
                            // is on screen." without the provider that refused;
                            // the line shown names it and why.
                            told_unspoken = true;
                            let line = format!("{why} The answer is in the transcript.");
                            self.system_line(
                                &id,
                                &line,
                                include_bytes!("assets/unspoken.wav"),
                                interrupted,
                            );
                        }
                    } else {
                        failures += 1;
                        if failures >= MAX_FAILURES {
                            self.system_line(
                                &id,
                                ERROR_LINE,
                                include_bytes!("assets/error.wav"),
                                None,
                            );
                            let _ = self.finish(&id, VoiceEndReason::Error);
                        } else {
                            self.system_line(
                                &id,
                                RETRY_LINE,
                                include_bytes!("assets/retry.wav"),
                                interrupted,
                            );
                        }
                    }
                } else {
                    failures = 0;
                    if matches!(voiced, Voiced::Spoke) {
                        unspoken = 0;
                    }
                }
            }
            if let Work::Delivery(delivery, _) | Work::Notice(delivery, _) = &next
                && (result.is_err() || context.cancel.is_cancelled())
            {
                self.push(delivery, &delivery.text);
            }
            let _ = self.change(&id, |call| {
                if matches!(
                    next,
                    Work::Utterance { .. } | Work::Live { .. } | Work::Text { .. }
                ) {
                    call.input = None;
                    call.utterance_pending = false;
                    if call.target.is_none() {
                        call.first_clip_started = None;
                    }
                }
                if call.state != VoiceState::Held {
                    call.state(call.resting(), None);
                }
                Ok(())
            });
        }
        while let Ok(work) = work.try_recv() {
            if let Work::Delivery(d, _) | Work::Notice(d, _) = work {
                self.push(&d, &d.text);
            }
        }
    }

    pub(super) async fn hear(
        self: &Arc<Self>,
        id: &str,
        context: &Context,
        seq: u32,
        clip: Clip,
        duration: u32,
        speech_cancel: &CancellationToken,
    ) -> Result<(), String> {
        let services = self.speech_for(id)?;
        let stt = services
            .stt
            .as_ref()
            .ok_or("This call does not have a remote transcription provider.")?;
        let bytes = clip.bytes.len();
        let billable_ms = speech::billable_ms(&clip.mime, bytes, duration);
        self.pay(
            Kind::Stt,
            ledger::stt_usd(&stt.id().provider_id, f64::from(billable_ms) / 1000.0),
        )?;
        let text = tokio::select! {
            () = context.cancel.cancelled() => return Ok(()),
            () = speech_cancel.cancelled() => {
                routed(id, seq, SUPERSEDED);
                return Ok(());
            }
            text = stt.transcribe(clip) => text.map_err(|e| {
                routed(id, seq, format_args!("not heard: {e}"));
                e.to_string()
            })?,
        };
        if context.cancel.is_cancelled() {
            routed(id, seq, "dropped: the call ended");
            return Ok(());
        }
        let _ = self.change(id, |call| {
            if let Some(timing) = &mut call.turn_timing {
                timing.mark_stt();
            }
            Ok(())
        });
        self.respond(
            id,
            context,
            seq,
            text,
            TranscriptSource::Audio { duration, bytes },
            speech_cancel,
        )
        .await
    }

    pub(super) async fn respond(
        self: &Arc<Self>,
        id: &str,
        context: &Context,
        seq: u32,
        text: String,
        source: TranscriptSource,
        speech_cancel: &CancellationToken,
    ) -> Result<(), String> {
        if context.cancel.is_cancelled() {
            routed(id, seq, "dropped: the call ended");
            return Ok(());
        }
        if speech_cancel.is_cancelled() {
            routed(id, seq, SUPERSEDED);
            return Ok(());
        }
        let text = text.trim().chars().take(8_000).collect::<String>();
        // A local front's reply to these words may have started before the
        // commit; on any way but the local front's, dropping it stops it.
        let speculated = self.speculated(id, seq);
        // What a front relays, it heard: the call was shown and kept that.
        let relayed = matches!(source, TranscriptSource::Front);
        if !relayed {
            self.emit(
                id,
                VoiceEvent::Heard {
                    seq,
                    text: text.clone(),
                },
            );
        }
        if text.is_empty() {
            routed(id, seq, "dropped: no words were heard in it");
            return Ok(());
        }
        let target = self.change(id, |call| {
            if !relayed {
                call.conversation.begin_turn();
            }
            Ok(call.target.clone())
        })?;
        if target.is_none() {
            if !relayed {
                self.keep(id, Speaker::Person, &text);
            }
        } else {
            let _ = self.change(id, |call| {
                call.words.clone_from(&text);
                Ok(())
            });
        }
        // Whether a card waits for the person's answer, read before their
        // words can settle it ([`Self::answer_card_words`]).
        let mut card = false;
        if !relayed {
            card = self
                .change(id, |call| {
                    call.caller_speaking = false;
                    // A card answered on an earlier turn does not turn this
                    // turn's work away, as on a live call (`duplex.rs`).
                    call.cards.answered = false;
                    Ok(call.cards.waiting())
                })
                .unwrap_or(false);
            if let Some(answer) = self.answer_card_words(id, &text).await {
                routed(id, seq, "the answer to the card the call said");
                if target.is_some() {
                    self.keep(id, Speaker::Person, &text);
                }
                return self.say(id, &answer, speech_cancel, &context.cancel).await;
            }
        }
        if goodbye(&text) && source.permits_goodbye() {
            routed(id, seq, "goodbye: the call ends");
            if self
                .say(id, "Goodbye.", speech_cancel, &context.cancel)
                .await
                .is_err()
            {
                self.system_line(
                    id,
                    "Goodbye.",
                    include_bytes!("assets/goodbye.wav"),
                    Some(speech_cancel),
                );
            }
            let _ = self.finish(id, VoiceEndReason::Goodbye);
            return Ok(());
        }
        let route = if target.is_some() {
            self.desk_route(id, &text, card)
        } else {
            routing::Route::Front
        };
        if route == routing::Route::Core {
            routed(
                id,
                seq,
                "for the teammate, not the local front: a short reply to its question or a card",
            );
        } else if target.is_some()
            && let Some(answered) = self
                .local_turn(
                    id,
                    seq,
                    &text,
                    speculated,
                    route,
                    speech_cancel,
                    &context.cancel,
                )
                .await
        {
            routed(id, seq, "for the local front to answer");
            return answered;
        }
        if let Some(target) = target {
            return match self
                .hand_over(id, context, seq, &target, &text, speech_cancel)
                .await
            {
                Ok(handed) => {
                    routed(id, seq, handed);
                    Ok(())
                }
                Err(error) => {
                    routed(id, seq, format_args!("not handed to the teammate: {error}"));
                    Err(error)
                }
            };
        }
        if let Err(error) = self.ready_for(id) {
            routed(id, seq, format_args!("not answered: {error}"));
            return Err(error);
        }
        routed(id, seq, "for the call assistant to answer");
        let dispatcher = self.dispatcher()?;
        let context = context.clone();
        let (output, mut answers) = mpsc::channel(8);
        let produce = async {
            tokio::time::timeout(
                Duration::from_secs(60),
                dispatcher.answer_stream(context.clone(), &text, self.ledger.clone(), output),
            )
            .await
            .map_err(|_| "The voice dispatcher timed out.".to_string())?
        };
        let reply = Mutex::new(Reply::default());
        let consume = self.say_reply(id, &mut answers, &reply, speech_cancel, &context.cancel);
        tokio::select! {
            () = context.cancel.cancelled() => Ok(()),
            result = async {
                let (produced, spoken) = tokio::join!(produce, consume);
                let kept = self.keep_reply(id, std::mem::take(&mut *lock(&reply)));
                if [&produced, &spoken].iter().any(|result| result.as_ref().err().is_some_and(|e| e == BUDGET_ERROR)) {
                    Err(BUDGET_ERROR.to_string())
                } else {
                    produced.and(spoken).and(kept)
                }
            } => result,
        }
    }

    /// Where the desk sends turn `text` on a call with a local front, before
    /// the model sees it ([`routing`]); [`routing::Route::Front`] on any
    /// other call.
    fn desk_route(&self, id: &str, text: &str, card: bool) -> routing::Route {
        self.change(id, |call| {
            Ok(if call.local.is_some() {
                routing::route(text, call.route_facts(card))
            } else {
                routing::Route::Front
            })
        })
        .unwrap_or(routing::Route::Front)
    }

    /// Hands the person's words on a direct call to the teammate's session,
    /// with the desk's acknowledgement asked for beside them when it is on,
    /// and waits for the turn they are, wherever they went.
    async fn hand_over(
        self: &Arc<Self>,
        id: &str,
        context: &Context,
        seq: u32,
        target: &str,
        text: &str,
        speech_cancel: &CancellationToken,
    ) -> Result<Handed, String> {
        self.ready_for(id)?;
        let thread = self
            .change(id, |call| Ok(call.thread.clone()))?
            .ok_or("The call has no thread.")?;
        let room = self.live_room().ok_or("The desk has closed.")?;
        // With `voice.acknowledge` on, the desk asks for a line to say for
        // the teammate beside the hand-off, never holding it up.
        let acknowledging = self.acknowledge(id, seq, target, text, speech_cancel, &context.cancel);
        let prompted = room.call_prompt(target, &thread, text).await;
        if let Some(tell) = acknowledging {
            self.told(id, tell, prompted.is_ok());
        }
        let handed = prompted?;
        self.change(id, |call| {
            if let Some(timing) = &mut call.turn_timing {
                timing.mark_dispatch();
            }
            call.wait_for_turn(seq);
            Ok(())
        })?;
        Ok(handed)
    }

    /// The teammate's session is done with turn `seq`: the call stops
    /// waiting on it, and on any earlier turn. When that was the turn of the
    /// person's latest words and nothing of the teammate's was said since
    /// them, as when a turn fails or ends silent, the call says so
    /// ([`NOTHING_SAID`]) rather than only going back to listening.
    async fn turn_over(&self, id: &str, seq: u32, ended: &CancellationToken) -> Result<(), String> {
        let unanswered = self.change(id, |call| {
            let Some(finished) = call.answering.filter(|answering| *answering <= seq) else {
                return Ok(None);
            };
            call.answering = None;
            let silent = call.front.is_none()
                && call.state != VoiceState::Held
                && !call.utterance_pending
                && call.seq == Some(finished)
                && !own_words(call);
            Ok(silent.then(|| (finished, call.speech.clone())))
        });
        let Ok(Some((finished, speech))) = unanswered else {
            return Ok(());
        };
        eprintln!("[voice] call {id}: turn {finished} ended with nothing said for it");
        self.say(id, NOTHING_SAID, &speech, ended).await
    }

    pub(super) async fn summary(
        &self,
        id: Option<&str>,
        delivery: &Delivery,
    ) -> Result<String, String> {
        if speech_ready(&delivery.text) && !spoken::carries_more(&delivery.text) {
            return Ok(delivery.text.trim().to_string());
        }
        let fallback = || {
            sentences(&delivery.text)
                .into_iter()
                .next()
                .unwrap_or_default()
        };
        if delivery.text.len() > 32_000 {
            return Ok(fallback());
        }
        let Ok(dispatcher) = self.dispatcher() else {
            return Ok(fallback());
        };
        let result = tokio::time::timeout(
            Duration::from_secs(30),
            dispatcher.narrate(
                &delivery.name,
                &delivery.text,
                &self.narration_instruction(id, &delivery.text),
                self.ledger.clone(),
            ),
        )
        .await;
        match result {
            Ok(Err(error)) if error == BUDGET_ERROR => Err(error),
            Ok(Ok(text)) if !text.trim().is_empty() => Ok(sentences(&text).join(" ")),
            _ => Ok(fallback()),
        }
    }

    pub async fn narrate(
        &self,
        id: &str,
        context: &Context,
        delivery: &Delivery,
        speech: &CancellationToken,
    ) -> Result<(), String> {
        self.ready_for(id)?;
        let text = tokio::select! {
            () = context.cancel.cancelled() => return Ok(()),
            () = speech.cancelled() => { self.push(delivery, &delivery.text); return Ok(()); },
            text = self.summary(Some(id), delivery) => text?,
        };
        if text.is_empty() {
            return Ok(());
        }
        // Hold/interrupt may win while the narrator is completing. Decide publication
        // under the same lock as those commands, just as for audio clips.
        let published = self.change(id, |call| {
            if call.state == VoiceState::Held || speech.is_cancelled() {
                return Ok(false);
            }
            let _ = call.events.send(VoiceEvent::Delivery {
                persona_id: delivery.persona.clone(),
                event_id: delivery.event.clone(),
                text: text.clone(),
            });
            Ok(true)
        })?;
        if !published {
            self.push(delivery, &delivery.text);
            return Ok(());
        }
        self.say(id, &text, speech, &context.cancel).await
    }

    /// A teammate's reply on its own call, said as it streams in: its spoken
    /// version ([`spoken::Spoken`]) sentence by sentence as one line, kept on
    /// the call's thread once it is over. A reply that wrote none is said
    /// as its own prose on Turn by turn; live work may use [`Self::unspoken`].
    /// Speaking over it stops it at once, so the call is free for what the person says; the chat has the
    /// written version in any case. A reply that reaches its end is counted
    /// by how it was said ([`Self::count`]). Answers whether it was said
    /// whole: every sentence handed to the call's voice, nothing cut.
    pub(super) async fn answer(
        &self,
        id: &str,
        event: &str,
        mut chunks: mpsc::UnboundedReceiver<String>,
        speech: &CancellationToken,
        ended: &CancellationToken,
    ) -> Result<bool, String> {
        if speech.is_cancelled() {
            return Ok(false);
        }
        let turn_by_turn = !self.fronted(id);
        let (sentences, mut said) = mpsc::channel(8);
        let pointed = std::sync::atomic::AtomicBool::new(false);
        let pointer_added = &pointed;
        let split = async move {
            let mut spoken = if turn_by_turn {
                spoken::Spoken::streaming()
            } else {
                spoken::Spoken::default()
            };
            let mut whole = String::new();
            let mut first_unit_recorded = false;
            while let Some(chunk) = chunks.recv().await {
                whole.push_str(&chunk);
                for sentence in spoken.push(&chunk) {
                    if !first_unit_recorded && !spoken::speech_text(&sentence).is_empty() {
                        first_unit_recorded = true;
                        let _ = self.change(id, |call| {
                            if let Some(timing) = &mut call.turn_timing {
                                timing.mark_first_unit();
                            }
                            Ok(())
                        });
                    }
                    if sentences.send(sentence).await.is_err() {
                        return;
                    }
                }
            }
            let rest = match spoken.finish() {
                spoken::Ending::Spoken(rest) => {
                    self.count(id, event, spoken::path(&whole));
                    rest
                }
                spoken::Ending::Untagged(opening) if turn_by_turn => {
                    if !spoken::said_as_written(&spoken::versions(&whole).written) {
                        self.count(id, event, spoken::Path::Untagged);
                    }
                    opening
                }
                spoken::Ending::Untagged(opening) => {
                    self.unspoken(id, event, &whole, opening, speech).await
                }
            };
            for sentence in rest {
                if !first_unit_recorded && !spoken::speech_text(&sentence).is_empty() {
                    first_unit_recorded = true;
                    let _ = self.change(id, |call| {
                        if let Some(timing) = &mut call.turn_timing {
                            timing.mark_first_unit();
                        }
                        Ok(())
                    });
                }
                if sentences.send(sentence).await.is_err() {
                    return;
                }
            }
            // All the reply had was left out as not speech: the call says
            // where it is rather than nothing, in a fixed line.
            if !first_unit_recorded && spoken.withheld() && !speech.is_cancelled() {
                let _ = sentences.send(IN_THE_CHAT.to_string()).await;
                return;
            }
            // A line left out as not speech is in the chat: pointed to as
            // code and tables are.
            let unsaid = spoken.withheld();
            let versions = spoken::versions(&whole);
            let written = versions.written;
            let written = self
                .change(id, |call| Ok(call.conversation.result_text(&written)))
                .unwrap_or(written);
            if !speech.is_cancelled()
                && (unsaid || versions.spoken.as_deref() != Some(written.as_str()))
            {
                let instruction = self.change(id, |call| {
                    Ok(call.conversation.pointer_unsaid(&written, unsaid).then(|| {
                        format!("{} Only supply the brief contextual pointer now; the answer has already been spoken. Do not repeat it.", call.conversation.instruction(true))
                    }))
                }).ok().flatten();
                if let Some(instruction) = instruction
                    && let Ok(assistant) = self.dispatcher()
                    && let Ok(Ok(pointer)) = tokio::time::timeout(
                        REWRITE_WAIT,
                        assistant.rewrite(
                            "",
                            &written,
                            &self.said_lately(id, super::dispatcher::REWRITE_SAID_LINES),
                            &instruction,
                            self.ledger.clone(),
                        ),
                    )
                    .await
                {
                    pointer_added.store(!pointer.trim().is_empty(), Ordering::Relaxed);
                    for sentence in spoken::sentences(&pointer) {
                        if sentences.send(sentence).await.is_err() {
                            return;
                        }
                    }
                }
            }
        };
        let reply = Mutex::new(Reply::default());
        let say = self.say_reply(id, &mut said, &reply, speech, ended);
        let (result, whole) = tokio::select! {
            () = speech.cancelled() => (Ok(()), false),
            () = ended.cancelled() => (Ok(()), false),
            ((), said) = async { tokio::join!(split, say) } => (said, true),
        };
        let whole = whole && !speech.is_cancelled() && !ended.is_cancelled();
        let reply = std::mem::take(&mut *lock(&reply));
        let _ = self.change(id, |call| {
            call.streams.remove(event);
            // A reply that ends asking the person something: while nothing
            // is said after it, a short answer is the teammate's to hear.
            if !reply.line.is_empty() {
                call.teammate_asked =
                    super::routing::ends_in_question(&reply.text).then(|| reply.line.clone());
            }
            Ok(())
        });
        if pointed.load(Ordering::Relaxed)
            && let Ok((Some(persona), thread, false)) = self.change(id, |call| {
                Ok((
                    call.target.clone(),
                    call.thread.clone(),
                    call.front.is_some(),
                ))
            })
        {
            self.keep_spoken(&persona, thread, event, &reply.text);
        }
        let kept = self.keep_reply(id, reply);
        result.and(kept).map(|()| whole)
    }

    /// What is said of a teammate's whole reply that wrote no spoken version.
    /// One short line, such as the line the contract asks for before a tool,
    /// is said as written and not counted. Anything longer was written to be
    /// read, so the call assistant says it again to be heard
    /// ([`Self::rewrite`]); without one, or when that fails, the call says
    /// the reply's opening.
    pub(super) async fn unspoken(
        &self,
        id: &str,
        event: &str,
        whole: &str,
        opening: Vec<String>,
        speech: &CancellationToken,
    ) -> Vec<String> {
        let written = spoken::versions(whole).written;
        if written.trim().is_empty() || spoken::said_as_written(&written) {
            return opening;
        }
        if let Some(rewritten) = self.rewrite(id, event, &written, speech).await {
            self.count(id, event, spoken::Path::Rewritten);
            sentences(&rewritten)
        } else {
            self.count(id, event, spoken::Path::Untagged);
            opening
        }
    }

    /// A reply written only to be read, said again by the call assistant as
    /// it would be on a phone call ([`Dispatcher::rewrite`]), from the reply
    /// and the person's last words, and kept as what was said for it. The
    /// call remains responsive while it is written. `None`, and a line in
    /// the log, when the desk has no call assistant, the Chat budget refuses it, it fails,
    /// or it takes longer than [`REWRITE_WAIT`]: none of those ends the call.
    pub(super) async fn rewrite(
        &self,
        id: &str,
        event: &str,
        written: &str,
        speech: &CancellationToken,
    ) -> Option<String> {
        let failed = |why: &str| {
            eprintln!(
                "[voice] reply {event} on call {id} was not rewritten, so its opening is said: {why}"
            );
        };
        let assistant = match self.dispatcher() {
            Ok(assistant) => assistant,
            Err(error) => {
                failed(&error);
                return None;
            }
        };
        let (persona, words) = self
            .change(id, |call| {
                if call.state != VoiceState::Held && !speech.is_cancelled() {
                    call.state(VoiceState::Thinking, None);
                }
                Ok((call.target.clone(), call.words.clone()))
            })
            .ok()?;
        let said = self.said_lately(id, super::dispatcher::REWRITE_SAID_LINES);
        let rewritten = tokio::time::timeout(
            REWRITE_WAIT,
            assistant.rewrite(
                &words,
                written,
                &said,
                &self.narration_instruction(Some(id), written),
                self.ledger.clone(),
            ),
        )
        .await;
        match rewritten {
            Ok(Ok(text)) if !spoken::speech_text(&text).is_empty() => {
                let text = text.trim().to_string();
                // A live result is work; the provider records the words it actually says.
                if let Some(persona) = persona
                    && !self.fronted(id)
                {
                    let thread = self
                        .change(id, |call| Ok(call.thread.clone()))
                        .ok()
                        .flatten();
                    self.keep_spoken(&persona, thread, event, &text);
                }
                Some(text)
            }
            Ok(Ok(_)) => {
                failed("it came back empty");
                None
            }
            Ok(Err(error)) => {
                failed(&error);
                None
            }
            Err(_) => {
                failed(&format!("it took longer than {REWRITE_WAIT:?}"));
                None
            }
        }
    }

    /// Keeps a rewrite as what was said for its reply, on the reply's first
    /// bubble, where a reply's own spoken version is kept
    /// (`Room::voice_spoken`). The session writes the reply just after it
    /// hands the reply to the call, so a rewrite that comes back first waits
    /// a moment for it.
    pub(super) fn keep_spoken(
        &self,
        persona: &str,
        thread: Option<hotline_contract::ThreadId>,
        event: &str,
        spoken: &str,
    ) {
        let room = self.room.clone();
        let (persona, event, spoken) = (persona.to_string(), event.to_string(), spoken.to_string());
        tokio::spawn(async move {
            for _ in 0..20 {
                let Some(room) = room.upgrade() else {
                    return;
                };
                if thread.as_ref().map_or_else(
                    || room.voice_spoken(&persona, &event, &spoken),
                    |thread| room.call_spoken(&persona, thread, &event, &spoken),
                ) {
                    return;
                }
                drop(room);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            eprintln!(
                "[voice] reply {event} was rewritten and said, but was never written, so the rewrite is not kept"
            );
        });
    }

    /// Counts a teammate's reply on a call to it under the model that wrote
    /// it, and says so in one line of the log.
    pub(super) fn count(&self, id: &str, event: &str, path: spoken::Path) {
        let Ok(Some(persona)) = self.change(id, |call| Ok(call.target.clone())) else {
            return;
        };
        let model = self.writer(&persona);
        eprintln!(
            "[voice] reply {event} on call {id} by {model}: {}",
            path.name()
        );
        self.replies.count(&model, path);
    }

    /// The agent and model a teammate's replies come from, as the counts
    /// name them: `hotline/` and the model for Hotline Agent, `acp/` and the
    /// adapter for an ACP agent, then the model its session reports, if any.
    pub(super) fn writer(&self, persona_id: &str) -> String {
        let persona = hotline_room::room::roster(&self.log)
            .into_iter()
            .find(|persona| persona.id == persona_id);
        let reported = self
            .live_room()
            .and_then(|room| room.info(persona_id))
            .and_then(|info| info.current_model_id);
        let model = reported
            .or_else(|| {
                persona
                    .as_ref()
                    .and_then(|persona| persona.model_id.clone())
            })
            .filter(|model| !model.is_empty());
        let agent = match persona.map(|persona| persona.backend_id) {
            Some(backend) if backend == "hotline" => backend,
            Some(backend) => format!("acp/{backend}"),
            None => "unknown".to_string(),
        };
        match model {
            Some(model) => format!("{agent}/{model}"),
            None => agent,
        }
    }

    /// Whether a call with this front may begin: a front that costs nothing
    /// is never refused, a paid one needs the Voice budget to have room.
    pub fn front_ready(&self, front: &dyn realtime::Realtime) -> Result<(), String> {
        let provider = front.id().provider_id;
        let kinds: &[Kind] = if front.is_subscription() || ledger::front_usd(&provider, 1.0) == 0.0
        {
            &[]
        } else {
            &[Kind::Front]
        };
        self.ledger
            .ready(kinds)
            .map_err(|_| BUDGET_ERROR.to_string())
    }

    /// Counts `seconds` of a call's front against the Voice budget. Nothing
    /// for a subscription login. `Err` says the budget is spent and the call
    /// should end.
    pub fn front_spend(&self, front: &dyn realtime::Realtime, seconds: f64) -> Result<(), String> {
        if front.is_subscription() {
            return Ok(());
        }
        let usd = ledger::front_usd(&front.id().provider_id, seconds);
        self.pay(Kind::Front, usd)
    }

    /// What the person said to the front, as the front heard it. Kept on the
    /// call's thread and nowhere else: the teammate is handed the words by
    /// [`front::Front`], not by this.
    pub fn front_heard(&self, id: &str, text: &str) -> String {
        self.keep(id, Speaker::Person, text)
    }

    /// What the front said to the person, kept on the call's thread and never
    /// on the teammate's tape.
    pub fn front_said(&self, id: &str, text: &str) -> String {
        self.keep(id, Speaker::Voice, text)
    }

    /// A line said on a direct call, kept on the call's thread. The line's id
    /// is what the clients know it by; the write is made behind the call.
    pub(super) fn keep(&self, id: &str, speaker: Speaker, text: &str) -> String {
        let line = Uuid::new_v4().to_string();
        self.keep_as(id, speaker, &line, text);
        line
    }

    pub(super) fn keep_as(&self, id: &str, speaker: Speaker, line: &str, text: &str) {
        let heard_by = self.change(id, |call| {
            let Some(record) = &call.record else {
                return Ok(None);
            };
            record.said(speaker, line, text);
            Ok((speaker == Speaker::Person)
                .then(|| record.persona().map(str::to_string))
                .flatten())
        });
        // The person's line counts as heard once the call list is let go of:
        // counting takes the room's exchange lock, and the room holds that
        // lock while it writes cards, which it tells the calls of.
        if let Ok(Some(persona)) = heard_by
            && let Some(room) = self.live_room()
        {
            room.person_heard(&persona);
        }
    }

    /// A reply said sentence by sentence, kept once and whole: on a direct
    /// call as one line of the call's thread under the id the clients were
    /// shown, including a fallback desk call's own transcript.
    pub(super) fn keep_reply(&self, id: &str, reply: Reply) -> Result<(), String> {
        if reply.text.is_empty() {
            return Ok(());
        }
        let direct = self.change(id, |call| {
            call.conversation.remember(&reply.text);
            Ok(call.target.is_some())
        })?;
        if !direct {
            self.keep_as(id, Speaker::Voice, &reply.line, &reply.text);
        }
        Ok(())
    }

    /// Speech is priced from what is sent (seconds of audio, characters of
    /// text) and no provider reports usage back, so the reservation is the
    /// charge and nothing is settled afterwards.
    pub(super) fn pay(&self, kind: Kind, usd: f64) -> Result<(), String> {
        self.ledger
            .reserve(kind, usd)
            .map(drop)
            .map_err(|_| BUDGET_ERROR.to_string())
    }
}
