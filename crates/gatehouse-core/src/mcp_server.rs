//! The MCP server Claude talks to, through the sidecar and the socket.
//!
//! The tool list comes from `gatehouse_shared::tools`, the same list the
//! sidecar's fallback serves, so the two can't drift apart.

use gatehouse_shared::{SERVER_NAME, SERVER_VERSION, messages, tools};
use std::sync::{Arc, Mutex};

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};

use crate::gate::{Conn, Gate};

/// One instance per sidecar connection.
#[derive(Clone)]
pub struct GatehouseMcp {
    gate: Arc<Gate>,
    conn: Arc<Mutex<Conn>>,
    tools: Arc<Vec<Tool>>,
}

impl GatehouseMcp {
    pub fn new(gate: Arc<Gate>) -> Self {
        let tools = tools::tool_list()
            .into_iter()
            .map(|v| serde_json::from_value(v).expect("shared tool list must be valid MCP tools"))
            .collect();
        Self {
            gate,
            conn: Arc::new(Mutex::new(Conn::default())),
            tools: Arc::new(tools),
        }
    }

    /// Runs a tool. Results, refusals included, are tool results Claude can
    /// read; only an unknown tool is a protocol error, as rmcp recommends.
    pub async fn run_tool(
        &self,
        name: &str,
        args: Option<JsonObject>,
    ) -> Result<CallToolResult, ErrorData> {
        let args = args.map(serde_json::Value::Object).unwrap_or_default();
        match self.gate.call(&self.conn, name, args).await {
            Some(r) => {
                let content = vec![ContentBlock::text(r.text)];
                Ok(if r.is_error {
                    CallToolResult::error(content)
                } else {
                    CallToolResult::success(content)
                })
            }
            None => Err(ErrorData::invalid_params(
                format!("Unknown tool: {name}"),
                None,
            )),
        }
    }
}

impl ServerHandler for GatehouseMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                // The sidecar sends tools/list_changed after it reconnects,
                // in case the app was upgraded meanwhile.
                .enable_tool_list_changed()
                .build(),
        )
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
        self.run_tool(&request.name, request.arguments)
            .await
            .map(Into::into)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::drive::fake::FakeDrive;
    use crate::profiles::ProfileStore;
    use crate::session::Sessions;
    use crate::state::Core;

    /// A gate over an empty fake Drive, for tests elsewhere too.
    pub(crate) async fn gate(core: Core) -> Arc<Gate> {
        let audit = Arc::new(crate::audit::AuditLog::in_memory(
            core.clone(),
            Arc::new(chrono::Utc::now),
        ));
        let sessions = Arc::new(Sessions::new(core.clone()).with_audit(audit.clone()));
        let profiles = Arc::new(ProfileStore::load(None).await);
        Arc::new(Gate::new(
            core,
            sessions,
            profiles,
            Arc::new(FakeDrive::new()),
            audit,
        ))
    }

    fn text(r: &CallToolResult) -> String {
        serde_json::to_value(&r.content).unwrap()[0]["text"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    async fn shared_tool_list_parses_as_rmcp_tools() {
        let server = GatehouseMcp::new(gate(Core::new()).await);
        assert_eq!(server.tools.len(), tools::tool_list().len());
    }

    #[tokio::test]
    async fn status_works_with_no_session() {
        let core = Core::new();
        let server = GatehouseMcp::new(gate(core.clone()).await);
        let result = server
            .run_tool(tools::names::GATEHOUSE_STATUS, None)
            .await
            .unwrap();
        assert_eq!(result.is_error, Some(false));
        let t = text(&result);
        assert!(t.starts_with("[Gatehouse] No active profile."), "{t}");
        assert!(core.snapshot().last_call_ms.is_some());
        assert!(t.ends_with("Google account: not signed in"), "{t}");
    }

    #[tokio::test]
    async fn refusals_are_tool_errors() {
        let server = GatehouseMcp::new(gate(Core::new()).await);
        let mut args = JsonObject::new();
        args.insert("file_id".into(), "abc".into());
        let result = server
            .run_tool(tools::names::READ_FILE, Some(args))
            .await
            .unwrap();
        assert_eq!(result.is_error, Some(true));
        assert_eq!(text(&result), messages::NO_SESSION);
    }

    #[tokio::test]
    async fn unknown_tool_is_a_protocol_error() {
        let server = GatehouseMcp::new(gate(Core::new()).await);
        assert!(server.run_tool("delete_file", None).await.is_err());
    }
}
