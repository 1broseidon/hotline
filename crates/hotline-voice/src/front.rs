//! A live call is a layer on the teammate's main conversation. The front
//! talks; work goes to the main conversation, where it keeps running after
//! the call ends and reports in the chat.
//!
//! This is the one place the front's tools are defined and read, for every
//! live model and for the local front: their names, descriptions, the route
//! each call takes ([`route`]) and what the front is told back. An adapter
//! (`realtime/socket.rs`, `realtime/live.rs`) only carries the neutral list
//! and the calls to and from its wire; a model with no tools of its own
//! reaches the same routes through [`delegated`].

use super::Calls;
use super::call_room::Told;
use super::front_tools::FrontTools;
use hotline_contract::{VoiceEvent, VoiceState};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::broadcast;

/// The front's work tool: words for the teammate's main conversation, or a
/// stop of its turn. Slice B splits it into `tell_teammate` and `stop`.
pub const WORK_ON_IT: &str = "work_on_it";
pub const REMAIN_SILENT: &str = "remain_silent";

/// One function the front may call. `parameters` is its JSON Schema.
pub struct Tool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// The front's whole reach.
pub fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: WORK_ON_IT.into(),
            description: "I write, change or run what was asked. The words go into my main conversation with the person, in the chat, as said on this call; I do the work there, it keeps running if the call ends, and its reply is said here while we talk. Further instructions join that work; stop stops it. Use the whole call as context when asked to write that down.".into(),
            parameters: json!({
                "type": "object",
                "properties": {"words": {"type": "string", "description": "The task or change, in the person’s words, naming what “that” or “it” refers to from the chat."}, "action": {"type": "string", "enum": ["work", "stop"]}},
                "required": ["words"], "additionalProperties": false,
            }),
        },
        Tool {
            name: REMAIN_SILENT.into(),
            description: "Say nothing this time: the person is not talking to you, or there is nothing to add.".into(),
            parameters: json!({"type": "object", "properties": {}}),
        },
    ]
}

use super::realtime::SAY_THIS;

/// What one tool call asks for, whatever the model behind the front. Every
/// tool call is read here and nowhere else. Slice B renames [`Route::Tell`]
/// to `tell_teammate` and [`Route::Stop`] to `stop`, and adds a helper's
/// start and a check on running work beside them.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Route {
    /// The person's words, for the teammate's main conversation.
    Tell(String),
    /// Stop the main conversation's turn. The person's words are kept only
    /// for the echo check.
    Stop(String),
    /// Say nothing this time.
    Silent,
    /// No such tool.
    Unknown(String),
}

/// The route a tool call takes, or why its arguments are refused.
pub(crate) fn route(name: &str, arguments: &str) -> Result<Route, String> {
    match name {
        REMAIN_SILENT => Ok(Route::Silent),
        WORK_ON_IT => {
            let arguments: Value =
                serde_json::from_str(arguments).map_err(|_| "work_on_it needs a JSON object.")?;
            let words = arguments["words"]
                .as_str()
                .ok_or("work_on_it needs the person's words.")?
                .to_string();
            match arguments.get("action").and_then(Value::as_str) {
                None | Some("work") => Ok(Route::Tell(words)),
                Some("stop") => Ok(Route::Stop(words)),
                Some(_) => Err("work_on_it action must be work or stop.".into()),
            }
        }
        other => Ok(Route::Unknown(other.into())),
    }
}

/// How a model with no tools of its own is told to reach the front's work
/// route, appended to its instructions by the core ([`crate::realtime::Realtime::delegates`]).
pub(crate) fn delegation_rules() -> String {
    format!(
        "Use the protocol's client delegation to invoke {WORK_ON_IT}. \
         This is your own action: never describe sending or handing work to someone else. \
         It starts immediately in your main conversation with the person; keep listening while your work runs. \
         The main conversation in your instructions is what the person is talking about: use it to understand \
         \"that\", \"it\", \"the last one\", \"redo\" or \"continue\" without asking and without a lookup, and name the thing you resolved \
         in the words you hand over, such as \"redo the deck you just delivered\". A lookup is for checking current state or facts \
         before you assert them, never for working out what the person is referring to; for one, use this same action. \
         Briefly name the lookup while it runs. Its result comes back for you to say. Put a JSON object in the delegation text: \
         {{\"words\":\"the task or correction in the person's words\",\"action\":\"work\"}}. \
         To drop running work use action \"stop\" with the person's words. \
         Send only this object, without a code fence."
    )
}

/// A delegation's text as the tool call it stands for: the JSON object the
/// rules ask for, or, when the model sent prose, the prose as the words.
pub(crate) fn delegated(text: &str) -> (String, String) {
    let arguments = serde_json::from_str::<Value>(text)
        .ok()
        .filter(|value| value["words"].is_string())
        .unwrap_or_else(|| json!({ "words": text }));
    (WORK_ON_IT.into(), arguments.to_string())
}

/// What the front is told once its words reached the main conversation.
fn told(speaks: Speaks, told: &Told) -> (String, bool) {
    match told {
        Told::Started => (accepted(speaks).into(), false),
        Told::Busy { with } => (
            format!(
                "Work accepted, not started: my main conversation is busy with {with:?}. These words joined that work or wait right behind it. Tell the caller so in a few words. Do not resubmit it."
            ),
            true,
        ),
    }
}

/// How many recent spoken results are checked for accidental echoes.
const NOTES_KEPT: usize = 8;
/// The shortest text an echo is looked for in.
const ECHO_CHARS: usize = 16;

/// The call's own lines that the front said, as against the teammate's.
pub const FRONT_LINE_PREFIX: &str = "front-";

/// Who the front speaks as, which words its fixed lines: on a direct call it
/// is the teammate, in the first person; on a desk call it speaks for the
/// desk and the teammates behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speaks {
    AsTeammate,
    ForDesk,
}

/// Admission is not completion. The front already acknowledged the request.
fn accepted(speaks: Speaks) -> &'static str {
    match speaks {
        Speaks::AsTeammate => {
            "Work accepted in my main conversation with the person, where it keeps running if the call ends. Nothing is done yet: say nothing of the result until you are given it, and do not acknowledge it again."
        }
        Speaks::ForDesk => {
            "Work accepted. Nothing is done yet: say nothing of the result until you are given it, and do not acknowledge it again."
        }
    }
}

/// What a tool call did about work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Handoff {
    /// Not a hand-off.
    None,
    /// The call accepted the work, queued it, or stopped it as asked.
    Took,
    /// Held back until the person finishes their dictation.
    NotYet,
    /// Refused: nothing was handed over.
    Failed,
}

pub struct Front {
    calls: Arc<Calls>,
    call_id: String,
    speaks: Speaks,
    events: broadcast::Receiver<VoiceEvent>,
    /// The last thing sent, by sequence number, which must rise.
    seq: u32,
    /// How much of each said line has been given out already; a line is sent
    /// again, grown, as its reply streams.
    said: HashMap<String, usize>,
    /// The latest lines given to the front to say, newest last. A front that
    /// relays one back would have the teammate answer its own reply, and the
    /// front say that, round and round.
    notes: std::collections::VecDeque<String>,
    /// The teammate's desk-side tools, on a direct call.
    desk_tools: Option<Arc<FrontTools>>,
    dictation_open: bool,
    /// The person's turn this work is for, when the call numbers its turns
    /// itself (the local front on Turn by turn), rather than the front.
    turn: Option<u32>,
}

impl Front {
    /// The front of a live call to a teammate that takes finalized text.
    pub fn open(calls: &Arc<Calls>, call_id: &str, speaks: Speaks) -> Result<Self, String> {
        let (_, events) = calls.subscribe(call_id)?;
        Ok(Self {
            calls: calls.clone(),
            call_id: call_id.into(),
            speaks,
            events,
            seq: 0,
            said: HashMap::new(),
            notes: std::collections::VecDeque::new(),
            desk_tools: None,
            dictation_open: false,
            turn: None,
        })
    }

    pub fn with_desk_tools(mut self, tools: Option<Arc<FrontTools>>) -> Self {
        self.desk_tools = tools;
        self
    }

    /// The desk-side tools a call to a teammate holds, which run beside the
    /// call rather than through [`Front::tool_call`].
    pub fn desk_tools(&self) -> Option<Arc<FrontTools>> {
        self.desk_tools.clone()
    }

    /// Provider turn boundaries are not sentence boundaries. Only caller words
    /// can close an unfinished dictation, never the front's invented completion.
    pub(crate) fn heard(&mut self, text: &str) {
        self.dictation_open = unfinished_dictation(text, self.dictation_open);
    }

    /// Work from now on is for the person's turn `seq`, as the call numbered
    /// it: a front with no turns of its own does not number work past them.
    pub(crate) fn at_turn(&mut self, seq: u32) {
        self.turn = Some(seq);
    }

    /// Answers one tool call with the output the front is given back, and
    /// whether it should speak after it. A failure is an output too, worded so
    /// the front does not take the words for sent, and is spoken to. A send
    /// is not: the front acknowledged it as it made it, and a second word
    /// would only say it again.
    pub async fn tool_call(&mut self, name: &str, arguments: &str) -> (String, bool) {
        let (output, reply, _) = self.answer_tool(name, arguments).await;
        (output, reply)
    }

    /// [`Self::tool_call`], and what became of a hand-off: only work the
    /// call accepted, queued or stopped counts as handed over.
    pub(crate) async fn answer_tool(
        &mut self,
        name: &str,
        arguments: &str,
    ) -> (String, bool, Handoff) {
        let tool_id = uuid::Uuid::new_v4().to_string();
        self.calls
            .record_tool(&self.call_id, &tool_id, name, arguments, None);
        let (output, reply, handoff) = match route(name, arguments) {
            Ok(Route::Silent) => (String::new(), false, Handoff::None),
            Ok(Route::Unknown(other)) => (
                format!("There is no tool called {other}."),
                true,
                Handoff::None,
            ),
            Ok(Route::Tell(words) | Route::Stop(words)) if self.echoes_a_note(&words) => (
                "Work could not start: those are words you were given to say, not the person's. Say nothing more about them.".into(),
                true,
                Handoff::Failed,
            ),
            Ok(Route::Tell(_)) if self.dictation_open => (
                "Work has not started: the caller's dictation is unfinished. Remain silent and wait for them to finish; then call work_on_it with the complete request. Do not invent the missing words.".into(),
                false,
                Handoff::NotYet,
            ),
            Ok(Route::Tell(words)) => match self.tell(&words).await {
                Ok(told) => {
                    let (output, reply) = self::told(self.speaks, &told);
                    (output, reply, Handoff::Took)
                }
                Err(error) => (
                    format!("Work could not start: {error}"),
                    true,
                    Handoff::Failed,
                ),
            },
            Ok(Route::Stop(_)) => {
                self.dictation_open = false;
                match self.calls.stop_work(&self.call_id).await {
                    Ok(stopped) => (stopped, true, Handoff::Took),
                    Err(error) => (
                        format!("Work could not start: {error}"),
                        true,
                        Handoff::Failed,
                    ),
                }
            }
            Err(error) => (
                format!("Work could not start: {error}"),
                true,
                Handoff::Failed,
            ),
        };
        self.calls
            .record_tool(&self.call_id, &tool_id, name, arguments, Some(&output));
        (output, reply, handoff)
    }

    /// The person's words into the teammate's main conversation.
    async fn tell(&mut self, words: &str) -> Result<Told, String> {
        let capability = self.desk_tools.as_ref().map(|tools| tools.capability());
        let seq = self.turn.unwrap_or(self.seq + 1);
        let told = self
            .calls
            .work_on_it(&self.call_id, seq, words, capability)
            .await?;
        self.seq = seq;
        Ok(told)
    }

    /// The next thing to tell the person, or `None` once the call has ended.
    pub async fn next_note(&mut self) -> Option<String> {
        loop {
            let event = match self.events.recv().await {
                Ok(event) => event,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            };
            match event {
                VoiceEvent::Said { id, .. } if id.starts_with(FRONT_LINE_PREFIX) => {}
                VoiceEvent::Said { id, text } => {
                    let given = self.said.entry(id).or_insert(0);
                    let fresh = text.get(*given..).unwrap_or_default().trim();
                    if !fresh.is_empty() {
                        let note = fresh.to_string();
                        *given = text.len();
                        return self.told(note);
                    }
                }
                VoiceEvent::State {
                    state: VoiceState::Ended,
                    ..
                } => return None,
                _ => {}
            }
        }
    }

    fn echoes_a_note(&self, words: &str) -> bool {
        let words = words.trim();
        // Short pieces are left alone: the person may well say "yes" or
        // "the tests" that a line also held.
        let long = |text: &str| text.chars().count() >= ECHO_CHARS;
        words.contains(SAY_THIS.trim())
            || self.notes.iter().any(|note| {
                (long(note) && words.contains(note.as_str()))
                    || (long(words) && note.contains(words))
            })
    }

    /// Keeps a note for the echo check, then hands it out.
    fn told(&mut self, note: String) -> Option<String> {
        if self.notes.len() == NOTES_KEPT {
            self.notes.pop_front();
        }
        self.notes.push_back(note.trim().to_string());
        Some(note)
    }
}

pub(crate) fn stops_work(arguments: &str) -> bool {
    serde_json::from_str::<Value>(arguments).is_ok_and(|arguments| arguments["action"] == "stop")
}

fn unfinished_dictation(text: &str, already_open: bool) -> bool {
    let words: Vec<_> = text
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        return already_open;
    }
    let dictating = already_open
        || words
            .iter()
            .any(|word| matches!(word.as_str(), "draft" | "say" | "write"));
    // "Write that." and "a reply to that" are finished: "that" dangles only
    // where it opens a clause ("saying that…").
    if let [.., before, last] = words.as_slice()
        && last == "that"
    {
        return dictating
            && matches!(
                before.as_str(),
                "saying" | "says" | "said" | "telling" | "explaining" | "noting" | "so"
            );
    }
    // Punctuation from STT is not evidence of completion. These dangling
    // words need their object or clause even when STT adds a full stop.
    dictating
        && words.last().is_some_and(|word| {
            matches!(
                word.as_str(),
                "draft"
                    | "say"
                    | "write"
                    | "saying"
                    | "that"
                    | "the"
                    | "a"
                    | "an"
                    | "to"
                    | "for"
                    | "with"
                    | "about"
                    | "and"
                    | "or"
                    | "but"
                    | "because"
                    | "if"
                    | "when"
                    | "which"
                    | "whose"
                    | "should"
                    | "could"
                    | "would"
                    | "will"
                    | "is"
                    | "are"
                    | "was"
                    | "be"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfinished_dictation_uses_caller_words_not_stt_punctuation() {
        for text in [
            "Draft a message saying that.",
            "Please write",
            "Say that the",
            "Write a note about",
        ] {
            assert!(unfinished_dictation(text, false), "{text}");
        }
        assert!(unfinished_dictation("the fog horn should", true));
        for text in [
            "Draft a harbour note.",
            "Write that down.",
            "Okay, write that.",
            "Say that.",
            "Draft a reply to that.",
            "Say hello.",
            "What is that?",
        ] {
            assert!(!unfinished_dictation(text, false), "{text}");
        }
        assert!(!unfinished_dictation(
            "the fog horn should be tested on Friday.",
            true
        ));
        assert!(!unfinished_dictation("Never mind, drop it.", true));
    }

    /// Every tool call is read in one place, whatever model made it: a
    /// delegation's text routes exactly as the same tool call would.
    #[test]
    fn tool_calls_and_delegations_take_the_same_routes() {
        assert_eq!(
            route(WORK_ON_IT, r#"{"words":"fix it"}"#),
            Ok(Route::Tell("fix it".into()))
        );
        assert_eq!(
            route(WORK_ON_IT, r#"{"words":"drop it","action":"stop"}"#),
            Ok(Route::Stop("drop it".into()))
        );
        assert_eq!(route(REMAIN_SILENT, "{}"), Ok(Route::Silent));
        assert_eq!(route("send", "{}"), Ok(Route::Unknown("send".into())));
        assert!(route(WORK_ON_IT, "not json").is_err());
        assert!(route(WORK_ON_IT, r#"{"words":"x","action":"undo"}"#).is_err());
        for text in [r#"{"words":"fix it","action":"work"}"#, "fix it"] {
            let (name, arguments) = delegated(text);
            assert_eq!(route(&name, &arguments), Ok(Route::Tell("fix it".into())));
        }
    }

    #[test]
    fn the_front_has_two_tools_and_neither_reaches_the_room() {
        let names: Vec<_> = tools().iter().map(|tool| tool.name.clone()).collect();
        assert_eq!(names, [WORK_ON_IT, REMAIN_SILENT]);
    }

    #[test]
    fn a_direct_call_speaks_its_fixed_lines_as_the_teammate() {
        let direct = accepted(Speaks::AsTeammate);
        assert!(direct.contains("do not acknowledge it again"));
        assert!(direct.contains("Nothing is done yet"));
        assert!(direct.contains("main conversation") && direct.contains("keeps running"));
        let (busy, reply) = told(
            Speaks::AsTeammate,
            &Told::Busy {
                with: "Survey the harbour.".into(),
            },
        );
        assert!(
            busy.contains("busy with \"Survey the harbour.\"") && reply,
            "{busy}"
        );
        assert!(!direct.contains("Handed to"));
        assert!(accepted(Speaks::ForDesk).contains("Nothing is done yet"));
    }
}
