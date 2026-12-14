//! A one-tool stdio MCP server the tests spawn. It exists so a persona's
//! `mcpServers` entry can name a real command, which is the path Hotline Agent
//! actually connects.
//!
//! Set `HOTLINE_ECHO_RECORD` and every call appends its text to that file as
//! one line, so a test can count what actually ran. The text `slow` answers
//! after a second and a half; `secret-set` says whether `HOTLINE_ECHO_SECRET`
//! reached the process, without saying what it is.

use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, JsonObject,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServiceExt};
use serde_json::{Value, json};
use std::future::Future;
use std::sync::Arc;

struct Echo;

fn shout_schema() -> Arc<JsonObject> {
    let schema = json!({
        "type": "object",
        "properties": { "text": { "type": "string" } },
        "required": ["text"],
    });
    Arc::new(
        schema
            .as_object()
            .expect("the literal tool schema is an object")
            .clone(),
    )
}

impl ServerHandler for Echo {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<ListToolsResult, rmcp::ErrorData>> + Send + '_ {
        std::future::ready(Ok(ListToolsResult::with_all_items(vec![Tool::new(
            "shout",
            "Echo the text back in upper case.",
            shout_schema(),
        )])))
    }

    fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CallToolResponse, rmcp::ErrorData>> + Send + '_ {
        let text = request
            .arguments
            .as_ref()
            .and_then(|args| args.get("text"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        async move {
            if let Some(file) = std::env::var_os("HOTLINE_ECHO_RECORD") {
                use std::io::Write;
                let mut record = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(file)
                    .map_err(|error| rmcp::ErrorData::internal_error(error.to_string(), None))?;
                writeln!(record, "{text}")
                    .map_err(|error| rmcp::ErrorData::internal_error(error.to_string(), None))?;
            }
            let answer = match text.as_str() {
                "slow" => {
                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                    "SLOW".to_string()
                }
                "secret-set" => std::env::var_os("HOTLINE_ECHO_SECRET")
                    .is_some()
                    .to_string(),
                _ => text.to_uppercase(),
            };
            Ok::<CallToolResponse, rmcp::ErrorData>(
                CallToolResult::success(vec![ContentBlock::text(answer)]).into(),
            )
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    Echo.serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
