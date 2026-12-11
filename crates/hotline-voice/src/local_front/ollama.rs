//! Ollama's chat endpoint, streamed: `POST /api/chat` answers one JSON object
//! per line. Words come as they are written; a tool call comes whole, in one
//! line, after any words before it (Gemma 4 with `think: false`). Dropping
//! the future closes the connection, which is how a reply is stopped.

use futures_util::StreamExt;
use serde_json::{Value, json};
#[cfg(test)]
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
use tokio::sync::mpsc;

/// Something the model wrote, as it arrives.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Text(String),
    /// A call as Ollama reports it: `{"function": {"name", "arguments"}}`.
    Tool(Value),
    /// The reply is done: what Ollama says it cost, for the turn's log line.
    Done(Cost),
}

/// What one reply cost, as Ollama's last line reports it: the prompt tokens
/// it read that its cache did not hold, how long reading them took, and how
/// long loading the model took, if it had to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Cost {
    pub prompt_tokens: u64,
    pub prompt_ms: u64,
    pub load_ms: u64,
}

/// The longest a reply may take from request to its last line.
const REPLY_LIMIT: Duration = Duration::from_secs(60);
/// The longest a turn waits for the model's first line. A warm model answers
/// in well under a second; one that has not by now was evicted or is stuck
/// (a 26b MLX runner was seen to wedge), and the turn goes on without it.
pub(crate) const FIRST_LINE: Duration = Duration::from_secs(8);

/// The longest a call's warm-up may take: loading the model (2.4 s for 26b
/// cold, 13 s seen on a busy machine) and reading the prompt once. A turn
/// does not wait for it (`Calls::local_turn`).
pub(crate) const WARM_LIMIT: Duration = Duration::from_secs(20);

/// The client the local front talks to Ollama with. It follows no redirect
/// and uses no proxy, because either would carry the prompt, the person's
/// words, off the machine: a 307 from whatever listens on the port re-posts
/// the body, and `HTTP_PROXY` applies to loopback addresses too.
pub(crate) fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|error| format!("could not prepare the connection: {error}"))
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
    let done = line["done"] == true;
    if done {
        let ms = |key: &str| line[key].as_u64().unwrap_or(0) / 1_000_000;
        let _ = steps.send(Step::Done(Cost {
            prompt_tokens: line["prompt_eval_count"].as_u64().unwrap_or(0),
            prompt_ms: ms("prompt_eval_duration"),
            load_ms: ms("load_duration"),
        }));
    }
    Ok(done)
}

/// One whole request that is not streamed, as a warm-up is.
pub(crate) async fn once(
    http: &reqwest::Client,
    server: &str,
    body: &Value,
    limit: Duration,
) -> Result<Value, String> {
    let response = http
        .post(format!("{server}/api/chat"))
        .timeout(limit)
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

/// The warm-up requests, one after the other ([`super::context::Committed::warm_requests`]).
pub(crate) async fn warm(
    http: &reqwest::Client,
    server: &str,
    bodies: &[Value],
) -> Result<(), String> {
    for body in bodies {
        once(http, server, body, WARM_LIMIT).await?;
    }
    Ok(())
}

/// Lets the model go back to Ollama's usual idle timeout once the call is
/// over. With the call's own context size, which Ollama would otherwise
/// reload the model to change, just to set a timer.
pub(crate) async fn unpin(http: &reqwest::Client, server: &str, model: &str, num_ctx: u32) {
    let body = json!({"model": model, "messages": [], "keep_alive": "5m", "options": {"num_ctx": num_ctx}});
    let _ = once(http, server, &body, Duration::from_secs(10)).await;
}

/// Refuses a model this machine does not run. Ollama serves cloud models
/// through the local server too, so a loopback address alone does not keep
/// the person's words here: `/api/show` names a cloud model's `remote_host`
/// and `remote_model` (fields of Ollama 0.40's show response, empty for a
/// model whose weights are local).
pub(crate) async fn on_device(
    http: &reqwest::Client,
    server: &str,
    model: &str,
) -> Result<(), String> {
    let response = http
        .post(format!("{server}/api/show"))
        .timeout(Duration::from_secs(10))
        .json(&json!({"model": model}))
        .send()
        .await
        .map_err(|error| format!("The local voice model is unreachable: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Ollama does not have {model} ({}).",
            response.status()
        ));
    }
    let shown: Value = response.json().await.map_err(|error| error.to_string())?;
    match remote(&shown) {
        Some(host) => Err(format!("{model} runs on {host}, not on this machine.")),
        None => Ok(()),
    }
}

/// Where a model shown by Ollama really runs, when that is not here.
fn remote(shown: &Value) -> Option<String> {
    ["remote_host", "remote_model"]
        .iter()
        .find_map(|field| {
            shown[*field]
                .as_str()
                .filter(|value| !value.trim().is_empty())
        })
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cloud model shown by the local server names where it runs; a model
    /// with local weights names nothing.
    #[test]
    fn a_model_that_runs_elsewhere_is_known_by_its_remote_fields() {
        let local =
            json!({"capabilities": ["completion", "tools"], "details": {"family": "gemma4"}});
        assert_eq!(remote(&local), None);
        assert_eq!(remote(&json!({"remote_host": ""})), None);
        let cloud =
            json!({"remote_host": "https://ollama.com:443", "remote_model": "gpt-oss:120b"});
        assert_eq!(remote(&cloud).as_deref(), Some("https://ollama.com:443"));
        assert_eq!(
            remote(&json!({"remote_model": "gpt-oss:120b"})).as_deref(),
            Some("gpt-oss:120b")
        );
    }

    async fn serve(app: axum::Router) -> (String, Arc<AtomicUsize>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        let app = app.layer(axum::middleware::from_fn(
            move |request, next: axum::middleware::Next| {
                counted.fetch_add(1, Ordering::SeqCst);
                async move { next.run(request).await }
            },
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (address, hits)
    }

    fn done() -> &'static str {
        "{\"message\":{\"role\":\"assistant\",\"content\":\"Hi.\"},\"done\":true}\n"
    }

    /// A redirect from whatever answers on the loopback port is not
    /// followed: the prompt is never posted to where it points.
    #[tokio::test]
    async fn a_redirect_does_not_carry_the_prompt_away() {
        let (elsewhere, posted) = serve(axum::Router::new().fallback(|| async { done() })).await;
        let (server, _) = serve(axum::Router::new().fallback(move || {
            let to = format!("{elsewhere}/api/chat");
            async move {
                (
                    axum::http::StatusCode::TEMPORARY_REDIRECT,
                    [("location", to)],
                )
            }
        }))
        .await;
        let (steps, _read) = mpsc::unbounded_channel();
        let body = json!({"messages": [{"role": "user", "content": "the person's words"}]});
        assert!(
            stream(&client().unwrap(), &server, &body, &steps)
                .await
                .is_err()
        );
        assert!(
            once(&client().unwrap(), &server, &body, WARM_LIMIT)
                .await
                .is_err()
        );
        assert_eq!(posted.load(Ordering::SeqCst), 0);
    }

    /// Run as its own process by the test below, with a proxy in its
    /// environment: the request still goes straight to the server.
    #[tokio::test]
    #[ignore = "run with a proxy set by straight_to_the_server_whatever_the_proxy_settings"]
    async fn straight_to_the_server_in_a_proxied_process() {
        let server = std::env::var("HOTLINE_TEST_LOCAL_SERVER").unwrap();
        let (steps, _read) = mpsc::unbounded_channel();
        stream(&client().unwrap(), &server, &json!({}), &steps)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn straight_to_the_server_whatever_the_proxy_settings() {
        let (proxy, proxied) = serve(axum::Router::new().fallback(|| async { done() })).await;
        let (server, served) = serve(axum::Router::new().fallback(|| async { done() })).await;
        let status = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "local_front::ollama::tests::straight_to_the_server_in_a_proxied_process",
                "--ignored",
                "--quiet",
            ])
            .env("HOTLINE_TEST_LOCAL_SERVER", &server)
            .env("HTTP_PROXY", &proxy)
            .env("http_proxy", &proxy)
            .env("ALL_PROXY", &proxy)
            .env("all_proxy", &proxy)
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .status()
            .await
            .unwrap();
        assert!(status.success());
        assert_eq!(served.load(Ordering::SeqCst), 1);
        assert_eq!(proxied.load(Ordering::SeqCst), 0);
    }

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
        assert!(!read_line(br#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"tell_teammate","arguments":{"words":"fix"}}}]},"done":false}"#, &steps).unwrap());
        assert!(read_line(br#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","prompt_eval_count":42,"prompt_eval_duration":118000000,"load_duration":2000000}"#, &steps).unwrap());
        assert_eq!(read.try_recv().unwrap(), Step::Text("I'll fix".into()));
        let Step::Tool(call) = read.try_recv().unwrap() else {
            panic!("a tool call")
        };
        assert_eq!(call["function"]["name"], "tell_teammate");
        assert_eq!(
            read.try_recv().unwrap(),
            Step::Done(Cost {
                prompt_tokens: 42,
                prompt_ms: 118,
                load_ms: 2
            })
        );
        assert!(read.try_recv().is_err());
        assert!(
            read_line(br#"{"error":"model not found"}"#, &steps)
                .unwrap_err()
                .contains("model not found")
        );
    }
}
