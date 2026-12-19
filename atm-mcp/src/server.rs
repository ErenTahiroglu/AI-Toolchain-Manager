//! The `rmcp` handler. All lifecycle, era negotiation, `server/discover` and dispatch logic stays inside rmcp; this file only lists and
//! calls the four tools and restricts the supported protocol versions.

use crate::supervisor::Supervisor;
use crate::tools::{self, ToolError};
use rmcp::model::{
    CacheScope, CallToolRequestParams, CallToolResponse, CallToolResult, ErrorData as McpError, Implementation, ListToolsResult,
    PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler};
use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// CR-01: a native read that has not answered after this long is answered with `ATM_INTERNAL`. Its worker keeps its permit until the read
/// returns; the watchdog ends the process if the worker passes `Bounds::worker_deadline`.
pub const NATIVE_REQUEST_DEADLINE: Duration = Duration::from_secs(10);

static SUPPORTED: [ProtocolVersion; 3] = [ProtocolVersion::V_2025_06_18, ProtocolVersion::V_2025_11_25, ProtocolVersion::V_2026_07_28];

/// `sup` is `None` only in tests that call the handler without a session; native reads then run inline.
#[derive(Clone, Default)]
pub struct AtmMcp {
    sup: Option<Arc<Supervisor>>,
}

impl AtmMcp {
    pub fn new(sup: Arc<Supervisor>) -> Self {
        AtmMcp { sup: Some(sup) }
    }

    /// Runs one native read on the blocking pool, bounded by the permit count and `NATIVE_REQUEST_DEADLINE`.
    async fn run_native(
        &self,
        work: Box<dyn FnOnce() -> Result<(serde_json::Value, usize), ToolError> + Send>,
    ) -> Result<(serde_json::Value, usize), ToolError> {
        let internal = ToolError { code: "ATM_INTERNAL", field: None };
        let Some(sup) = &self.sup else { return work() };
        // No free worker: answer at once instead of queueing behind a stuck read.
        let Ok(permit) = Arc::clone(&sup.permits).try_acquire_owned() else { return Err(internal) };
        let token = sup.worker_started(Instant::now());
        struct Done(Arc<Supervisor>, u64);
        impl Drop for Done {
            fn drop(&mut self) {
                self.0.worker_finished(self.1);
            }
        }
        let done = Done(Arc::clone(sup), token);
        let handle = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let _done = done;
            work()
        });
        match tokio::time::timeout(NATIVE_REQUEST_DEADLINE, handle).await {
            Ok(Ok(result)) => result,
            _ => Err(internal),
        }
    }
}

fn tool_list() -> Vec<Tool> {
    tools::definitions()
        .into_iter()
        .map(|(name, description, input, output)| {
            let mut tool = Tool::new(name, description, Arc::new(input));
            tool.output_schema = Some(Arc::new(output));
            // Hints are advisory for hosts; they are NOT an operating-system protection.
            tool.annotations = Some(ToolAnnotations::new().read_only(true).destructive(false).idempotent(true).open_world(false));
            tool
        })
        .collect()
}

/// The complete `tools/list` result. Static: it does not depend on the request. Public so that `tests/wire_bounds.rs` measures the
/// exact value the server sends (RT-05).
pub fn list_tools_result() -> ListToolsResult {
    let mut result = ListToolsResult::default().with_ttl_ms(3_600_000).with_cache_scope(CacheScope::Private);
    result.tools = tool_list();
    result
}

fn tool_error(e: ToolError) -> CallToolResult {
    CallToolResult::structured_error(tools::error_value(e))
}

impl ServerHandler for AtmMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(tools::SERVER_NAME, tools::SERVER_VERSION))
            .with_instructions(tools::INSTRUCTIONS)
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(&SUPPORTED)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(list_tools_result())
    }

    async fn call_tool(&self, request: CallToolRequestParams, _context: RequestContext<RoleServer>) -> Result<CallToolResponse, McpError> {
        if request.input_responses.is_some() || request.request_state.is_some() {
            return Err(McpError::invalid_params("Invalid parameters", None));
        }
        #[cfg(feature = "supervised-tests")]
        if let Some(delay) = crate::test_hooks::handler_delay() {
            tokio::time::sleep(delay).await;
        }
        let empty = serde_json::Map::new();
        let args = request.arguments.as_ref().unwrap_or(&empty);
        let result = match tools::plan(&request.name, args) {
            None => return Err(McpError::invalid_params("Unknown tool", None)),
            Some(tools::Plan::Ready(result)) => result,
            Some(tools::Plan::Native(work)) => self.run_native(work).await,
        };
        match result {
            Ok((value, _cap)) => Ok(CallToolResult::structured(value).into()),
            Err(e) => Ok(tool_error(e).into()),
        }
    }
}
