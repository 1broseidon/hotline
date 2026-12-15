//! How a turn's running commentary stays off the screen.
//!
//! An agent with a tool in hand says what it is about to do, does it, says
//! what it found, does the next thing — and every one of those sentences
//! reached the tape as chat, so a person on a phone watched five bubbles land
//! for one answer. The house style asks for silence during the work, and
//! asking works about as well here as it does for a quiet schedule: a model
//! told not to narrate narrates its restraint.
//!
//! So nothing here asks. Once a turn has called a tool, an agent message is
//! held until the next thing the driver sends. If that is another tool call,
//! the message was narration and is written as a `thought`. Anything that
//! puts something in front of a person — the end of the turn, a permission
//! card, a notice, a chapter boundary, another message — makes it the report,
//! written as chat. The agent is never told, so it has nothing to announce;
//! and the words are not lost, only demoted, so the transcript still shows
//! the work under thinking.
//!
//! What is never held: the first message of a turn, before any tool has been
//! called. "On it" is the one line the house style asks for — the word that
//! says you were heard — and an answer that needs no tool is a message
//! nothing follows anyway. The same holds for the first message after the
//! person speaks into a turn already at work ([`Voice::heard_person`]): it
//! answers them, and is chat whatever tools the agent used to find the
//! answer and whatever follow it, unless the agent answered with a reaction. By its
//! place alone it is a message between two tool calls, and taken for
//! narration it was written as thinking, so a question asked mid-turn was
//! answered where nobody saw it and the turn could end with no bubble at all.
//!
//! Not every tool call is work. Hotline's own `activity`, `outcome` and
//! `react` keep the conversation's books: the house style asks for
//! `outcome` after the report, so a report followed by one was taken for
//! narration, and a model that then had nothing to add ended its turn with
//! no bubble (Copilot's empty completion after a tool, 2026-12-15). A line
//! held when one of these arrives stays held, to be judged by what comes
//! after it, and none of them counts as the work beginning. A tool that
//! itself puts something in front of the person (a card to answer, a file
//! in the chat) is said to be so: the line before it is what introduces it,
//! and is said first.
//!
//! The rule reads the *kind* of each update and not the words, with one
//! exception: a message with a web address in it is said the moment it is
//! whole. It is most often a sign-in the person has to open before the
//! work can go on, and an agent that sends one and then waits on a tool for
//! the person to finish had its link demoted to thinking for the whole wait
//! (2026-12-14). A link in narration is said too; that is the price of never
//! losing one the person had to act on.
//!
//! And a turn somebody waits on never ends with nothing to read once it has
//! worked. When it finishes having said nothing in the chat since its work
//! began, the last line it demoted is said after all: written again under
//! the same id as a message, which the tape's fold by id puts where the
//! thought was, so it is read once, as the reply, live and after a reload.
//! A turn that said nothing at all after its work leaves one quiet notice.
//! Whether anybody waits is the witness's to say
//! ([`super::runner::Witness::awaited`]): a quiet turn, a reaction's, a run's
//! and a job's firing keep their silence. A quiet turn of work that came
//! back for the person has its own rule for what it ends on, by the same
//! ids, in the main conversation's witness (`session/dm.rs`).

use crate::contract::NoticeLevel;
use crate::driver::{MessageKind, Update};

/// What a turn that somebody waits on, and that worked and then said
/// nothing in the chat, leaves in the conversation when it had no line to
/// say after all.
const NO_REPLY: &str = "Finished without a reply.";

/// Hotline's own tools that keep the conversation's books rather than do
/// the work: what the teammate is on, what the turn left behind, and a
/// reaction on the person's line. The line before one is read by what
/// comes after it.
const BOOKS: [&str; 3] = ["activity", "outcome", "react"];

/// Hotline's own tools that put something in front of the person: a card to
/// answer, or a file or a picture in the chat. `post_to_chat` is not one:
/// the main conversation's own turn is refused it, and from anywhere else it
/// posts to the main conversation, not where the line before it was written.
const SHOWS: [&str; 9] = [
    "ask_question",
    "request_human",
    "request_credential",
    "ask_cookies",
    "set_person_name",
    "propose_inbound",
    "add_teammate",
    "send_file",
    "generate_image",
];

/// The voice of one turn: what it has said, and the one line it is holding.
#[derive(Debug, Default)]
pub struct Voice {
    /// A tool that does the work has been called in this stretch of the
    /// turn (until it parks).
    worked: bool,
    /// A message went out before any tool was called: the acknowledgement.
    spoken: bool,
    /// An agent message waiting to learn whether it was narration.
    held: Option<(String, String)>,
    /// The person spoke into the turn and has had neither words nor a
    /// reaction since: the next message answers them, whatever the agent
    /// looked at before it and whatever follows it.
    owed: bool,
    /// What the turn has put in front of the person since its work began;
    /// `None` until it does any. Kept across a park, since a line said
    /// before the wait was said.
    since_work: Option<SinceWork>,
}

/// What a turn has put in front of the person since its work began.
#[derive(Debug, Default)]
struct SinceWork {
    /// A message said as chat, a card, or a file in the chat.
    answered: bool,
    /// The last line written as thinking, by id: what is said after all if
    /// the turn ends with nothing answered.
    last_thought: Option<(String, String)>,
    /// A notice was written: the conversation already says how it went.
    noticed: bool,
}

impl Voice {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a live agent delta should stream as thinking instead.
    ///
    /// After the acknowledgement, a message may turn out to be narration, and
    /// the window must not type a bubble that then vanishes; it shows thinking
    /// and the report lands whole.
    pub fn mutes_deltas(&self) -> bool {
        !self.owed && (self.worked || self.spoken)
    }

    /// The person spoke into the turn. Their line is answered by the next
    /// message: it is said, whatever tools the agent used to find the answer
    /// and whatever follows it, until the agent has answered in words or
    /// with a reaction. A line held from before stays held, to be read by
    /// what comes next.
    pub fn heard_person(&mut self) {
        self.owed = true;
    }

    /// One update in, the updates to write in its place, in order.
    /// `awaited` says whether somebody waits on the turn's reply; only the
    /// turn's end and a park read it.
    pub fn step(&mut self, update: Update, awaited: bool) -> Vec<Update> {
        match update {
            Update::Message {
                kind: MessageKind::Agent,
                id,
                text,
            } => {
                let mut out = self.release(MessageKind::Agent);
                if self.owed || (!self.worked && !self.spoken) || links(&text) {
                    self.owed = false;
                    self.spoken = true;
                    out.push(self.said(id, text));
                } else {
                    self.held = Some((id, text));
                }
                out
            }
            Update::ToolCall {
                call_id,
                title,
                kind,
            } => {
                let tool =
                    |names: &[&str]| names.iter().any(|name| names_tool(&title, &kind, name));
                // A reaction is an answer to the person's line too.
                if tool(&["react"]) {
                    self.owed = false;
                }
                let mut out = if keeps_books(&title, &kind) {
                    Vec::new()
                } else {
                    self.worked = true;
                    let since_work = self.since_work.get_or_insert_default();
                    if tool(&SHOWS) {
                        since_work.answered = true;
                        self.release(MessageKind::Agent)
                    } else {
                        self.release(MessageKind::Thought)
                    }
                };
                out.push(Update::ToolCall {
                    call_id,
                    title,
                    kind,
                });
                out
            }
            update @ Update::Turn { .. } => self.end(Some(update), awaited),
            // A turn waiting on its jobs has said what it has to say for now:
            // the held line is the report, or the last line it demoted when it
            // has said nothing since its work began, and whatever wakes it — a
            // job's result, the person — starts a new stretch of voice, whose
            // first words are heard as they come.
            update @ Update::Parked => {
                let mut out = self.release(MessageKind::Agent);
                out.extend(self.answer(awaited, false));
                out.push(update);
                let since_work = self.since_work.take();
                *self = Self {
                    since_work,
                    ..Self::new()
                };
                out
            }
            // The agent has not spoken again: a held line keeps waiting. A
            // step's own words or files are part of a call already made.
            update @ (Update::ToolResult { .. }
            | Update::ToolSaid { .. }
            | Update::ToolFiles { .. }
            | Update::Delta { .. }
            | Update::Message {
                kind: MessageKind::Thought,
                ..
            }) => vec![update],
            // A card, a notice or a chapter boundary is about to be seen; what
            // was said before it is said.
            update => {
                let mut out = self.release(MessageKind::Agent);
                if let Some(since_work) = &mut self.since_work {
                    match &update {
                        Update::Permission { .. } | Update::PermissionExpired { .. } => {
                            since_work.answered = true;
                        }
                        Update::Notice { .. } => since_work.noticed = true,
                        _ => {}
                    }
                }
                out.push(update);
                out
            }
        }
    }

    /// The turn ended without saying so — the driver stopped — and a held
    /// line is the last thing it said.
    pub fn finish(&mut self, awaited: bool) -> Vec<Update> {
        self.end(None, awaited)
    }

    /// The turn is over: a held line is said, then, for a turn somebody
    /// waits on, the answer it never gave ([`Voice::answer`]), then the
    /// driver's word for the end. A turn the person stopped, or one that
    /// ended on a failure or a refusal, is said to have ended so already, and
    /// a driver that stopped without a word may have failed without saying
    /// so: only a turn that finished on its own gets a notice.
    fn end(&mut self, turn: Option<Update>, awaited: bool) -> Vec<Update> {
        let mut out = self.release(MessageKind::Agent);
        let finished = match &turn {
            Some(Update::Turn { stop_reason, .. }) => Some(stop_reason == "end_turn"),
            _ => None,
        };
        if finished != Some(false) {
            out.extend(self.answer(awaited, finished == Some(true)));
        }
        out.extend(turn);
        *self = Self::new();
        out
    }

    /// What a turn that worked and has said nothing in the chat since says
    /// after all: its last demoted line, again under its id as a message, so
    /// the fold by id puts it where the thought was and it is read once; or,
    /// at a finish with no such line and no notice already written, one
    /// quiet notice. Nothing for a turn nobody waits on.
    fn answer(&mut self, awaited: bool, notice: bool) -> Option<Update> {
        let since_work = self
            .since_work
            .as_mut()
            .filter(|since| awaited && !since.answered)?;
        if let Some((id, text)) = since_work.last_thought.take() {
            since_work.answered = true;
            return Some(Update::Message {
                kind: MessageKind::Agent,
                id,
                text,
            });
        }
        (notice && !since_work.noticed).then(|| Update::Notice {
            level: NoticeLevel::Info,
            text: NO_REPLY.to_string(),
        })
    }

    /// A line written as chat.
    fn said(&mut self, id: String, text: String) -> Update {
        if let Some(since_work) = &mut self.since_work {
            since_work.answered = true;
        }
        Update::Message {
            kind: MessageKind::Agent,
            id,
            text,
        }
    }

    fn release(&mut self, kind: MessageKind) -> Vec<Update> {
        let Some((id, text)) = self.held.take() else {
            return Vec::new();
        };
        match kind {
            MessageKind::Agent => vec![self.said(id, text)],
            MessageKind::Thought => {
                if let Some(since_work) = &mut self.since_work {
                    since_work.last_thought = Some((id.clone(), text.clone()));
                }
                vec![Update::Message { kind, id, text }]
            }
        }
    }
}

/// Whether a tool call only keeps the conversation's books ([`BOOKS`]):
/// the work has not moved on, so the line before it is still read by what
/// comes after it.
pub(super) fn keeps_books(title: &str, kind: &str) -> bool {
    BOOKS.iter().any(|name| names_tool(title, kind, name))
}

/// Whether a tool call is Hotline's `name`: Hotline Agent names it by its
/// kind, an ACP agent by its MCP name (`mcp__hotline__outcome`), which the
/// ACP driver keeps as the call's kind and Claude Code also writes as its
/// title. A title is the agent's to write, so only a whole name in it counts,
/// never its first word: a command that starts with `activity` is not one.
fn names_tool(title: &str, kind: &str, name: &str) -> bool {
    let by_server = |said: &str| {
        said.strip_suffix(name)
            .is_some_and(|server| server.ends_with("__"))
    };
    kind == name || title == name || by_server(kind) || by_server(title)
}

/// Whether a message carries a web address the person might have to open.
fn links(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    ["http://", "https://"].iter().any(|scheme| {
        text.split(scheme)
            .skip(1)
            .any(|rest| rest.starts_with(|c: char| c.is_alphanumeric()))
    })
}

#[cfg(test)]
mod tests;
