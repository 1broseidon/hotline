//! A small local model in front of the teammate on a Turn by turn call: the
//! second driver of the [`front`] seam, with an Ollama chat stream where the
//! realtime front has a socket.
//!
//! The person's finalized words go to the local model, not to the teammate's
//! session. It answers conversation itself, looks things up with read-only
//! tools under the teammate's lease, and hands real work over with
//! `work_on_it`, which goes to the teammate with the person's own words.
//! Its reply is cut into units as it streams and each is spoken by the call's
//! voice as it completes ([`Calls::say_reply`]). The teammate's results are
//! said as the teammate wrote them, by the call's usual path, never through
//! the local model. Cards and approvals stay with the core.
//!
//! A call opts in with `voice.localFront` in the room's settings,
//! `{"model": "gemma4:26b-mlx"}`, read when the call starts: a call to a
//! teammate on Turn by turn then has a local front, on the Ollama server
//! connected in Settings, or on `url` when given. Only a server on this
//! machine is used. Without the setting, or when the front cannot be made
//! ready, the call goes on exactly as before.
//!
//! A turn is drafted outside the committed message list and appended only
//! once it is over ([`context`]), and its tool calls run only after the
//! model's stream has ended, so a turn started early can be thrown away
//! without trace.

mod context;
#[cfg(test)]
mod deck;
pub(crate) mod ollama;
mod units;

use super::front::{self, REMAIN_SILENT, Speaks};
use super::front_prompt::{local_instructions, scrub};
use super::front_tools::FrontTools;
use super::realtime::WORK_ON_IT;
use super::record::Speaker;
use super::{Calls, Reply, lock};
use context::Committed;
use hotline_contract::VoiceEvent;
use ollama::Step;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{OnceCell, mpsc};
use tokio_util::sync::CancellationToken;
use units::Units;

/// The most model replies one turn may take: a word and a tool, then what
/// the tool found, then one more if that asked for another.
const ROUNDS: usize = 3;

/// Said to a model that handed work over without a word first, so the
/// person is not left in silence until the result.
const SAY_A_LINE: &str = "You have said nothing yet: say one short line, in your own words, about what you are doing now. Do not say it is done.";

/// The read-only lookups a local front may hold, each with the short
/// description its prompt budget allows. A desk tool not listed here is not
/// offered, whatever the teammate's lease grants: a local front never writes.
const LOOKUPS: [(&str, &str); 4] = [
    (
        "search_thread",
        "Search your past work and conversations with the person: results, test and build state, decisions.",
    ),
    (
        "list_chapters",
        "Your recent work with the person, newest first: what is done and what is open.",
    ),
    (
        "list_schedules",
        "The person's scheduled reminders and jobs.",
    ),
    (
        "list_teammates",
        "Your teammates and what each is working on.",
    ),
];

/// Where the local front's model is, as the call was started with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Config {
    pub(crate) server: String,
    pub(crate) model: String,
}

/// One call's local front. Made when the call starts, and made ready (its
/// tools opened, its prompt written and read once by the model) on a task of
/// its own, which the first turn waits for.
pub(crate) struct LocalFront {
    config: Config,
    http: reqwest::Client,
    ready: OnceCell<Option<Arc<Ready>>>,
}

struct Ready {
    bridge: tokio::sync::Mutex<front::Front>,
    tools: Arc<FrontTools>,
    context: Mutex<Committed>,
    /// Lines said on the call by anything but this front, as they arrived,
    /// latest text per line: the teammate's results, the call's own notices.
    others: Arc<Mutex<Vec<(String, String)>>>,
    /// The lines this front said, which the others leave out.
    own: Mutex<HashSet<String>>,
}

impl LocalFront {
    pub(crate) fn new(config: Config) -> Arc<Self> {
        Arc::new(Self {
            config,
            http: ollama::client(),
            ready: OnceCell::new(),
        })
    }

    /// Makes the front ready while the person finds their first words.
    pub(crate) async fn warm(&self, calls: &Arc<Calls>, id: &str) {
        self.ready(calls, id).await;
    }

    /// Ready for turns, or `None` when it cannot be, said once in the log:
    /// the call then goes on as it would with no local front.
    async fn ready(&self, calls: &Arc<Calls>, id: &str) -> Option<Arc<Ready>> {
        self.ready
            .get_or_init(|| async {
                let started = Instant::now();
                match self.prepare(calls, id).await {
                    Ok(ready) => {
                        eprintln!(
                            "[voice] call {id}: local front ready model={} warm={}ms",
                            self.config.model,
                            started.elapsed().as_millis()
                        );
                        Some(Arc::new(ready))
                    }
                    Err(error) => {
                        eprintln!(
                            "[voice] call {id}: no local front, the teammate answers as before: {error}"
                        );
                        None
                    }
                }
            })
            .await
            .clone()
    }

    async fn prepare(&self, calls: &Arc<Calls>, id: &str) -> Result<Ready, String> {
        let (target, thread, cancel) = calls.change(id, |call| {
            Ok((
                call.target.clone(),
                call.thread.clone(),
                call.cancel.clone(),
            ))
        })?;
        let persona = target
            .and_then(|target| {
                hotline_room::room::roster(&calls.log)
                    .into_iter()
                    .find(|persona| persona.id == target)
            })
            .ok_or("the call is to no teammate")?;
        let thread = thread.ok_or("the call has no thread")?;
        let room = calls.live_room().ok_or("the desk has closed")?;
        let reach = room.front_reach(&persona, &thread)?;
        let tools = Arc::new(FrontTools::open(
            calls.room.clone(),
            &thread,
            &persona.id,
            reach,
        ));
        let bridge =
            front::Front::open(calls, id, Speaks::AsTeammate)?.with_desk_tools(Some(tools.clone()));
        let settings = hotline_room::room::settings(&calls.log);
        let person = settings.get("personName").and_then(Value::as_str);
        let system = local_instructions(&persona.name, &persona.goal, person);
        let context = Committed::new(&self.config.model, system, schema(&tools));
        ollama::once(&self.http, &self.config.server, &context.warm_request()).await?;
        let (_, mut events) = calls.subscribe(id)?;
        let others = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let heard = others.clone();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(VoiceEvent::Said { id, text }) => {
                        let mut heard = lock(&heard);
                        match heard.iter_mut().find(|(line, _)| *line == id) {
                            Some((_, said)) => *said = text,
                            None => heard.push((id, text)),
                        }
                    }
                    Ok(VoiceEvent::State {
                        state: hotline_contract::VoiceState::Ended,
                        ..
                    })
                    | Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    _ => {}
                }
            }
        });
        let (http, server, model) = (
            self.http.clone(),
            self.config.server.clone(),
            self.config.model.clone(),
        );
        tokio::spawn(async move {
            cancel.cancelled().await;
            ollama::unpin(&http, &server, &model).await;
        });
        Ok(Ready {
            bridge: tokio::sync::Mutex::new(bridge),
            tools,
            context: Mutex::new(context),
            others,
            own: Mutex::new(HashSet::new()),
        })
    }
}

/// The local front's tools in Ollama's shape: its own two, then the lookups
/// the call holds, with short descriptions and only the arguments it needs.
fn schema(tools: &FrontTools) -> Value {
    schema_for(|name| tools.has(name))
}

fn schema_for(has: impl Fn(&str) -> bool) -> Value {
    let mut listed = vec![
        function(
            WORK_ON_IT,
            "Do real work: anything that writes, changes, fixes, runs, drafts, sends or saves. Also corrections to that work, and stop.",
            json!({"type": "object", "properties": {
                "words": {"type": "string", "description": "What to do, in a few words."},
                "action": {"type": "string", "enum": ["work", "stop"]}},
                "required": ["words"]}),
        ),
        function(
            REMAIN_SILENT,
            "Say nothing this time.",
            json!({"type": "object", "properties": {}}),
        ),
    ];
    for (name, description) in LOOKUPS.into_iter().filter(|(name, _)| has(name)) {
        let parameters = if name == "search_thread" {
            json!({"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]})
        } else {
            json!({"type": "object", "properties": {}})
        };
        listed.push(function(name, description, parameters));
    }
    Value::Array(listed)
}

fn function(name: &str, description: &str, parameters: Value) -> Value {
    json!({"type": "function", "function": {"name": name, "description": description, "parameters": parameters}})
}

/// The local front a call starting now would have, from the room's settings.
pub(crate) fn configured(calls: &Calls) -> Option<Config> {
    let settings = hotline_room::room::settings(&calls.log);
    let pick = settings.get("voice")?.get("localFront")?;
    let model = pick["model"]
        .as_str()
        .map(str::trim)
        .filter(|m| !m.is_empty())?;
    let server = match pick["url"].as_str() {
        Some(url) => url.trim().trim_end_matches('/').to_string(),
        None => calls.room.connected().providers.into_iter().find_map(
            |(provider, auth)| match auth {
                hotline_room::provider_auth::ProviderAuth::Local { base_url }
                    if provider == super::speech::ollama::PROVIDER_ID =>
                {
                    Some(base_url.trim_end_matches('/').to_string())
                }
                _ => None,
            },
        )?,
    };
    if !on_this_machine(&server) {
        eprintln!(
            "[voice] the local front is set but its server is not on this machine; calls go on without it"
        );
        return None;
    }
    Some(Config {
        server,
        model: model.into(),
    })
}

/// A loopback address: what the model is told never leaves the machine.
fn on_this_machine(server: &str) -> bool {
    url::Url::parse(server).is_ok_and(|url| match url.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    })
}

/// A tool name the model wrote as words instead of calling it: the silent
/// one is taken as called, and none is ever spoken.
fn written_tool(text: &str) -> Option<&'static str> {
    let bare = text
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '_')
        .to_lowercase();
    [WORK_ON_IT, REMAIN_SILENT]
        .into_iter()
        .chain(LOOKUPS.iter().map(|(name, _)| *name))
        .find(|name| bare == *name || bare.starts_with(&format!("{name}(")))
}

/// What one model reply wrote, read whole.
#[derive(Default)]
pub(crate) struct Written {
    text: String,
    calls: Vec<Value>,
}

/// When a turn's first token and first unit came, for its timing line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    FirstToken,
    FirstUnit,
}

/// One model reply, its words sent on as units as they complete. Units
/// carrying a tool name or leaked reasoning are never sent.
pub(crate) async fn round(
    http: &reqwest::Client,
    server: &str,
    body: &Value,
    units: &mpsc::Sender<String>,
    started: Instant,
    log: &mut TurnLog,
    mark: &(dyn Fn(Mark) + Sync),
) -> Result<Written, String> {
    log.rounds += 1;
    log.muted = false;
    let (steps, mut read) = mpsc::unbounded_channel();
    let produce = async move {
        let streamed = ollama::stream(http, server, body, &steps).await;
        drop(steps);
        streamed
    };
    let mut written = Written::default();
    let mut cutter = Units::default();
    let consume = async {
        while let Some(step) = read.recv().await {
            match step {
                Step::Text(text) => {
                    if log.first_token.is_none() {
                        log.first_token = Some(started.elapsed().as_millis());
                        mark(Mark::FirstToken);
                    }
                    written.text.push_str(&text);
                    for unit in cutter.push(&text) {
                        unit_out(unit, units, started, log, mark).await;
                    }
                }
                Step::Tool(call) => written.calls.push(call),
            }
        }
    };
    let (streamed, ()) = tokio::join!(produce, consume);
    streamed?;
    if written_tool(&written.text).is_none() {
        for unit in cutter.finish() {
            unit_out(unit, units, started, log, mark).await;
        }
    }
    Ok(written)
}

async fn unit_out(
    unit: String,
    units: &mpsc::Sender<String>,
    started: Instant,
    log: &mut TurnLog,
    mark: &(dyn Fn(Mark) + Sync),
) {
    // Gemma can leak a reasoning line even with thinking off (once in 360
    // gate turns on 26b): nothing from it on is said.
    log.muted |= unit.trim_start().to_lowercase().starts_with("thought:");
    if log.muted || written_tool(&unit).is_some() {
        return;
    }
    if log.first_unit.is_none() {
        log.first_unit = Some(started.elapsed().as_millis());
        mark(Mark::FirstUnit);
    }
    let _ = units.send(unit).await;
}

impl Calls {
    /// Turn `seq` on a call with a local front: the person's words, `text`,
    /// answered by the local model. `None` when the call has no local front
    /// ready, for the caller to hand the words over as before.
    pub(super) async fn local_turn(
        self: &Arc<Self>,
        id: &str,
        seq: u32,
        text: &str,
        interrupted: &CancellationToken,
        ended: &CancellationToken,
    ) -> Option<Result<(), String>> {
        let local = self
            .change(id, |call| Ok(call.local.clone()))
            .ok()
            .flatten()?;
        let ready = local.ready(self, id).await?;
        match self
            .local_reply(&local, &ready, id, seq, text, interrupted, ended)
            .await
        {
            Turn::Done(result) => Some(result),
            Turn::Without(why) => {
                eprintln!(
                    "[voice] call {id}: utterance {seq}: the local front did not answer, so the teammate does: {why}"
                );
                None
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one turn's call, front, words and stops"
    )]
    async fn local_reply(
        self: &Arc<Self>,
        local: &LocalFront,
        ready: &Ready,
        id: &str,
        seq: u32,
        text: &str,
        interrupted: &CancellationToken,
        ended: &CancellationToken,
    ) -> Turn {
        if let Err(error) = self.ready_for(id) {
            return Turn::Done(Err(error));
        }
        {
            let mut bridge = ready.bridge.lock().await;
            bridge.heard(text);
            bridge.at_turn(seq);
        }
        let mut draft = vec![context::user(&self.local_words(ready, id, text))];
        let (units, mut said) = mpsc::channel(8);
        let reply = Mutex::new(Reply::default());
        let started = Instant::now();
        let mut log = TurnLog::default();
        let marks = |mark: Mark| {
            self.mark(id, |timing| match mark {
                Mark::FirstToken => timing.mark_llm_spoken(),
                Mark::FirstUnit => timing.mark_first_unit(),
            });
        };
        let think = async {
            // Owned here, so the voice hears the reply is over however the
            // model's side ends.
            let units = units;
            let mut spoke = false;
            for at in 0..ROUNDS {
                let body = lock(&ready.context).request(&draft);
                if at == 0 {
                    self.mark(id, super::TurnTiming::mark_dispatch);
                }
                let written = tokio::select! {
                    () = interrupted.cancelled() => None,
                    () = ended.cancelled() => None,
                    written = round(&local.http, &local.config.server, &body, &units, started, &mut log, &marks) => Some(written),
                };
                // A first reply that failed with nothing said leaves the
                // words to the teammate, as on a call with no local front.
                if at == 0
                    && log.first_unit.is_none()
                    && let Some(Err(error)) = &written
                {
                    return Thought::Without(error.clone());
                }
                // Otherwise the person's words are on the call before
                // anything is done with them, so work handed over reads
                // them in the call so far.
                if at == 0 {
                    self.front_heard(id, text);
                }
                let mut written = match written {
                    None => break,
                    Some(Err(error)) => return Thought::Failed(error),
                    Some(Ok(written)) => written,
                };
                if written.calls.is_empty()
                    && let Some(name) = written_tool(&written.text)
                {
                    written
                        .calls
                        .push(json!({"function": {"name": name, "arguments": {}}}));
                    written.text.clear();
                }
                spoke |= !written.text.trim().is_empty();
                draft.push(context::assistant(&written.text, &written.calls));
                let mut again = false;
                for call in &written.calls {
                    let name = call["function"]["name"].as_str().unwrap_or_default();
                    let arguments = &call["function"]["arguments"];
                    log.tools.push(name.to_string());
                    let (output, more) = self
                        .local_tool(ready, name, arguments, text, spoke, ended)
                        .await;
                    again |= more;
                    draft.push(context::tool(name, &output));
                }
                if !again || interrupted.is_cancelled() {
                    break;
                }
            }
            Thought::Done
        };
        let speak = self.say_reply(id, &mut said, &reply, interrupted, ended);
        let (thought, spoken) = tokio::join!(think, speak);
        if let Thought::Without(why) = thought {
            return Turn::Without(why);
        }
        // The turn is over, or cut: it joins the committed list whole, and
        // what was heard of a cut reply comes as a note on the next turn.
        let dropped = lock(&ready.context).commit(draft);
        if dropped {
            let body = lock(&ready.context).warm_request();
            let (http, server) = (local.http.clone(), local.config.server.clone());
            tokio::spawn(async move { ollama::once(&http, &server, &body).await });
        }
        let reply = std::mem::take(&mut *lock(&reply));
        if !reply.text.is_empty() {
            lock(&ready.own).insert(reply.line.clone());
            let _ = self.change(id, |call| {
                call.conversation.remember(&reply.text);
                Ok(())
            });
            self.keep_as(id, Speaker::Voice, &reply.line, &reply.text);
        }
        eprintln!(
            "[voice] local front call={id} seq={seq} first_token={} first_unit={} rounds={} tools={} dropped_history={dropped}",
            log.first_token.map_or("-".into(), |ms| format!("{ms}ms")),
            log.first_unit.map_or("-".into(), |ms| format!("{ms}ms")),
            log.rounds,
            if log.tools.is_empty() {
                "-".into()
            } else {
                log.tools.join(",")
            },
        );
        Turn::Done(match thought {
            Thought::Failed(error) => Err(error),
            _ => spoken,
        })
    }

    /// The person's words as the model reads them, after what it should know
    /// first: what was said on the call meanwhile that it did not say (a
    /// result, a notice), and what was heard of its last reply if it was cut.
    fn local_words(&self, ready: &Ready, id: &str, text: &str) -> String {
        let own = lock(&ready.own).clone();
        let others: Vec<String> = std::mem::take(&mut *lock(&ready.others))
            .into_iter()
            .filter(|(line, _)| !own.contains(line))
            .map(|(_, said)| scrub(&said))
            .filter(|said| !said.is_empty())
            .collect();
        let mut notes = Vec::new();
        if !others.is_empty() {
            notes.push(format!(
                "[Said on the call in your voice since your last reply: \"{}\"]",
                others.join(" ")
            ));
        }
        if let Some(cut) = self
            .take_interruption(id)
            .map(|cut| scrub(&cut))
            .filter(|cut| !cut.is_empty())
        {
            notes.push(format!("[{}]", cut.trim_matches(['[', ']'])));
        }
        notes.push(scrub(text));
        notes.join("\n")
    }

    /// Runs one tool the model called, after its reply has ended, and says
    /// what the model is told back and whether it should reply again.
    async fn local_tool(
        &self,
        ready: &Ready,
        name: &str,
        arguments: &Value,
        heard: &str,
        spoke: bool,
        ended: &CancellationToken,
    ) -> (String, bool) {
        match name {
            WORK_ON_IT => {
                // The teammate works from what the person said, never from
                // the small model's account of it; only the action is its.
                let action = match arguments["action"].as_str() {
                    Some("stop") => "stop",
                    _ => "work",
                };
                let handed = json!({"words": heard, "action": action}).to_string();
                let (output, reply) = ready
                    .bridge
                    .lock()
                    .await
                    .tool_call(WORK_ON_IT, &handed)
                    .await;
                if !spoke && action == "work" && output.starts_with("Work accepted") {
                    return (format!("{output} {SAY_A_LINE}"), true);
                }
                (output, reply || !spoke)
            }
            REMAIN_SILENT => {
                let _ = ready
                    .bridge
                    .lock()
                    .await
                    .tool_call(REMAIN_SILENT, "{}")
                    .await;
                (String::new(), false)
            }
            lookup
                if LOOKUPS.iter().any(|(known, _)| *known == lookup) && ready.tools.has(lookup) =>
            {
                let arguments = arguments.to_string();
                let line = ready.tools.begin(lookup, &arguments);
                let found = ready.tools.call(lookup, &arguments, line, ended).await;
                (scrub(&found), true)
            }
            other => (format!("There is no tool called {other}."), true),
        }
    }

    fn mark(&self, id: &str, mark: impl FnOnce(&mut super::TurnTiming)) {
        let _ = self.change(id, |call| {
            if let Some(timing) = &mut call.turn_timing {
                mark(timing);
            }
            Ok(())
        });
    }
}

/// How a turn with a local front went.
enum Turn {
    Done(Result<(), String>),
    /// The local model gave nothing before it failed: the teammate answers.
    Without(String),
}

/// How the local model's side of a turn went.
enum Thought {
    Done,
    Failed(String),
    Without(String),
}

/// One turn's line in the log: times from the words reaching the front,
/// never the words.
#[derive(Default)]
pub(crate) struct TurnLog {
    first_token: Option<u128>,
    first_unit: Option<u128>,
    rounds: usize,
    tools: Vec<String>,
    /// This model reply leaked its reasoning: the rest of it is not said.
    muted: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_server_on_this_machine_is_used() {
        for server in [
            "http://localhost:11434",
            "http://127.0.0.1:11434",
            "http://[::1]:11434",
        ] {
            assert!(on_this_machine(server), "{server}");
        }
        for server in [
            "http://studio.lan:11434",
            "http://10.0.0.2:11434",
            "not a url",
        ] {
            assert!(!on_this_machine(server), "{server}");
        }
    }

    #[test]
    fn a_tool_name_written_as_words_is_never_spoken() {
        assert_eq!(written_tool("remain_silent"), Some(REMAIN_SILENT));
        assert_eq!(written_tool(" `remain_silent` "), Some(REMAIN_SILENT));
        assert_eq!(written_tool("work_on_it(words=\"fix\")"), Some(WORK_ON_IT));
        assert_eq!(written_tool("I'll stay quiet."), None);
        assert_eq!(written_tool("Let me search the thread."), None);
    }
}
