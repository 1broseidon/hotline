//! Ollama's chat endpoint, streamed: `POST /api/chat` answers one JSON object
//! per line. Words come as they are written; a tool call comes whole, in one
//! line, after any words before it (Gemma 4 with `think: false`). Dropping
//! the future closes the connection, which is how a reply is stopped.

use futures_util::StreamExt;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::mpsc;

/// Something the model wrote, as it arrives.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Text(String),
    /// A call as Ollama reports it: `{"function": {"name", "arguments"}}`.
    Tool(Value),
}

/// The longest a reply may take from request to its last line.
const REPLY_LIMIT: Duration = Duration::from_secs(60);
/// The longest a turn waits for the model's first line. A warm model answers
/// in well under a second; one that has not by now was evicted or is stuck
/// (a 26b MLX runner was seen to wedge), and the turn goes on without it.
pub(crate) const FIRST_LINE: Duration = Duration::from_secs(8);

pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .build()
        .unwrap_or_default()
}

/// Streams one reply into `steps` until it is done.
pub(crate) async fn stream(
    http: &reqwest::Client,
    server: &str,
    body: &Value,
    steps: &mpsc::UnboundedSender<Step>,
) -> Result<(), String> {
    let first_line = tokio::time::Instant::now() + FIRST_LINE;
    let slow = || "The local voice model did not answer in time.".to_string();
    let response = tokio::time::timeout_at(
        first_line,
        http.post(format!("{server}/api/chat"))
            .timeout(REPLY_LIMIT)
            .json(body)
            .send(),
    )
    .await
    .map_err(|_| slow())?
    .map_err(|error| format!("The local voice model is unreachable: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "The local voice model refused the turn ({}).",
            response.status()
        ));
    }
    let mut bytes = response.bytes_stream();
    let mut pending = Vec::new();
    let mut heard = false;
    loop {
        let next = if heard {
            bytes.next().await
        } else {
            tokio::time::timeout_at(first_line, bytes.next())
                .await
                .map_err(|_| slow())?
        };
        let Some(chunk) = next else {
            break;
        };
        heard = true;
        pending.extend_from_slice(&chunk.map_err(|error| error.to_string())?);
        while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            if read_line(&line, steps)? {
                return Ok(());
            }
        }
    }
    if !pending.is_empty() && read_line(&pending, steps)? {
        return Ok(());
    }
    Err("The local voice model stopped mid-reply.".into())
}

/// One line of the stream; true once it says the reply is done.
fn read_line(line: &[u8], steps: &mpsc::UnboundedSender<Step>) -> Result<bool, String> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(false);
    }
    let line: Value = serde_json::from_slice(line)
        .map_err(|_| "The local voice model sent a line that is not JSON.")?;
    if let Some(error) = line["error"].as_str() {
        return Err(format!(
            "The local voice model failed: {}",
            hotline_room::text::clip(error, 200)
        ));
    }
    if let Some(text) = line["message"]["content"].as_str()
        && !text.is_empty()
    {
        let _ = steps.send(Step::Text(text.into()));
    }
    for call in line["message"]["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let _ = steps.send(Step::Tool(call.clone()));
    }
    Ok(line["done"] == true)
}

/// One whole request that is not streamed, as a warm-up is.
pub(crate) async fn once(
    http: &reqwest::Client,
    server: &str,
    body: &Value,
) -> Result<Value, String> {
    let response = http
        .post(format!("{server}/api/chat"))
        .timeout(Duration::from_secs(120))
        .json(body)
        .send()
        .await
        .map_err(|error| format!("The local voice model is unreachable: {error}"))?;
    let status = response.status();
    let body: Value = response.json().await.map_err(|error| error.to_string())?;
    if !status.is_success() {
        return Err(format!(
            "The local voice model refused ({status}): {}",
            hotline_room::text::clip(body["error"].as_str().unwrap_or_default(), 200)
        ));
    }
    Ok(body)
}

/// Lets the model go back to Ollama's usual idle timeout once the call is over.
pub(crate) async fn unpin(http: &reqwest::Client, server: &str, model: &str) {
    let _ = once(
        http,
        server,
        &json!({"model": model, "messages": [], "keep_alive": "5m"}),
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_whole_tool_calls_are_read_from_each_line() {
        let (steps, mut read) = mpsc::unbounded_channel();
        assert!(
            !read_line(
                br#"{"message":{"role":"assistant","content":"I'll fix"},"done":false}"#,
                &steps
            )
            .unwrap()
        );
        assert!(!read_line(b"  \n", &steps).unwrap());
        assert!(!read_line(br#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"work_on_it","arguments":{"words":"fix"}}}]},"done":false}"#, &steps).unwrap());
        assert!(read_line(br#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop"}"#, &steps).unwrap());
        assert_eq!(read.try_recv().unwrap(), Step::Text("I'll fix".into()));
        let Step::Tool(call) = read.try_recv().unwrap() else {
            panic!("a tool call")
        };
        assert_eq!(call["function"]["name"], "work_on_it");
        assert!(read.try_recv().is_err());
        assert!(
            read_line(br#"{"error":"model not found"}"#, &steps)
                .unwrap_err()
                .contains("model not found")
        );
    }
}
