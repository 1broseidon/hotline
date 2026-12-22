//! The MCP servers other desks in the Space share, added to a start beside
//! the desk's own (`remote/link/tools.rs`). The host shares with the whole
//! Space; the teammate's own `mcpPolicy` says which of them it gets, and a
//! policy of none, as a job without MCP has, keeps them all out.
use super::*;
use crate::contract::ThreadKind;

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
        kind: ThreadKind,
    ) -> Vec<mcp::McpServer> {
        if lease.check().is_err() {
            return Vec::new();
        }
        let Some(remote) = lock(&self.space_controller).upgrade() else {
            return Vec::new();
        };
        let local: Vec<String> = mcp::servers(&room::settings(&self.log))
            .into_iter()
            .map(|server| server.name)
            .collect();
        remote
            .space_tool_servers(
                &view.id,
                &view.mcp_policy,
                lease,
                &local,
                kind == ThreadKind::Dm,
            )
            .await
    }
}
