//! The local front's committed message list: what the model has been told
//! and said on this call, and nothing else.
//!
//! The system prompt and tools are fixed for the whole call, and a turn only
//! ever appends, so Ollama's cache of the prefix holds and a turn pays only
//! for its own new words. A turn's messages are drafted outside the list and
//! appended once, when the turn is committed; a request is the committed
//! list plus the draft, so a draft thrown away leaves the list byte for byte
//! as it was. When the list passes [`HISTORY_CAP`], the oldest half of its
//! turns goes in one block, and the next request pays for one fresh read.

use serde_json::{Value, json};

/// The context window, fixed for the call: a different size reloads the
/// model. Room for the prompt, [`HISTORY_CAP`] of history and a reply.
pub(crate) const NUM_CTX: u32 = 12_288;
/// The most history kept, in estimated tokens.
pub(crate) const HISTORY_CAP: usize = 8_000;
/// How long Ollama keeps the model loaded after each request: renewed by
/// every turn, so it stays for the call; a call quiet this long has ended.
pub(crate) const KEEP_ALIVE: &str = "30m";
/// Sampling for every request, as the size gate ran it.
const TEMPERATURE: f64 = 0.6;
/// The most a reply may write. A spoken reply is a sentence or two; this
/// only stops a reply that runs away, as one 26b reply did in the gate.
const MAX_TOKENS: u32 = 300;

pub(crate) struct Committed {
    model: String,
    system: String,
    tools: Value,
    messages: Vec<Value>,
    /// Where each committed turn begins in `messages`.
    turns: Vec<usize>,
}

impl Committed {
    pub(crate) fn new(model: &str, system: String, tools: Value) -> Self {
        Self {
            model: model.into(),
            system,
            tools,
            messages: Vec::new(),
            turns: Vec::new(),
        }
    }

    /// The streamed request for the committed list and one turn's draft.
    pub(crate) fn request(&self, draft: &[Value]) -> Value {
        let mut messages = Vec::with_capacity(self.messages.len() + draft.len() + 1);
        messages.push(json!({"role": "system", "content": self.system}));
        messages.extend(self.messages.iter().cloned());
        messages.extend(draft.iter().cloned());
        json!({
            "model": self.model,
            "messages": messages,
            "tools": self.tools,
            "stream": true,
            "think": false,
            "keep_alive": KEEP_ALIVE,
            "options": {"num_ctx": NUM_CTX, "temperature": TEMPERATURE, "num_predict": MAX_TOKENS},
        })
    }

    /// Reads the committed list through, so the next turn finds it cached:
    /// the same request with a placeholder turn and one token out, twice,
    /// the placeholders differing from their first token. Gemma 4's
    /// sliding-window layers (about 1,024 tokens) cannot be cut back to an
    /// earlier point of a longer cached sequence, so Ollama's MLX runner
    /// reuses one only where it kept a copy: where two requests it was sent
    /// parted. After one warm-up the first turn, parting from it where the
    /// person's words begin, read the whole prompt again whenever it was
    /// longer than the window (prompt read ~350 ms against ~40 ms on 26b at
    /// 1.7k tokens, as after a history drop); the second warm-up parts
    /// there, so every turn finds the copy.
    pub(crate) fn warm_requests(&self) -> [Value; 2] {
        ["[The call is connected.]", "Connected."].map(|placeholder| {
            let mut body = self.request(&[user(placeholder)]);
            body["stream"] = json!(false);
            body["options"]["num_predict"] = json!(1);
            body
        })
    }

    /// Appends a finished turn. True when the history passed its cap and its
    /// oldest half went, so the prefix wants reading again.
    pub(crate) fn commit(&mut self, turn: Vec<Value>) -> bool {
        if turn.is_empty() {
            return false;
        }
        self.turns.push(self.messages.len());
        self.messages.extend(turn);
        if estimate(&self.messages) <= HISTORY_CAP {
            return false;
        }
        let mut drop = self.turns.len().div_ceil(2);
        while drop < self.turns.len() && estimate(&self.messages[self.turns[drop]..]) > HISTORY_CAP
        {
            drop += 1;
        }
        let at = self.turns.get(drop).copied().unwrap_or(self.messages.len());
        self.messages.drain(..at);
        self.turns = self.turns[drop..].iter().map(|start| start - at).collect();
        true
    }

    #[cfg(test)]
    pub(crate) fn messages(&self) -> &[Value] {
        &self.messages
    }
}

/// Tokens, roughly, and on the high side: three characters each.
fn estimate(messages: &[Value]) -> usize {
    messages
        .iter()
        .map(|message| message.to_string().len())
        .sum::<usize>()
        / 3
}

pub(crate) fn user(content: &str) -> Value {
    json!({"role": "user", "content": content})
}

/// The model's own message, as it wrote it.
pub(crate) fn assistant(content: &str, tool_calls: &[Value]) -> Value {
    if tool_calls.is_empty() {
        json!({"role": "assistant", "content": content})
    } else {
        json!({"role": "assistant", "content": content, "tool_calls": tool_calls})
    }
}

pub(crate) fn tool(name: &str, content: &str) -> Value {
    json!({"role": "tool", "tool_name": name, "content": content})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Committed {
        Committed::new("gemma", "Be brief.".into(), json!([{"type": "function"}]))
    }

    /// A draft rides on the request but is not in the list until committed:
    /// a throwaway leaves the list as it was, byte for byte.
    #[test]
    fn a_draft_is_sent_but_only_a_commit_appends() {
        let mut list = list();
        list.commit(vec![user("Hello."), assistant("Hi.", &[])]);
        let before = list.request(&[]).to_string();
        let drafted = list.request(&[user("Fix the parser.")]);
        let messages = drafted["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages[3]["content"], "Fix the parser.");
        assert_eq!(drafted["think"], false);
        assert_eq!(drafted["options"]["num_ctx"], NUM_CTX);
        assert_eq!(list.request(&[]).to_string(), before);
    }

    /// Each turn only appends, so every earlier request is a prefix of the next.
    #[test]
    fn turns_append_and_never_edit_what_came_before() {
        let mut list = list();
        let mut previous: Vec<Value> = Vec::new();
        for n in 0..20 {
            assert!(!list.commit(vec![user(&format!("Turn {n}.")), assistant("Noted.", &[]),]));
            let now = list.request(&[])["messages"].as_array().unwrap().clone();
            assert_eq!(&now[..previous.len()], &previous[..]);
            previous = now;
        }
        assert_eq!(list.messages().len(), 40);
    }

    /// Past the cap the oldest half of the turns goes in one block, on a
    /// turn boundary, and the newest survive whole.
    #[test]
    fn past_the_cap_the_oldest_half_goes_in_one_block() {
        let mut list = list();
        let long = "word ".repeat(800);
        let mut dropped_at = None;
        for n in 0..40 {
            let dropped = list.commit(vec![
                user(&format!("{n}: {long}")),
                assistant("Noted.", &[]),
                tool("search_thread", "No hits."),
            ]);
            if dropped {
                dropped_at = Some(n);
                break;
            }
        }
        let n = dropped_at.expect("the cap is reached");
        let kept = list.messages();
        assert_eq!(kept.len() % 3, 0, "whole turns only");
        assert_eq!(kept[0]["role"], "user");
        assert!(kept.len() / 3 <= (n as usize + 1).div_ceil(2) + 1);
        assert!(
            kept.last().unwrap()["content"] == "No hits."
                && kept[kept.len() - 3]["content"]
                    .as_str()
                    .unwrap()
                    .starts_with(&format!("{n}:"))
        );
        assert!(estimate(kept) <= HISTORY_CAP);
        // After the drop the list appends as before.
        let before = list.request(&[])["messages"].as_array().unwrap().clone();
        assert!(!list.commit(vec![user("Short."), assistant("Yes.", &[])]));
        let after = list.request(&[])["messages"].as_array().unwrap().clone();
        assert_eq!(&after[..before.len()], &before[..]);
    }

    #[test]
    fn the_warm_up_reads_the_same_prefix_twice_parting_where_a_turn_does() {
        let mut list = list();
        list.commit(vec![user("Hello."), assistant("Hi.", &[])]);
        let real = list.request(&[user("Fix it.")]);
        let warm = list.warm_requests();
        for warm in &warm {
            assert_eq!(
                warm["messages"].as_array().unwrap()[..3],
                real["messages"].as_array().unwrap()[..3]
            );
            assert_eq!(warm["tools"], real["tools"]);
            assert_eq!(warm["options"]["num_ctx"], real["options"]["num_ctx"]);
            assert_eq!(warm["options"]["num_predict"], 1);
            assert_eq!(warm["stream"], false);
        }
        // The placeholders differ from their first character on.
        let words: Vec<&str> = warm
            .iter()
            .map(|warm| warm["messages"][3]["content"].as_str().unwrap())
            .collect();
        assert_ne!(words[0].chars().next(), words[1].chars().next());
    }
}
