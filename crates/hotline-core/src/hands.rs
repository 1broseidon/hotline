//! The model-free part of a desk. The local MCP adapter and the private
//! desk-to-desk gateway share a small set of tools. A client never chooses
//! its caller or a local path outside its project. It names a command to
//! run only on a desk whose person turned on "Let teammates on other desks
//! work here" and allowed that teammate (`remote/link/project/work.rs`).
//! A single stable descriptor keeps remote discovery off session startup.
pub(crate) mod journal;
pub(crate) mod preview;

use crate::tools::desk::Action;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

pub(crate) const DENIED: &str = "This desk has no matching computer access grant.";
pub(crate) const INVALID: &str = "The desk tool request is incomplete or unsupported.";
/// What a teammate reads when the desk it asked does not let teammates on
/// other desks work there. Fixed, so no desk's own words reach an agent.
pub(crate) const WORK_OFF: &str = "That desk does not let teammates on other desks work there. The person can turn it on in Settings, under Devices, on that desk.";
pub(crate) const WORK_DENIED: &str =
    "The person said no, so nothing ran. Ask them before you try again.";
pub(crate) const WORK_UNANSWERED: &str =
    "Nobody answered on that desk, so nothing ran. Tell the person, then try again when they ask.";
pub(crate) const WORK_LEFT: &str =
    "That teammate is no longer on its desk's list of teammates, so nothing ran. Tell the person.";
pub(crate) const WORK_COOLING: &str = "Denied a moment ago. Ask the person before trying again.";
pub(crate) const WORK_OWN_FILES: &str =
    "Hotline's own files on that desk cannot be read or changed from another desk.";
pub(crate) const OFFLINE: &str =
    "This desk is unavailable. Do not substitute a local checkout or replay the action.";

pub(crate) fn uuid(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id && !v.is_nil())
}

/// Fields allowed to cross the model boundary. Only discovery has no desk.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
pub(crate) enum Input {
    List {},
    Ls {
        desk: String,
        grant: String,
        path: String,
    },
    Preview {
        desk: String,
        grant: String,
        path: String,
    },
    Read {
        desk: String,
        grant: String,
        path: String,
    },
    Search {
        desk: String,
        grant: String,
        path: String,
        pattern: String,
    },
    Edit {
        desk: String,
        grant: String,
        path: String,
        old_text: String,
        new_text: String,
    },
    Status {
        desk: String,
        grant: String,
        operation: String,
    },
    /// One command line on a desk that lets this teammate work there. It
    /// starts in that desk's home folder unless `directory` names another.
    Run {
        desk: String,
        grant: String,
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        directory: Option<String>,
    },
}

/// The longest command a teammate may send to another desk, and the most
/// lines in one: the person reads all of it on one card before it runs.
const COMMAND_MAX: usize = 2 * 1024;
const COMMAND_LINES: usize = 20;
pub(crate) const COMMAND_TOO_LONG: &str = "That command is too long for the person to read on one card. Send at most 2 KiB and 20 lines, with no control characters, or put the steps in a script file and run that.";

impl Input {
    pub(crate) fn destination(&self) -> Option<(&str, &str)> {
        match self {
            Self::List {} => None,
            Self::Ls { desk, grant, .. }
            | Self::Preview { desk, grant, .. }
            | Self::Read { desk, grant, .. }
            | Self::Search { desk, grant, .. }
            | Self::Edit { desk, grant, .. }
            | Self::Status { desk, grant, .. }
            | Self::Run { desk, grant, .. } => Some((desk, grant)),
        }
    }

    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::List {} => "list",
            Self::Ls { .. } => "ls",
            Self::Read { .. } => "read",
            Self::Preview { .. } => "preview",
            Self::Search { .. } => "search",
            Self::Edit { .. } => "edit",
            Self::Status { .. } => "status",
            Self::Run { .. } => "run",
        }
    }

    pub(crate) fn path(&self) -> &str {
        match self {
            Self::List {} | Self::Status { .. } | Self::Run { .. } => "",
            Self::Ls { path, .. }
            | Self::Preview { path, .. }
            | Self::Read { path, .. }
            | Self::Search { path, .. }
            | Self::Edit { path, .. } => path,
        }
    }

    pub(crate) fn detail(&self) -> String {
        match self {
            Self::Edit { old_text, .. } => old_text.clone(),
            Self::Search { pattern, .. } => pattern.clone(),
            Self::Run { command, .. } => command.clone(),
            _ => String::new(),
        }
    }

    pub(crate) fn project_action(self) -> Result<Action, String> {
        Ok(match self {
            Self::Ls { .. } => Action::List {},
            Self::Read { .. } | Self::Preview { .. } => Action::Read {},
            Self::Search { pattern, .. } => Action::Search { pattern },
            Self::Edit {
                old_text, new_text, ..
            } => Action::Edit { old_text, new_text },
            _ => return Err(INVALID.into()),
        })
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Some((desk, grant)) = self.destination()
            && (!crate::paths::valid_desk_id(desk) || !uuid(grant))
        {
            return Err(INVALID.into());
        }
        let path = self.path();
        if path.len() > 1024
            || path.chars().any(char::is_control)
            || path.contains('\\')
            || path.starts_with('/')
            || path.split('/').any(|p| p == "..")
        {
            return Err(INVALID.into());
        }
        let valid = match self {
            Self::Edit {
                old_text, new_text, ..
            } => {
                !old_text.is_empty()
                    && old_text != new_text
                    && old_text.len() + new_text.len() <= 64 * 1024
                    && !path.is_empty()
            }
            Self::Search { pattern, .. } => !pattern.is_empty() && pattern.len() <= 1000,
            Self::Status { operation, .. } => uuid(operation),
            Self::Run {
                command, directory, ..
            } => {
                if command.len() > COMMAND_MAX
                    || command.lines().count() > COMMAND_LINES
                    || command
                        .chars()
                        .any(|c| c.is_control() && c != '\n' && c != '\t')
                {
                    return Err(COMMAND_TOO_LONG.into());
                }
                !command.trim().is_empty()
                    && directory.as_ref().is_none_or(|d| {
                        !d.is_empty() && d.len() <= 1024 && !d.chars().any(char::is_control)
                    })
            }
            Self::Read { .. } => !path.is_empty(),
            Self::Preview { .. } => std::path::Path::new(path)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("swift")),
            _ => true,
        };
        if !valid {
            return Err(INVALID.into());
        }
        Ok(())
    }

    /// Use a new request id for reads. Repeating the same edit in the same
    /// user turn has the same id, even after a lost reply. A command has a
    /// new id each time, because the same line twice in a turn is ordinary
    /// work; it is still sent once and never replayed.
    pub(crate) fn operation(&self, turn: &str) -> String {
        if matches!(self, Self::Edit { .. }) {
            let key = json!([turn, self]).to_string();
            return Uuid::new_v5(&Uuid::NAMESPACE_OID, key.as_bytes()).to_string();
        }
        Uuid::new_v4().to_string()
    }

    pub(crate) fn rpc(&self, id: &str) -> Value {
        if matches!(self, Self::List {}) {
            return json!({"jsonrpc":"2.0","id":id,"method":"tools/list","params":{}});
        }
        let mut args = json!(self);
        if let Some(map) = args.as_object_mut() {
            map.remove("action");
            map.remove("desk");
        }
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":self.name(),"arguments":args}})
    }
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
    pub(crate) fn read(&self, target: &str) -> Result<Input, String> {
        if self.jsonrpc != "2.0" || !uuid(&self.id) {
            return Err(INVALID.into());
        }
        if self.method == "tools/list" && self.params == json!({}) {
            return Ok(Input::List {});
        }
        if self.method != "tools/call" || self.params.as_object().is_none_or(|p| p.len() != 2) {
            return Err(INVALID.into());
        }
        let mut args = self.params["arguments"]
            .as_object()
            .cloned()
            .ok_or(INVALID)?;
        if args.contains_key("action") || args.contains_key("desk") || self.params["name"] == "list"
        {
            return Err(INVALID.into());
        }
        args.insert("action".into(), self.params["name"].clone());
        args.insert("desk".into(), json!(target));
        let input: Input = serde_json::from_value(Value::Object(args)).map_err(|_| INVALID)?;
        input.validate()?;
        Ok(input)
    }
}

/// Build the fixed schema from trusted names only. A peer cannot inject
/// instructions into the home agent's tool descriptions.
pub(crate) fn definitions(writable: bool, preview: bool, run: bool) -> Vec<Value> {
    let mut tools = Vec::new();
    for (name, extra) in [
        ("run", &["command"][..]),
        ("ls", &["path"]),
        ("read", &["path"]),
        ("preview", &["path"]),
        ("search", &["path", "pattern"]),
        ("edit", &["path", "old_text", "new_text"]),
        ("status", &["operation"]),
    ] {
        if (name == "edit" && !writable)
            || (name == "preview" && !preview)
            || (name == "run" && !run)
        {
            continue;
        }
        let fields = std::iter::once("grant")
            .chain(extra.iter().copied())
            .collect::<Vec<_>>();
        let mut properties = serde_json::Map::new();
        for field in &fields {
            properties.insert(field.to_string(), json!({"type":"string"}));
        }
        if name == "run" {
            properties.insert("directory".into(), json!({"type":"string"}));
        }
        tools.push(json!({"name":name,"inputSchema":{"type":"object","properties":properties,"required":fields,"additionalProperties":false}}));
    }
    tools
}

pub(crate) fn result(id: &str, data: Value) -> Value {
    // Structured content is decoded by the local adapter. Keep the human
    // summary small so file bytes only cross the link once.
    json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":"The desk answered."}],"structuredContent":data}})
}
