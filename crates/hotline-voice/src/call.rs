//! A call's life: starting it, holding it, interrupting it and ending it.

use super::dispatcher::Context;
use super::duplex::Front;
use super::heard::{Playback, Stop};
use super::record::Record;
use super::{CALLS_OFF, Call, CallSpeech, Calls, Hold, THINKING_AGAIN, Voiced, lock, paid_kinds};
use hotline_contract::{
    VoiceCall, VoiceCallMode, VoiceEndReason, VoiceEvent, VoiceInputMode, VoicePlayed, VoiceState,
};
use hotline_room::room_handle::RoomHandle;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

/// What a call is started with: whom it is to, how it hears and speaks, and
/// whether it asks for a front, with the rate the microphone sends that front.
pub struct CallRequest {
    pub target: Option<String>,
    pub thread: Option<hotline_contract::ThreadId>,
    pub stream_audio: bool,
    pub input_mode: VoiceInputMode,
    pub mode: VoiceCallMode,
    pub mic_rate: Option<u32>,
    /// Turn by turn only: the desk ends the person's turns ([`super::listen`]).
    pub endpoint: bool,
    /// The language the person speaks, when the client says.
    pub locale: Option<String>,
}

/// Who is on a call's connection, as the core knows them. The core puts it
/// there and reads it back ([`Calls::seat`]); a call only carries it, since
/// what a seat may do is not voice's to know.
pub type CallSeat = Arc<dyn std::any::Any + Send + Sync>;

pub(super) struct Connection {
    owner: String,
    seat: CallSeat,
    replaced: CancellationToken,
    disconnected: CancellationToken,
}

impl Calls {
    pub fn start(
        self: &Arc<Self>,
        id: &str,
        room: Arc<dyn RoomHandle>,
    ) -> Result<VoiceCall, String> {
        self.start_target(id, None, false, room)
    }

    pub fn start_target(
        self: &Arc<Self>,
        id: &str,
        target: Option<String>,
        stream_audio: bool,
        room: Arc<dyn RoomHandle>,
    ) -> Result<VoiceCall, String> {
        self.start_with_input(id, target, stream_audio, VoiceInputMode::Audio, room)
    }

    pub fn start_with_input(
        self: &Arc<Self>,
        id: &str,
        target: Option<String>,
        stream_audio: bool,
        input_mode: VoiceInputMode,
        room: Arc<dyn RoomHandle>,
    ) -> Result<VoiceCall, String> {
        let request = CallRequest {
            target,
            thread: None,
            stream_audio,
            input_mode,
            mode: VoiceCallMode::Selected,
            mic_rate: None,
            endpoint: false,
            locale: None,
        };
        self.start_call(id, request, room)
    }

    /// Starts a call in the selected mode; live failures never select Turn by turn.
    pub fn start_call(
        self: &Arc<Self>,
        id: &str,
        request: CallRequest,
        room: Arc<dyn RoomHandle>,
    ) -> Result<VoiceCall, String> {
        let result = self.start_requested(id, request, room);
        if let Err(reason) = &result {
            eprintln!("[voice] call {id}: start refused: {reason}");
        }
        result
    }

    fn start_requested(
        self: &Arc<Self>,
        id: &str,
        request: CallRequest,
        room: Arc<dyn RoomHandle>,
    ) -> Result<VoiceCall, String> {
        let CallRequest {
            target,
            thread,
            stream_audio,
            input_mode,
            mode,
            mic_rate,
            endpoint,
            locale,
        } = request;
        let desk = target.is_none();
        if desk && thread.is_some() {
            return Err("Choose the thread's teammate before calling.".into());
        }
        let target = target.or_else(|| hotline_room::room::team_lead(&self.log));
        let live = mode == VoiceCallMode::Front
            || (mode == VoiceCallMode::Selected && self.front_selected());
        eprintln!("[voice] call {id}: start requested={mode:?} live={live}");
        if self.settings().calls_off {
            return Err(CALLS_OFF.into());
        }
        if let Some(target) = &target
            && !hotline_room::room::roster(&self.log)
                .iter()
                .any(|persona| &persona.id == target)
        {
            return Err("That teammate is no longer on this desk.".into());
        }
        let existing_thread = thread.is_some();
        let thread = target
            .as_ref()
            .map(|_| thread.unwrap_or_else(|| hotline_contract::ThreadId::call(id)));
        if existing_thread && let (Some(target), Some(thread)) = (&target, &thread) {
            self.live_room()
                .ok_or("The desk has closed.")?
                .validate_call_thread(target, thread)?;
        }
        Uuid::parse_str(id).map_err(|_| "A voice call needs a UUID.".to_string())?;
        // Starting writes to the room: what the replaced calls leave, this
        // call's link in the teammate's chat, then the replaced calls' ends.
        // A write to the room takes the room's own locks, and the room asks
        // the calls things from its own code, so the start never writes with
        // `calls` held, whatever the room holds while it asks. It decides
        // under `calls`; with it let go of, writes what the replaced calls
        // leave and this call's link; puts the call in under `calls` again;
        // and with it let go of again, queues the replaced calls' ends. The
        // room answers an end by asking whether anyone is still on its
        // thread, so it is asked only once this call is in the list to say
        // yes for a thread the two share. Starts are one at a time
        // (`starting`), so no other start comes between the steps; anything
        // else that looks in between finds the older calls ended and this
        // one not in the list yet.
        let _starting = lock(&self.starting);
        // A front hears for itself; a desk that cannot load its voice
        // detector says so, and the client ends turns as before. The
        // detector loads its model, so it is made before the calls are
        // locked, and only for a call not already made. It is made under
        // `starting`, which is always taken before `calls` (`is_up` takes
        // `calls` and lets it go at once), so a second start of the same
        // call waits for the first to put it in and makes no listener.
        let listener = (endpoint && !live && !self.is_up(id))
            .then(|| {
                let loading = Instant::now();
                let made = super::listen::Listener::new(
                    input_mode,
                    locale.as_deref(),
                    self.room.speech_root(),
                );
                eprintln!(
                    "[voice] call {id}: the desk ends turns, its listener ready in {}ms",
                    loading.elapsed().as_millis()
                );
                made
            })
            .and_then(|listener| {
                listener
                    .map_err(|why| {
                        eprintln!("[voice] call {id}: the desk cannot end turns: {why}");
                    })
                    .ok()
            });
        let mut calls = lock(&self.calls);
        if let Some(call) = calls.iter().find(|call| call.id == id)
            && (call.desk != desk
                || call.target != target
                || call.thread != thread
                || call.stream_audio != stream_audio
                || call.input_mode != input_mode
                || (call.front.is_some() != live))
        {
            return Err("A call cannot change its target or input/output mode.".into());
        }
        if calls.iter().any(|call| call.id == id) {
            return Ok(started(&calls, id, target, input_mode, stream_audio));
        }
        let realtime = if live {
            Some(self.required_front()?)
        } else {
            eprintln!("[voice] call {id}: turn by turn, chosen for this call or in Settings");
            None
        };
        let speech_services = match &realtime {
            Some(front) => CallSpeech::front(front.as_ref()),
            None => self.resolve_speech(input_mode, target.as_deref())?,
        };
        if target.is_none() && !live {
            self.dispatcher()?;
        }
        // Only the budgets this call would pay into can refuse it.
        if !live {
            let assistant = self.assistant_for(target.as_deref());
            self.ledger
                .ready(&paid_kinds(Some(&speech_services), assistant.as_deref()))
                .map_err(|e| e.to_string())?;
        }
        let replaced: Vec<_> = calls
            .iter_mut()
            .filter_map(|call| call.end_unwritten(VoiceEndReason::Replaced))
            .collect();
        drop(calls);
        for closing in &replaced {
            closing.detach();
        }
        let record = Record::open(
            self.room.clone(),
            &thread
                .clone()
                .unwrap_or_else(|| hotline_contract::ThreadId::call(id)),
            target.as_deref(),
        );
        // A local front answers first on a Turn by turn call to a
        // teammate, when the room set one. Which one is read from the
        // room's settings and the connected providers, so with `calls` let
        // go of; it warms on a task of its own once the call is in the list.
        let local = (realtime.is_none() && !desk && target.is_some())
            .then(|| super::local_front::configured(self))
            .flatten()
            .and_then(super::local_front::LocalFront::new);
        if local.is_some() {
            eprintln!("[voice] call {id}: turn by turn with a local front");
        }
        let mut calls = lock(&self.calls);
        while calls.len() >= 32 {
            calls.pop_front();
        }
        // A call to a teammate, not the desk, has its thread's agent
        // started now, below, when it is Turn by turn.
        let prepare = (!desk)
            .then(|| target.clone().zip(thread.clone()))
            .flatten();
        let (tx, rx) = mpsc::channel(16);
        let cancel = CancellationToken::new();
        calls.push_back(Call {
            conversation: super::spoken::CallContext::default(),
            id: id.into(),
            output: speech_services.tts.output_mime().into(),
            target: target.clone(),
            desk,
            thread,
            stream_audio,
            input_mode,
            speech_services,
            input: None,
            spoken_events: VecDeque::new(),
            connection: None,
            hold: Hold::Off,
            reconnecting: false,
            state: VoiceState::Listening,
            reason: None,
            seq: None,
            activity: Instant::now(),
            events: broadcast::channel(128).0,
            work: tx,
            cancel: cancel.clone(),
            speech: CancellationToken::new(),
            deliveries: CancellationToken::new(),
            utterance_pending: false,
            first_clip_started: None,
            turn_timing: None,
            endpoint_marks: None,
            waiting_sound: false,
            last_spoken_at: None,
            overrun_nudged: false,
            feedback_at: None,
            answering: None,
            streams: HashMap::new(),
            cut: VecDeque::new(),
            speech_line: super::heard::SpeechLine::default(),
            interrupted_through: None,
            record: Some(record),
            words: String::new(),
            acknowledging: false,
            ack_line: None,
            progress: super::progress::Progress::default(),
            last_llm_spoken: None,
            session_ready: Some(None),
            front: realtime.is_some().then(|| Front::new(mic_rate)),
            local: local.clone(),
            live_error: None,
            cards: super::cards::Queue::default(),
            caller_speaking: false,
            voiced: Voiced::Silent,
            listener,
            last_line: None,
            teammate_asked: None,
        });
        // The local front's warm-up looks the call up first, so it starts
        // once the call is in the list.
        if let Some(local) = local {
            let (this, id) = (self.clone(), id.to_string());
            tokio::spawn(async move { local.warm(&this, &id).await });
        }
        if let Some(wake) = calls
            .iter()
            .find(|call| call.id == id)
            .and_then(|call| call.listener.as_ref())
            .filter(|listener| listener.hears_words())
            .map(|listener| listener.wake.clone())
        {
            tokio::spawn(self.clone().endpoint_timer(id.into(), cancel.clone(), wake));
        }
        if let Some(realtime) = realtime {
            // What the person hands the main conversation from this call
            // carries the app they called from, as a typed line does.
            let front = self.clone().run_front(id.into(), realtime, cancel.clone());
            match crate::call_room::prompt_client() {
                Some(client) => {
                    tokio::spawn(crate::call_room::PROMPT_CLIENT.scope(client, front));
                }
                None => {
                    tokio::spawn(front);
                }
            }
        } else {
            tokio::spawn(self.clone().waiting_sound(id.into(), cancel.clone()));
            let speech_services = calls
                .iter()
                .find(|call| call.id == id)
                .map(|call| call.speech_services.clone());
            // The desk's own models are let go when idle and take seconds
            // to load, so they load now rather than inside the first
            // utterance or reply, and stay loaded through a long work
            // turn. Every other provider's ears and voice return at once.
            if let Some(stt) = speech_services.as_ref().and_then(|s| s.stt.clone()) {
                let cancel = cancel.clone();
                tokio::spawn(async move { stt.stay_ready(cancel).await });
            }
            if let Some(tts) = speech_services.as_ref().map(|s| s.tts.clone()) {
                let cancel = cancel.clone();
                tokio::spawn(async move { tts.stay_ready(cancel).await });
            }
            if let Some((persona, thread)) = prepare {
                tokio::spawn(self.clone().prepare_thread(
                    id.into(),
                    persona,
                    thread,
                    cancel.clone(),
                ));
            }
            if let Some(tts) = speech_services
                .map(|services| services.tts)
                .filter(|tts| tts.id().provider_id == super::speech::ollama::PROVIDER_ID)
            {
                let cancel = cancel.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        () = cancel.cancelled() => {}
                        _ = tokio::time::timeout(std::time::Duration::from_secs(15), tts.speak("ok")) => {}
                    }
                });
            }
        }
        self.thinking_again(id, cancel.clone());
        let this = self.clone();
        let call_id = id.to_string();
        let context = Context::new(self.log.clone(), room, self.clone(), cancel).on_call(&call_id);
        // What the person says on this call carries the app they called from.
        let client = crate::call_room::prompt_client();
        tokio::spawn(async move {
            let run = this.run(call_id, context, rx);
            match client {
                Some(client) => {
                    crate::call_room::PROMPT_CLIENT.scope(client, run).await;
                }
                None => run.await,
            }
        });
        let answer = started(&calls, id, target, input_mode, stream_audio);
        drop(calls);
        for closing in replaced {
            closing.end();
        }
        Ok(answer)
    }

    /// Starts the teammate's agent for the call's thread while the person is
    /// still finding their first sentence, so their first turn does not wait
    /// for a process to start and a session to open (`CallRoom::prepare_call`).
    /// How long it took is kept for the first turn's timing line.
    async fn prepare_thread(
        self: Arc<Self>,
        id: String,
        persona: String,
        thread: hotline_contract::ThreadId,
        cancel: CancellationToken,
    ) {
        let Some(room) = self.live_room() else { return };
        let placed = Instant::now();
        eprintln!("[voice] call {id}: preparing the teammate's session");
        let prepared = tokio::select! {
            () = cancel.cancelled() => {
                eprintln!("[voice] call {id}: ended before the teammate's session was ready");
                return;
            }
            prepared = room.prepare_call(&persona, &thread) => prepared,
        };
        match prepared {
            Ok(()) => {
                let ready = placed.elapsed();
                eprintln!(
                    "[voice] call {id}: the teammate's session is ready after {}ms",
                    ready.as_millis()
                );
                let _ = self.change(&id, |call| {
                    if let Some(first) = &mut call.session_ready {
                        *first = Some(ready);
                    }
                    Ok(())
                });
            }
            Err(why) => {
                eprintln!("[voice] call {id}: the teammate's session was not prepared: {why}");
            }
        }
    }

    /// While the call thinks, it says so again every [`THINKING_AGAIN`], so a
    /// teammate working for minutes is not taken for a desk that went quiet.
    pub(super) fn thinking_again(self: &Arc<Self>, id: &str, cancel: CancellationToken) {
        let this = Arc::downgrade(self);
        let id = id.to_string();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(THINKING_AGAIN);
            every.tick().await;
            loop {
                tokio::select! {
                    () = cancel.cancelled() => return,
                    _ = every.tick() => {}
                }
                let Some(this) = this.upgrade() else { return };
                let _ = this.change(&id, |call| {
                    if call.state == VoiceState::Thinking {
                        let _ = call.events.send(call.snapshot());
                    }
                    Ok(())
                });
            }
        });
    }

    /// Transport loss has a grace period; losing the pairing does not.
    pub fn bind_connection(
        self: &Arc<Self>,
        id: String,
        owner: &str,
        seat: CallSeat,
        disconnected: CancellationToken,
        revoked: CancellationToken,
    ) -> Result<(), String> {
        let generation = CancellationToken::new();
        let Some((cancel, resumed)) = self.change(&id, |call| {
            if let Some(connection) = &call.connection {
                if connection.owner != owner {
                    return Err("Only the device that started this call can resume it.".into());
                }
                if matches!(call.hold, Hold::Dropped { deadline, .. } if tokio::time::Instant::now() >= deadline)
                {
                    call.state(VoiceState::Ended, Some(VoiceEndReason::Client));
                    return Ok(None);
                }
                // A second subscription observes an active call; it does not
                // transfer its lifetime to another window's socket.
                if !connection.disconnected.is_cancelled() {
                    return Ok(None);
                }
                connection.replaced.cancel();
            }
            let resumed = call.dropped()
                || call
                    .connection
                    .as_ref()
                    .is_some_and(|c| c.disconnected.is_cancelled());
            call.reattach();
            let held = call.hold != Hold::Off;
            call.connection = Some(Connection {
                owner: owner.into(),
                seat,
                replaced: generation.clone(),
                disconnected: disconnected.clone(),
            });
            if resumed && !held {
                call.state(call.resting(), None);
            }
            Ok(Some((call.cancel.clone(), resumed && !held)))
        })?
        else {
            return Ok(());
        };
        if resumed {
            let _ = self.change(&id, |call| {
                let notice = super::Delivery {
                    persona: call.target.clone().unwrap_or_default(),
                    name: String::new(),
                    event: String::new(),
                    text: "We're back on the same call.".into(),
                };
                let _ = call
                    .work
                    .try_send(super::Work::Notice(notice, call.deliveries.child_token()));
                Ok(())
            });
        }
        let this = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::select! {
                biased;
                () = revoked.cancelled() => {
                    if let Some(this) = this.upgrade() { let _ = this.end(&id); }
                    return;
                }
                () = generation.cancelled() => return,
                () = cancel.cancelled() => return,
                () = disconnected.cancelled() => {},
            }
            if let Some(this) = this.upgrade() {
                let _ = this.change(&id, |call| {
                    // Rebinding can race with this task waking from the old socket.
                    if generation.is_cancelled() {
                        return Ok(());
                    }
                    call.input = None;
                    call.speech.cancel();
                    call.deliveries.cancel();
                    call.deliveries = CancellationToken::new();
                    call.cut_speech(Stop::CutIn, Playback::Unreported);

                    call.stop_streams(true);
                    call.drop_transport(
                        tokio::time::Instant::now() + std::time::Duration::from_secs(20),
                    );
                    Ok(())
                });
            }
            tokio::select! {
                biased;
                () = generation.cancelled() => {},
                () = cancel.cancelled() => {},
                () = revoked.cancelled() => {
                    if let Some(this) = this.upgrade() { let _ = this.end(&id); }
                }
                () = tokio::time::sleep(std::time::Duration::from_secs(20)) => {
                    if let Some(this) = this.upgrade() {
                        let _ = this.change(&id, |call| {
                            if !generation.is_cancelled() {
                                call.state(VoiceState::Ended, Some(VoiceEndReason::Client));
                            }
                            Ok(())
                        });
                    }
                }
            }
        });
        Ok(())
    }

    /// The seat on the call `id`'s connection, or none for a call that has
    /// ended or that nobody has connected to.
    pub fn seat(&self, id: &str) -> Option<CallSeat> {
        self.change(id, |call| {
            Ok(call.connection.as_ref().map(|on| on.seat.clone()))
        })
        .ok()
        .flatten()
    }

    pub fn subscribe(
        &self,
        id: &str,
    ) -> Result<(VoiceEvent, broadcast::Receiver<VoiceEvent>), String> {
        let calls = lock(&self.calls);
        let call = calls
            .iter()
            .find(|call| call.id == id)
            .ok_or("That voice call is no longer available.")?;
        Ok((call.snapshot(), call.events.subscribe()))
    }

    pub(super) fn change<T>(
        &self,
        id: &str,
        change: impl FnOnce(&mut Call) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut calls = lock(&self.calls);
        let call = calls
            .iter_mut()
            .find(|call| call.id == id)
            .ok_or("That voice call is no longer available.")?;
        if call.state == VoiceState::Ended {
            return Err("That voice call has ended.".into());
        }
        change(call)
    }

    pub fn end(&self, id: &str) -> Result<(), String> {
        // Ending the same call twice is harmless.
        if lock(&self.calls)
            .iter()
            .any(|c| c.id == id && c.state == VoiceState::Ended)
        {
            return Ok(());
        }
        self.finish(id, VoiceEndReason::Client)
    }
    pub(super) fn finish(&self, id: &str, reason: VoiceEndReason) -> Result<(), String> {
        self.change(id, |call| {
            call.state(VoiceState::Ended, Some(reason));
            Ok(())
        })
    }

    /// The call is held or let go. A hold stops what the call is saying,
    /// and when the client says where its playback stood, the next turn is
    /// told what was heard as after a cut-in.
    pub fn hold(&self, id: &str, hold: bool, played: Option<VoicePlayed>) -> Result<(), String> {
        self.change(id, |call| {
            call.activity = Instant::now();
            if hold {
                call.cards.active = None;
                call.input = None;
                call.speech.cancel();
                call.deliveries.cancel();
                call.deliveries = CancellationToken::new();
                if let Some(played) = played.filter(|_| call.front.is_none()) {
                    call.cut_speech(Stop::Hold, Playback::Clip(played));
                }
                call.stop_streams(true);
            }
            call.hold_by_person(hold);
            Ok(())
        })
    }

    /// The person hung up. When the client says where its playback stood,
    /// what it never played is noted on the call's thread before the call
    /// ends, so its closing note does not take it for said.
    pub fn hang_up(&self, id: &str, played: Option<VoicePlayed>) -> Result<(), String> {
        if let Some(played) = played {
            let _ = self.change(id, |call| {
                if call.front.is_none() {
                    call.cut_speech(Stop::HungUp, Playback::Clip(played));
                }
                Ok(())
            });
        }
        self.end(id)
    }

    /// Stops what the call is saying and gives the person the floor. A
    /// teammate's work goes on, but further speech from its old turn is
    /// muted. The person's next turn receives the playback context.
    /// `played` is where the client's playback stood; without it, where
    /// the line stopped is unknown.
    pub fn interrupt(&self, id: &str, played: Option<VoicePlayed>) -> Result<(), String> {
        self.change(id, |call| {
            call.activity = Instant::now();
            call.input = None;
            call.speech.cancel();
            call.deliveries.cancel();
            call.deliveries = CancellationToken::new();
            call.cut_speech(
                Stop::CutIn,
                played.map_or(Playback::Unreported, Playback::Clip),
            );

            call.interrupted_through = call.seq;
            call.stop_streams(true);
            call.answering = None;
            call.caller_speaking = false;
            if call.state != VoiceState::Held {
                call.state(call.resting(), None);
            }
            Ok(())
        })
    }
}

/// What the client is told of the call `id` it started, which is in `calls`.
fn started(
    calls: &VecDeque<Call>,
    id: &str,
    target: Option<String>,
    input_mode: VoiceInputMode,
    stream_audio: bool,
) -> VoiceCall {
    let call = calls
        .iter()
        .find(|call| call.id == id)
        .expect("a started call is in the list");
    let mut input = if input_mode == VoiceInputMode::Text {
        vec!["text/plain".into()]
    } else {
        vec!["audio/wav".into(), "audio/mp4".into()]
    };
    if stream_audio
        && call
            .speech_services
            .stt
            .as_ref()
            .is_some_and(|s| s.supports_live_input())
    {
        input.push("audio/pcm".into());
    }
    VoiceCall {
        call_id: id.into(),
        front: call.front.as_ref().map(Front::description),
        persona_id: target,
        input_mode,
        input,
        output: call.output.clone(),
        endpoint: call.listener.is_some(),
    }
}
