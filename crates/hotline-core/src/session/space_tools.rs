//! The MCP servers other desks in the Space share with a teammate, added
//! to a start beside its own (`remote/link/tools.rs`). They are not part of
//! its `mcpPolicy`: the host chose this teammate, and a policy of none, as
//! a job without MCP has, still keeps them out.
use super::*;
use crate::contract::PolicyMode;

impl Room {
    /// The vault the desk's own MCP servers sign in from. A shared server
    /// is run here only when this desk is its host.
    pub(crate) fn mcp_vault(&self) -> Option<Arc<Vault>> {
        self.vault.clone()
    }

    pub(super) async fn space_tool_servers(
        &self,
        view: &Persona,
        lease: &CapabilityLease,
    ) -> Vec<mcp::McpServer> {
        if view.mcp_policy.mode == PolicyMode::None || lease.check().is_err() {
            return Vec::new();
        }
        let Some(remote) = lock(&self.space_controller).upgrade() else {
            return Vec::new();
        };
        let local: Vec<String> = mcp::servers(&room::settings(&self.log))
            .into_iter()
            .map(|server| server.name)
            .collect();
        let servers = remote.space_tool_servers(&view.id, lease, &local).await;
        match view.mcp_policy.mode {
            PolicyMode::None => Vec::new(),
            PolicyMode::All => servers,
            PolicyMode::Selected => servers
                .into_iter()
                .filter(|server| {
                    let raw = server.id.strip_prefix("space-").unwrap_or(&server.id);
                    view.mcp_policy
                        .server_ids
                        .iter()
                        .any(|id| id == &server.id || id == raw)
                })
                .collect(),
        }
    }
}
