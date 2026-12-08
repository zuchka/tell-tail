//! Read-only MCP access to the managed collector. Only this projection crosses the host bridge.
use super::{Paths, response_json, snapshot};
use crate::loopback::collector_json;
use crate::tool_trace::{identity::is_chat_id, model::PanelCall};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ListResourcesResult, ListToolsResult, MetaObject, PaginatedRequestParams,
        ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
        ResourceContents, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
    },
    service::RequestContext,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{io, sync::Arc};

const OPEN_PANEL: &str = "open_tool_activity";
const PANEL_URI: &str = "ui://tell-tail/tool-activity-v2.html";
const FEED_URI: &str = "tell-tail://desktop/recent-calls";
const MIME: &str = "text/html;profile=mcp-app";
const RECENT_CALLS: &str = "tell_tail_recent_calls";

#[derive(Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Scope {
    #[default]
    Chat,
    Desktop,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct FeedArgs {
    scope: Scope,
}

fn live_rows(page: &Value) -> Option<Vec<PanelCall>> {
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

fn activity(paths: &Paths, chat: Option<&str>) -> Value {
    let scope = if chat.is_some() { "chat" } else { "desktop" };
    let empty = |status| json!({"scope":scope,"status":status,"calls":[]});
    let Ok(install) = paths.install() else {
        return empty("offline");
    };
    let Some(source) = snapshot(install.web_port) else {
        return empty("offline");
    };
    let supports_scope = source["panel_scopes"]
        .as_array()
        .is_some_and(|scopes| scopes.iter().any(|v| v == scope));
    let calls = if supports_scope {
        collector_json(
            install.web_port,
            &format!("/api/traces/panel/{scope}"),
            chat,
        )
        .filter(|page| page["scope"] == scope && page["schema_version"] == 1)
        .and_then(|mut page| serde_json::from_value::<Vec<PanelCall>>(page["calls"].take()).ok())
    } else if chat.is_none() {
        // Older collectors can still satisfy an explicit desktop-wide read.
        response_json(install.web_port, "/api/traces/calls").and_then(|page| live_rows(&page))
    } else {
        return empty("upgrade_required");
    };
    match calls {
        Some(calls) => json!({"scope":scope, "status":source["status"], "calls":calls}),
        None => empty("unavailable"),
    }
}

struct Panel(Arc<Paths>);

impl Panel {
    async fn feed(&self, chat: Option<String>) -> Result<Value, ErrorData> {
        let paths = self.0.clone();
        tokio::task::spawn_blocking(move || activity(&paths, chat.as_deref()))
            .await
            .map_err(|_| ErrorData::internal_error("Unable to read the collector", None))
    }
}

impl ServerHandler for Panel {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(Implementation::new(
            "tell-tail-panel",
            env!("CARGO_PKG_VERSION"),
        ))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let schema = json!({"type":"object","properties":{},"additionalProperties":false});
        let tool = |name, description, schema: &Value| {
            Tool::new(name, description, schema.as_object().unwrap().clone())
                .with_annotations(ToolAnnotations::new().read_only(true).open_world(false))
        };
        let open = tool(
            OPEN_PANEL,
            "Open Tell-Tail to see tool results from this Codex chat.",
            &schema,
        )
        .with_title("Tell-Tail")
        .with_meta(MetaObject(
            [
                ("ui".into(), json!({"resourceUri":PANEL_URI})),
                (
                    "openai/ui".into(),
                    json!({"entrypoints":[{"type":"thread"}]}),
                ),
            ]
            .into_iter()
            .collect(),
        ));
        let feed_schema = json!({"type":"object","properties":{"scope":{"type":"string","enum":["chat","desktop"],"default":"chat"}},"additionalProperties":false});
        let refresh = tool(
            RECENT_CALLS,
            "Refresh tool results for the chosen panel scope.",
            &feed_schema,
        )
        .with_meta(MetaObject(
            [("ui".into(), json!({"visibility":["app"]}))]
                .into_iter()
                .collect(),
        ));
        Ok(ListToolsResult::with_all_items(vec![open, refresh]))
    }

    async fn list_resources(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let panel = Resource::new(PANEL_URI, "Tell-Tail").with_mime_type(MIME);
        let feed = Resource::new(FEED_URI, "Recent desktop tool results")
            .with_mime_type("application/json");
        Ok(ListResourcesResult::with_all_items(vec![panel, feed]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if request.uri == FEED_URI {
            let feed = ResourceContents::text(self.feed(None).await?.to_string(), FEED_URI)
                .with_mime_type("application/json");
            return Ok(ReadResourceResult::new(vec![feed]).into());
        }
        if request.uri != PANEL_URI {
            return Err(ErrorData::resource_not_found(
                "Unknown Tell-Tail resource",
                None,
            ));
        }
        // Embed the same local assets without granting the panel any network access.
        let html = include_str!("../../../web/tool-panel.html")
            .replace(
                "/* workspace */",
                include_str!("../../../web/workspace.css"),
            )
            .replace("/* monitor */", include_str!("../../../web/monitor.css"))
            .replace("<!-- mark -->", include_str!("../../../web/logo.svg"))
            .replace(
                "/* time strip */",
                include_str!("../../../web/time-strip.mjs"),
            );
        let panel = ResourceContents::text(html, PANEL_URI)
            .with_mime_type(MIME)
            .with_meta(MetaObject(
                [(
                    "ui".into(),
                    json!({"csp":{"connectDomains":[],"resourceDomains":[]}}),
                )]
                .into_iter()
                .collect(),
            ));
        Ok(ReadResourceResult::new(vec![panel]).into())
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if request.name != OPEN_PANEL && request.name != RECENT_CALLS {
            return Err(ErrorData::invalid_params("Unknown Tell-Tail tool", None));
        }
        let arguments = request.arguments.unwrap_or_default();
        if request.name == OPEN_PANEL {
            if !arguments.is_empty() {
                return Err(ErrorData::invalid_params(
                    "The panel opens without arguments",
                    None,
                ));
            }
            return Ok(CallToolResult::success(vec![ContentBlock::text(
                "Opened Tell-Tail tool activity.",
            )])
            .into());
        }
        let args: FeedArgs = serde_json::from_value(Value::Object(arguments))
            .map_err(|_| ErrorData::invalid_params("Expected a chat or desktop scope", None))?;
        let chat = match args.scope {
            Scope::Desktop => None,
            Scope::Chat => {
                let Some(id) = context
                    .meta
                    .get("threadId")
                    .and_then(Value::as_str)
                    .filter(|id| is_chat_id(id))
                else {
                    return Ok(CallToolResult::structured(
                        json!({"scope":"chat","status":"chat_unavailable","calls":[]}),
                    )
                    .into());
                };
                Some(id.to_owned())
            }
        };
        Ok(CallToolResult::structured(self.feed(chat).await?).into())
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
