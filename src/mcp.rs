//! The MCP tools, shared by the HTTP and the stdio server.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{json, Map, Value};

use crate::index::{ContentError, Excerpt, Hit, Index, DUPLICATE_THRESHOLD};
use crate::scopes::ScopeMap;
use crate::service::{Service, State};
use crate::VERSION;

/// Where the tools find the index and the roots they may use.
#[derive(Clone)]
pub enum Source {
    /// Served over HTTP; the scope comes from the request URL.
    Http(Service, Arc<ScopeMap>),
    /// Served over stdio; loaded by the first call, without scopes.
    Stdio(Service, Arc<Vec<PathBuf>>),
}

#[derive(Clone)]
pub struct Tools(pub Source);

/// A result as JSON, and whether it has to be wrapped to become an object.
type Outcome = Result<(Value, bool), String>;

/// A tool: the outer error is for bad arguments, the inner one for a failed call.
type Tool = fn(&Index, &Map<String, Value>, Option<&[PathBuf]>) -> Result<Outcome, String>;

impl Tools {
    fn call(&self, name: &str, args: &Map<String, Value>, query: Option<&str>) -> Outcome {
        let failed = |reason: String| format!("Error calling tool '{name}': {reason}");
        let tool: Tool = match name {
            "search_related" => search_related,
            "check_duplicates" => check_duplicates,
            "get_content" => get_content,
            _ => return Err(format!("Unknown tool: '{name}'")),
        };
        let (service, scope) = match &self.0 {
            Source::Http(service, map) => {
                let roots = map
                    .resolve(query.unwrap_or_default())
                    .map_err(|e| failed(e.token().into()))?;
                (service, Some(roots))
            }
            Source::Stdio(service, roots) => {
                service.load(roots);
                (service, None)
            }
        };
        match service.state() {
            State::Ready(index) => tool(&index, args, scope.as_deref())?.map_err(failed),
            State::Indexing => Err(failed("indexing in progress".into())),
            State::Failed(reason) => Err(failed(reason)),
        }
    }
}

fn invalid(name: &str, expected: &str) -> String {
    format!("Invalid arguments: '{name}' {expected}")
}

fn text<'a>(args: &'a Map<String, Value>, name: &str) -> Result<&'a str, String> {
    args.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(name, "must be a string and is required"))
}

/// An integer. Like Pydantic, this accepts whole numbers in other forms.
fn integer(args: &Map<String, Value>, name: &str, default: i64) -> Result<i64, String> {
    let number = match args.get(name) {
        None => Some(default),
        Some(Value::String(text)) => {
            let text = text.trim();
            text.parse().ok().or_else(|| whole(text.parse().ok()))
        }
        Some(value) => value.as_i64().or_else(|| whole(value.as_f64())),
    };
    number.ok_or_else(|| invalid(name, "must be an integer"))
}

fn whole(number: Option<f64>) -> Option<i64> {
    number
        .filter(|n| n.fract() == 0.0 && n.abs() < 1e15)
        .map(|n| n as i64)
}

/// A truth value, in every form that Pydantic accepts.
fn boolean(args: &Map<String, Value>, name: &str) -> Result<bool, String> {
    match args.get(name) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(Value::Number(n)) if n.as_f64() == Some(1.0) => Ok(true),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => Ok(false),
        Some(Value::String(text)) => match text.to_ascii_lowercase().as_str() {
            "true" | "t" | "yes" | "y" | "on" | "1" => Ok(true),
            "false" | "f" | "no" | "n" | "off" | "0" => Ok(false),
            _ => Err(invalid(name, "must be true or false")),
        },
        Some(_) => Err(invalid(name, "must be true or false")),
    }
}

/// Hits as JSON, in the form both the tools and the REST endpoints use.
pub fn hits_json(hits: &[Hit]) -> Value {
    hits.iter()
        .map(|hit| json!({"path": hit.path, "score": hit.score}))
        .collect()
}

fn search_related(
    index: &Index,
    args: &Map<String, Value>,
    scope: Option<&[PathBuf]>,
) -> Result<Outcome, String> {
    let (query, top_k) = (text(args, "query")?, integer(args, "top_k", 5)?);
    let hits = index.search(query, top_k, scope);
    Ok(hits
        .map(|hits| (hits_json(&hits), true))
        .map_err(|e| format!("{e:#}")))
}

fn check_duplicates(
    index: &Index,
    args: &Map<String, Value>,
    scope: Option<&[PathBuf]>,
) -> Result<Outcome, String> {
    let file = text(args, "file_path")?;
    Ok(
        match index.duplicates(Path::new(file), DUPLICATE_THRESHOLD, scope) {
            Ok(Ok(hits)) => Ok((hits_json(&hits), true)),
            Ok(Err(message)) => Ok((json!({"error": message}), true)),
            Err(e) => Err(format!("{e:#}")),
        },
    )
}

fn get_content(
    index: &Index,
    args: &Map<String, Value>,
    scope: Option<&[PathBuf]>,
) -> Result<Outcome, String> {
    let path = text(args, "path")?;
    let query = match args.get("query") {
        None | Some(Value::Null) => None,
        Some(_) => Some(text(args, "query")?.to_owned()),
    };
    let excerpt = Excerpt {
        snippet: boolean(args, "snippet")?,
        query,
        context_lines: integer(args, "context_lines", 20)?,
    };
    Ok(match index.content(path, &excerpt, scope) {
        Ok(c) => Ok((
            json!({"path": c.path, "content": c.content, "mode": c.mode}),
            false,
        )),
        Err(ContentError::OutsideRoots) => Err("path not in indexed roots".into()),
        Err(ContentError::NotFound) => Err(format!("file not found: {path}")),
        Err(ContentError::Unreadable) => Err("could not read file".into()),
    })
}

/// The tool list. Clients depend on the names, the defaults and the wrapping.
fn tool_list() -> Value {
    let hit = json!({"type": "object", "additionalProperties": {"anyOf": [{"type": "string"}, {"type": "number"}]}});
    let hits = json!({"type": "array", "items": hit});
    let wrapped = |result: Value| json!({"type": "object", "properties": {"result": result}, "required": ["result"], "x-fastmcp-wrap-result": true});
    json!({"tools": [
        {
            "name": "search_related",
            "description": "Search for notes semantically related to the query text.",
            "inputSchema": {
                "type": "object", "additionalProperties": false, "required": ["query"],
                "properties": {
                    "query": {"type": "string", "description": "The text to search for"},
                    "top_k": {"type": "integer", "default": 5, "description": "Number of results to return (default 5)"},
                },
            },
            "outputSchema": wrapped(hits.clone()),
        },
        {
            "name": "check_duplicates",
            "description": "Find notes that are potential duplicates of the given file.",
            "inputSchema": {
                "type": "object", "additionalProperties": false, "required": ["file_path"],
                "properties": {
                    "file_path": {"type": "string", "description": "Path to the file (absolute or relative to content directory)"},
                },
            },
            "outputSchema": wrapped(json!({"anyOf": [hits, {"type": "object", "additionalProperties": {"type": "string"}}]})),
        },
        {
            "name": "get_content",
            "description": "Fetch the content of a file from the indexed vault.",
            "inputSchema": {
                "type": "object", "additionalProperties": false, "required": ["path"],
                "properties": {
                    "path": {"type": "string", "description": "File path (absolute or relative to an indexed root)"},
                    "snippet": {"type": "boolean", "default": false, "description": "If True, return a snippet around the best-matching line instead of the full file"},
                    "query": {"anyOf": [{"type": "string"}, {"type": "null"}], "default": null, "description": "Search string to find the best-matching line (only used when snippet=True)"},
                    "context_lines": {"type": "integer", "default": 20, "description": "Number of lines before and after the match to include (default 20)"},
                },
            },
            "outputSchema": {"type": "object", "additionalProperties": {"type": "string"}},
        },
    ]})
}

/// Turn an outcome into the result object of a tool call.
fn result_json(outcome: Outcome) -> Value {
    match outcome {
        Err(message) => json!({"content": [{"type": "text", "text": message}], "isError": true}),
        Ok((value, wrap)) => {
            let empty = value.as_array().is_some_and(Vec::is_empty);
            let content = if empty {
                json!([])
            } else {
                json!([{"type": "text", "text": value.to_string()}])
            };
            if wrap {
                json!({
                    "_meta": {"fastmcp": {"wrap_result": true}},
                    "content": content, "structuredContent": {"result": value}, "isError": false,
                })
            } else {
                json!({"content": content, "structuredContent": value, "isError": false})
            }
        }
    }
}

fn internal(e: impl std::fmt::Display) -> ErrorData {
    ErrorData::internal_error(e.to_string(), None)
}

impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("semantic-search", VERSION))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        serde_json::from_value(tool_list()).map_err(internal)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let query = context
            .extensions
            .get::<axum::http::request::Parts>()
            .and_then(|parts| parts.uri.query().map(str::to_owned));
        let tools = self.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            tools.call(
                &request.name,
                &request.arguments.unwrap_or_default(),
                query.as_deref(),
            )
        })
        .await
        .map_err(internal)?;
        let result: CallToolResult =
            serde_json::from_value(result_json(outcome)).map_err(internal)?;
        Ok(result.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tool_list_is_valid() {
        let list: ListToolsResult = serde_json::from_value(tool_list()).unwrap();
        assert_eq!(list.tools.len(), 3);
    }

    #[test]
    fn results_look_like_the_python_ones() {
        let empty = result_json(Ok((json!([]), true)));
        assert_eq!(empty["content"], json!([]));
        assert_eq!(empty["structuredContent"], json!({"result": []}));
        let hit = hits_json(&[Hit {
            path: "/a".into(),
            score: 0.5,
        }]);
        assert_eq!(
            result_json(Ok((hit, true)))["content"][0]["text"],
            r#"[{"path":"/a","score":0.5}]"#
        );
        assert_eq!(result_json(Err("x".into()))["isError"], true);
    }
}
