//! The MCP server Claude talks to, through the sidecar and the socket.
//!
//! The tool list comes from `gatehouse_shared::tools`, the same list the
//! sidecar's fallback serves, so the two can't drift apart.

use gatehouse_shared::{SERVER_NAME, SERVER_VERSION, messages, tools};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};

use crate::state::Core;

/// One instance per sidecar connection.
#[derive(Clone)]
pub struct GatehouseMcp {
    core: Core,
    tools: std::sync::Arc<Vec<Tool>>,
}

impl GatehouseMcp {
    pub fn new(core: Core) -> Self {
        let tools = tools::tool_list()
            .into_iter()
            .map(|v| serde_json::from_value(v).expect("shared tool list must be valid MCP tools"))
            .collect();
        Self {
            core,
            tools: std::sync::Arc::new(tools),
        }
    }

    /// Runs a tool. Every tool result is user-visible text; unknown tools are
    /// a protocol error, as rmcp recommends.
    pub fn run_tool(&self, name: &str) -> Result<CallToolResult, ErrorData> {
        self.core.record_call();
        match name {
            tools::names::GATEHOUSE_STATUS => {
                Ok(CallToolResult::success(vec![ContentBlock::text(
                    self.status_text(),
                )]))
            }
            other => Err(ErrorData::invalid_params(
                format!("Unknown tool: {other}"),
                None,
            )),
        }
    }

    /// Text for `gatehouse_status`. Sessions arrive in M3 and Google sign-in in
    /// M1, so for now there is never an active profile or a signed-in account.
    fn status_text(&self) -> String {
        [
            "[Gatehouse] No active profile.",
            "Session: none. Ask the user to start a session in Gatehouse.",
            "Access: none",
            "Google account: not signed in",
        ]
        .join("\n")
    }
}

impl ServerHandler for GatehouseMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(SERVER_NAME, SERVER_VERSION))
            .with_instructions(messages::SERVER_INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items((*self.tools).clone()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tools.iter().find(|t| t.name == name).cloned()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.run_tool(&request.name).map(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_tool_list_parses_as_rmcp_tools() {
        let server = GatehouseMcp::new(Core::new());
        assert_eq!(server.tools.len(), tools::tool_list().len());
    }

    #[test]
    fn status_works_with_no_session() {
        let core = Core::new();
        let server = GatehouseMcp::new(core.clone());
        let result = server.run_tool(tools::names::GATEHOUSE_STATUS).unwrap();
        assert_eq!(result.is_error, Some(false));
        let text = serde_json::to_value(&result.content).unwrap()[0]["text"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(text.starts_with("[Gatehouse] No active profile."), "{text}");
        assert!(core.snapshot().last_call_ms.is_some());
    }

    #[test]
    fn unknown_tool_is_a_protocol_error() {
        let server = GatehouseMcp::new(Core::new());
        assert!(server.run_tool("delete_file").is_err());
    }
}
