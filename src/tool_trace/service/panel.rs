//! Read-only MCP access to the managed collector. Only this projection crosses the host bridge.
use super::{Paths, response_json, snapshot};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
        ToolAnnotations,
    },
    service::RequestContext,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{io, sync::Arc};

const RECENT_CALLS: &str = "tell_tail_recent_calls";

#[derive(Deserialize, Serialize)]
struct CallRow {
    tool: String,
    status: String,
    completed_ms: Option<i64>,
    received_ms: i64,
    duration_ms: Option<u64>,
    execution_success: Option<bool>,
}

fn live_rows(page: &Value) -> Option<Vec<CallRow>> {
    if page["schema_version"] != 1 {
        return None;
    }
    page["calls"]
        .as_array()?
        .iter()
        .filter(|call| call["historical"] == false)
        .filter(|call| {
            call["tool"]
                .as_str()
                .and_then(|name| name.rsplit("__").next())
                != Some(RECENT_CALLS)
        })
        .take(30)
        .map(|call| serde_json::from_value(call.clone()).ok())
        .collect()
}

fn activity(paths: &Paths) -> Value {
    let offline = json!({"status":"offline", "calls":[]});
    let Ok(install) = paths.install() else {
        return offline;
    };
    let Some(source) = snapshot(install.web_port) else {
        return offline;
    };
    let Some(calls) =
        response_json(install.web_port, "/api/traces/calls").and_then(|page| live_rows(&page))
    else {
        return json!({"status":"unavailable", "calls":[]});
    };
    json!({"status":source["status"], "calls":calls})
}

struct Panel(Arc<Paths>);

impl ServerHandler for Panel {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_server_info(
            Implementation::new("tell-tail-panel", env!("CARGO_PKG_VERSION")),
        )
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let schema = json!({"type":"object","properties":{},"additionalProperties":false});
        let tool = Tool::new(
            RECENT_CALLS,
            "Read recent tool result metadata across local Codex chats.",
            schema.as_object().unwrap().clone(),
        )
        .with_title("Tell-Tail · Desktop activity")
        .with_annotations(ToolAnnotations::new().read_only(true).open_world(false));
        Ok(ListToolsResult::with_all_items(vec![tool]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if request.name != RECENT_CALLS {
            return Err(ErrorData::invalid_params("Unknown Tell-Tail tool", None));
        }
        if request.arguments.is_some_and(|args| !args.is_empty()) {
            return Ok(CallToolResult::error(vec![ContentBlock::text(
                "This tool takes no arguments.",
            )])
            .into());
        }
        let paths = self.0.clone();
        let data = tokio::task::spawn_blocking(move || activity(&paths))
            .await
            .map_err(|_| ErrorData::internal_error("Unable to read the collector", None))?;
        Ok(CallToolResult::structured(data).into())
    }
}

pub(super) fn serve(paths: Paths) -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            Panel(Arc::new(paths))
                .serve(rmcp::transport::stdio())
                .await
                .map_err(io::Error::other)?
                .waiting()
                .await
                .map_err(io::Error::other)?;
            Ok(())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_omits_inspection_and_panel_polling() {
        let mut call = json!({
            "tool":"mcp__example__lookup", "status":"completed", "completed_ms":null,
            "received_ms":321, "duration_ms":null, "execution_success":true, "historical":false,
            "inspection":{"chat":"PRIVATE"}, "execution":"PRIVATE", "id":"PRIVATE"
        });
        let mut calls = vec![call.clone()];
        call["tool"] = json!("mcp__tell-tail__tell_tail_recent_calls");
        calls.push(call.clone());
        call["tool"] = json!("fixture");
        call["historical"] = json!(true);
        calls.push(call);
        let rows = live_rows(&json!({"schema_version":1,"calls":calls})).unwrap();
        assert_eq!(
            serde_json::to_value(rows).unwrap(),
            json!([{
                "tool":"mcp__example__lookup","status":"completed","completed_ms":null,
                "received_ms":321,"duration_ms":null,"execution_success":true
            }])
        );
        assert!(live_rows(&json!({"schema_version":2,"calls":[]})).is_none());
    }
}
