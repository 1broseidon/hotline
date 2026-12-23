//! The model-free part of working on another desk. A teammate gets the
//! seven tools of the desk's own loop (`crate::tools::BUILTIN`), run on the
//! desk it names: the asking side sends the tool's name and its arguments
//! as the model wrote them, and the reached desk runs the same functions
//! its own loop does. A client never chooses its caller. A call runs only
//! on a desk whose "Teammates on other desks can work here" lets it, by the
//! setting or by the person's answer to a card
//! (`remote/link/project/work.rs`).
//!
//! The asking teammate's reach goes with each request, in
//! `params._meta.reach`, to a desk that says it reads it
//! (`linked::DESK_REACH`), and the reached desk applies it: with Whole
//! machine off the teammate works there inside a folder of its own, with
//! the walls of the desk's own loop under workspace reach; with it on,
//! anywhere. A request that says nothing is walled.
pub(crate) mod journal;

use crate::contract::Reach;
use crate::tools::{RunCommand, file_tool_schemas};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

pub(crate) const DENIED: &str = "This desk has no matching computer access grant.";
pub(crate) const INVALID: &str = "The desk tool request is incomplete or unsupported.";
/// What a desk says, word for word, when it does not let teammates on
/// other desks work there: fixed, so no desk's own words reach an agent,
/// and unchanged since 0.53.0-beta.5, whose desks match it exactly.
pub(crate) const WORK_OFF: &str = "That desk does not let teammates on other desks work there. The person can change that in Settings, under Devices, on that desk.";
/// What a teammate reads for [`WORK_OFF`]: the setting is changed from any
/// of the person's desktops or their phone, and a server has no Settings.
pub(crate) const WORK_OFF_SHOWN: &str = "That desk does not let teammates on other desks work there. The person can change that in Settings › Space, on that desk's row (Teammates on other desks can work here), from any desktop of the Space or from their phone.";
pub(crate) const WORK_DENIED: &str =
    "The person said no, so nothing ran. Ask them before you try again.";
pub(crate) const WORK_UNANSWERED: &str =
    "Nobody answered on that desk, so nothing ran. Tell the person, then try again when they ask.";
/// What a teammate reads when its card waited its five minutes and no
/// window or phone of the person's was connected to that desk to show it:
/// said only to a desk that says `desk-host-v1`, which knows the sentence.
pub(crate) const WORK_NOBODY: &str = "Nobody who could answer was connected to that desk, so nothing ran. Tell the person: they answer on a desktop of the Space or on their phone.";
pub(crate) const WORK_LEFT: &str =
    "That teammate is no longer on its desk's list of teammates, so nothing ran. Tell the person.";
pub(crate) const WORK_COOLING: &str = "Denied a moment ago. Ask the person before trying again.";
pub(crate) const WORK_OWN_FILES: &str =
    "Hotline's own files on that desk cannot be read or changed from another desk.";
/// What a teammate whose Whole machine is off reads when the desk it asked
/// is too old to keep it in a folder of its own there: that desk would
/// reach anywhere, so nothing is sent to it.
pub(crate) const WORK_UPDATE: &str = "That desk needs a Hotline update before it can keep your work there in a folder of your own, so nothing was sent. Tell the person.";
/// What a teammate whose Whole machine is off reads when the desk it asked
/// cannot confine a shell to its folder there, as its own loop cannot on
/// that system either.
pub(crate) const WORK_NO_SHELL: &str = "That desk cannot keep a shell inside your folder there, so desk_shell is not offered on it and nothing ran. The other desk_ tools still work in your folder. Tell the person.";
/// What a teammate reads when the desk it named is a server too old to
/// host its work: nothing is sent to it.
pub(crate) const WORK_SERVER_UPDATE: &str = "That desk is a Hotline Server too old to host teammates' work, so nothing was sent. Tell the person it needs a Hotline update.";
pub(crate) const OFFLINE: &str =
    "This desk is unavailable. Do not substitute a local checkout or replay the action.";

/// The longest command a teammate may send to another desk, and the most
/// lines in one: the person reads all of it on one card before it runs.
const COMMAND_MAX: usize = 2 * 1024;
const COMMAND_LINES: usize = 20;
pub(crate) const COMMAND_TOO_LONG: &str = "That command is too long for the person to read on one card. Send at most 2 KiB and 20 lines, with no control characters, or put the steps in a script file and run that.";
/// The most text one `write` or `edit` may carry to another desk: the card
/// shows all of it.
const CHANGE_MAX: usize = 64 * 1024;
pub(crate) const CHANGE_TOO_LONG: &str = "That change is too long for the person to read on one card. Send at most 64 KiB in one write or edit.";
/// The most one tool's answer may be when it crosses the link.
pub(crate) const RESULT_MAX: usize = 256 * 1024;
pub(crate) const RESULT_TOO_LONG: &str = "The result is too long to send from that desk. Ask for less: fewer lines, a narrower search or a smaller folder.";
/// A command on another desk ends after this long unless it asks for
/// longer, and never runs longer than [`SHELL_SECONDS_MAX`]: the request
/// that carries it waits for its answer.
pub(crate) const SHELL_SECONDS: u64 = 120;
pub(crate) const SHELL_SECONDS_MAX: u64 = 600;

pub(crate) fn uuid(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id && !v.is_nil())
}

/// The seven tools' names and arguments: the desk's own loop's, read from
/// the tools themselves.
pub(crate) fn schemas() -> Vec<(&'static str, Value)> {
    let mut tools = file_tool_schemas().to_vec();
    tools.push(("shell", RunCommand::schema()));
    tools
}

/// One tool call for another desk: a tool of the desk's own loop and its
/// arguments, as the model wrote them. What the card shows, what the
/// journal keeps and what runs are all read from this one value.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Call {
    pub tool: &'static str,
    pub args: Map<String, Value>,
}

/// What a card says about a call.
pub(crate) struct Shown {
    pub overwrite: Option<bool>,
    pub replace_all: Option<bool>,
    pub text: String,
    pub directory: Option<String>,
    pub pattern: Option<String>,
    pub removed: Option<String>,
    pub added: Option<String>,
}

impl Call {
    /// Takes a call only when its tool is one of the seven, every argument
    /// is one the tool names, and the person can read all of it on a card.
    pub(crate) fn new(tool: &str, args: &Value) -> Result<Self, String> {
        let (tool, schema) = schemas()
            .into_iter()
            .find(|(name, _)| *name == tool)
            .ok_or(INVALID)?;
        let args = args.as_object().cloned().ok_or(INVALID)?;
        let known = schema["properties"].as_object().ok_or(INVALID)?;
        let required = schema["required"].as_array();
        if args.keys().any(|key| !known.contains_key(key))
            || required
                .into_iter()
                .flatten()
                .any(|key| !key.as_str().is_some_and(|key| args.contains_key(key)))
        {
            return Err(INVALID.into());
        }
        let call = Self { tool, args };
        let text = |key: &str| call.args.get(key).and_then(Value::as_str).unwrap_or("");
        if tool == "shell" {
            let command = text("command");
            if command.len() > COMMAND_MAX
                || command.lines().count() > COMMAND_LINES
                || command
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t')
            {
                return Err(COMMAND_TOO_LONG.into());
            }
            if command.trim().is_empty() {
                return Err(INVALID.into());
            }
        }
        if text("content").len() + text("old_text").len() + text("new_text").len() > CHANGE_MAX {
            return Err(CHANGE_TOO_LONG.into());
        }
        if ["path", "pattern", "glob"].iter().any(|key| {
            let value = text(key);
            value.len() > 1024 || value.chars().any(char::is_control)
        }) {
            return Err(INVALID.into());
        }
        Ok(call)
    }

    /// The file or folder the call names, or the home folder.
    pub(crate) fn path(&self) -> &str {
        self.args
            .get("path")
            .and_then(Value::as_str)
            .filter(|path| !path.is_empty())
            .unwrap_or(".")
    }

    fn text(&self, key: &str) -> Option<String> {
        self.args
            .get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    /// What the person reads before allowing the call: a command with the
    /// folder it starts in, or the path with the pattern or the change.
    /// `folder` is the teammate's own folder, as the card spells it, when
    /// the call is walled to it: every relative path starts there.
    pub(crate) fn shown(&self, folder: Option<&str>) -> Shown {
        let shell = self.tool == "shell";
        let flag = |name: &str, default| {
            self.args
                .get(name)
                .and_then(Value::as_bool)
                .unwrap_or(default)
        };
        Shown {
            overwrite: (self.tool == "write")
                .then(|| flag("overwrite", crate::tools::WRITE_OVERWRITES)),
            replace_all: (self.tool == "edit")
                .then(|| flag("replace_all", crate::tools::EDIT_REPLACES_ALL)),
            text: if shell {
                self.text("command").unwrap_or_default()
            } else {
                self.path().to_owned()
            },
            directory: match folder {
                Some(folder) => Some(folder.to_owned()),
                None => shell.then(|| "~".to_owned()),
            },
            pattern: self.text("pattern"),
            removed: self.text("old_text"),
            added: self.text("content").or_else(|| self.text("new_text")),
        }
    }

    /// How long a command may run on the other desk, in seconds.
    pub(crate) fn seconds(&self) -> u64 {
        self.args
            .get("timeout_seconds")
            .and_then(Value::as_u64)
            .filter(|seconds| *seconds > 0)
            .unwrap_or(SHELL_SECONDS)
            .min(SHELL_SECONDS_MAX)
    }

    /// The request, with the teammate's reach for a desk that reads it.
    pub(crate) fn rpc(&self, id: &str, reach: Option<Reach>) -> Value {
        let mut params = json!({"name":self.tool,"arguments":self.args});
        if let Some(reach) = reach {
            params["_meta"] = json!({ "reach": reach });
        }
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":params})
    }
}

/// Asks a desk which tools it offers this teammate now, with its reach
/// for a desk that reads it.
pub(crate) fn list_rpc(id: &str, reach: Option<Reach>) -> Value {
    let mut params = json!({});
    if let Some(reach) = reach {
        params["_meta"] = json!({ "reach": reach });
    }
    json!({"jsonrpc":"2.0","id":id,"method":"tools/list","params":params})
}

/// What a desk was asked: which tools it offers, or one call.
pub(crate) enum Asked {
    List,
    Call(Call),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Message {
    jsonrpc: String,
    pub id: String,
    method: String,
    params: Value,
}

impl Message {
    /// What was asked, and the reach it is asked under: the teammate's,
    /// as its desk sent it in `_meta`, or its workspace when it sent none,
    /// as a desk from before reach travelled does.
    pub(crate) fn read(&self) -> Result<(Asked, Reach), String> {
        if self.jsonrpc != "2.0" || !uuid(&self.id) {
            return Err(INVALID.into());
        }
        let mut params = self.params.as_object().cloned().ok_or(INVALID)?;
        let reach = match params.remove("_meta") {
            None => Reach::Workspace,
            Some(Value::Object(meta)) if meta.len() == 1 => {
                serde_json::from_value(meta["reach"].clone()).map_err(|_| INVALID)?
            }
            Some(_) => return Err(INVALID.into()),
        };
        if self.method == "tools/list" && params.is_empty() {
            return Ok((Asked::List, reach));
        }
        if self.method != "tools/call" || params.len() != 2 {
            return Err(INVALID.into());
        }
        let name = params["name"].as_str().ok_or(INVALID)?;
        Call::new(name, &params["arguments"]).map(|call| (Asked::Call(call), reach))
    }
}

/// A tool's answer as it crosses the link: what the tool returned, or the
/// sentence it failed with. Both are the tool's own, as the desk's own loop
/// would read them.
pub(crate) fn result(id: &str, data: Value) -> Value {
    // Structured content is decoded by the local adapter. Keep the human
    // summary small so the answer only crosses the link once.
    json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":"The desk answered."}],"structuredContent":data}})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_one_of_the_seven_tools_with_only_its_own_arguments() {
        for (tool, _) in schemas() {
            assert!(crate::tools::BUILTIN.contains(&tool), "{tool}");
        }
        assert_eq!(schemas().len(), crate::tools::BUILTIN.len());
        assert!(Call::new("ls", &json!({})).is_ok());
        assert!(Call::new("read", &json!({"path": "notes.txt", "max_lines": 3})).is_ok());
        // A required argument is required, and no other key is taken: the
        // action set from before these tools carried a grant in each call.
        assert_eq!(Call::new("read", &json!({})).unwrap_err(), INVALID);
        for (old, args) in [
            ("ls", json!({"grant": "g", "path": "."})),
            ("read", json!({"grant": "g", "path": "notes.txt"})),
            (
                "edit",
                json!({"grant": "g", "path": "a", "old_text": "a", "new_text": "b"}),
            ),
            ("search", json!({"path": ".", "pattern": "a"})),
            ("run", json!({"command": "true"})),
            ("status", json!({"operation": "o"})),
            ("preview", json!({"path": "A.swift"})),
            ("list", json!({})),
        ] {
            assert_eq!(Call::new(old, &args).unwrap_err(), INVALID, "{old}");
        }
    }

    #[test]
    fn a_request_says_its_reach_in_meta_and_one_that_says_none_is_walled() {
        let read = |rpc: Value| {
            serde_json::from_value::<Message>(rpc)
                .unwrap()
                .read()
                .map(|(_, reach)| reach)
        };
        let id = Uuid::new_v4().to_string();
        let call = Call::new("ls", &json!({})).unwrap();
        assert_eq!(read(call.rpc(&id, None)), Ok(Reach::Workspace));
        assert_eq!(read(list_rpc(&id, None)), Ok(Reach::Workspace));
        for reach in [Reach::Workspace, Reach::Machine] {
            assert_eq!(read(call.rpc(&id, Some(reach))), Ok(reach));
            assert_eq!(read(list_rpc(&id, Some(reach))), Ok(reach));
        }
        // `_meta` carries the reach and nothing else.
        let mut odd = call.rpc(&id, Some(Reach::Machine));
        odd["params"]["_meta"]["folder"] = json!("/");
        assert_eq!(read(odd), Err(INVALID.into()));
        let mut odd = call.rpc(&id, None);
        odd["params"]["_meta"] = json!({"reach": "everywhere"});
        assert_eq!(read(odd), Err(INVALID.into()));
        let mut odd = call.rpc(&id, None);
        odd["params"]["_meta"] = json!("machine");
        assert_eq!(read(odd), Err(INVALID.into()));
    }

    /// What a card says a write or an edit does when the call leaves its
    /// flag out is what the tool then does.
    #[tokio::test]
    async fn a_card_shows_the_flags_the_file_tools_take_when_none_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let workspace =
            crate::tools::Workspace::open(root.clone(), Reach::Workspace, root.join(".overflow"))
                .unwrap();
        std::fs::write(root.join("a.txt"), "one one").unwrap();
        let write = json!({"path": "a.txt", "content": "two two"});
        assert_eq!(
            Call::new("write", &write).unwrap().shown(None).overwrite,
            Some(true)
        );
        crate::tools::call_file_tool(&workspace, "write", write)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).unwrap(),
            "two two"
        );
        let edit = json!({"path": "a.txt", "old_text": "two", "new_text": "three"});
        assert_eq!(
            Call::new("edit", &edit).unwrap().shown(None).replace_all,
            Some(false)
        );
        // Two matches, and only one may change.
        assert!(
            crate::tools::call_file_tool(&workspace, "edit", edit)
                .await
                .unwrap()
                .is_err()
        );
    }

    #[test]
    fn a_call_too_long_to_read_on_a_card_is_refused_whole() {
        let long = "x".repeat(COMMAND_MAX + 1);
        let lines = "true\n".repeat(COMMAND_LINES + 1);
        for command in [long.as_str(), lines.as_str(), "printf \u{1b}[2J"] {
            assert_eq!(
                Call::new("shell", &json!({"command": command})).unwrap_err(),
                COMMAND_TOO_LONG
            );
        }
        let big = "x".repeat(CHANGE_MAX + 1);
        assert_eq!(
            Call::new("write", &json!({"path": "a", "content": big})).unwrap_err(),
            CHANGE_TOO_LONG
        );
        assert_eq!(
            Call::new(
                "edit",
                &json!({"path": "a", "old_text": "a", "new_text": big})
            )
            .unwrap_err(),
            CHANGE_TOO_LONG
        );
        let call = Call::new(
            "shell",
            &json!({"command": "sleep 1", "timeout_seconds": 9000}),
        )
        .unwrap();
        assert_eq!(call.seconds(), SHELL_SECONDS_MAX);
        assert_eq!(
            Call::new("shell", &json!({"command": "true"}))
                .unwrap()
                .seconds(),
            SHELL_SECONDS
        );
    }
}
