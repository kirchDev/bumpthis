//! Read-only MCP tools over newline-delimited JSON-RPC on stdio.

use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

const PROTOCOL_VERSION: &str = "2025-11-25";

/// Inputs to the read-only next_version tool.
pub struct NextRequest {
    pub path: PathBuf,
    pub component: Option<String>,
    pub branch: Option<String>,
    pub line: Option<String>,
}

/// Serve until EOF. The caller supplies the CLI's next-version calculation
/// with its versioned success and failure documents.
pub fn serve(
    input: impl BufRead,
    output: impl Write,
    next_version: impl Fn(PathBuf, Option<String>) -> Result<Value, Value>,
) -> io::Result<()> {
    serve_tool(input, output, next_tool(), |request| {
        next_version(request.path, request.component)
    })
}

/// Serve next_version with explicit maintenance-line selection for detached checkouts.
pub fn serve_with_lines(
    input: impl BufRead,
    output: impl Write,
    next_version: impl Fn(NextRequest) -> Result<Value, Value>,
) -> io::Result<()> {
    let mut tool = next_tool();
    let schema = &mut tool["inputSchema"];
    schema["properties"]["branch"] =
        json!({"type":"string","description":"Source branch name for a detached checkout."});
    schema["properties"]["line"] =
        json!({"type":"string","description":"Explicit maintenance range such as [1.0.0, 2.0.0)."});
    schema["not"] = json!({"required":["branch","line"]});
    serve_tool(input, output, tool, next_version)
}

fn serve_tool(
    mut input: impl BufRead,
    mut output: impl Write,
    tool: Value,
    next_version: impl Fn(NextRequest) -> Result<Value, Value>,
) -> io::Result<()> {
    let mut initialized = false;
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? != 0 {
        let reply = match serde_json::from_slice::<Value>(&line) {
            Ok(message) => handle(&message, &mut initialized, &tool, &next_version),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(reply) = reply {
            serde_json::to_writer(&mut output, &reply)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
        line.clear();
    }
    Ok(())
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code, "message":message}})
}

fn handle(
    message: &Value,
    initialized: &mut bool,
    tool: &Value,
    next_version: &impl Fn(NextRequest) -> Result<Value, Value>,
) -> Option<Value> {
    let id = message.get("id");
    if id.is_some_and(|id| !(id.is_string() || id.is_i64() || id.is_u64())) {
        return Some(error(&Value::Null, -32600, "Invalid request id"));
    }
    let method = message["method"].as_str();
    if message["jsonrpc"] != "2.0"
        || method.is_none()
        || message.get("result").is_some()
        || message.get("error").is_some()
    {
        return Some(error(id.unwrap_or(&Value::Null), -32600, "Invalid Request"));
    }
    let id = id?; // Notifications, including notifications/initialized, have no reply.
    if message
        .get("params")
        .is_some_and(|params| !params.is_object())
    {
        return Some(error(id, -32602, "Expected an object for params"));
    }
    let params = &message["params"];
    let result = match method? {
        "initialize" if !*initialized => {
            let client = &params["clientInfo"];
            let Some(version) = params["protocolVersion"].as_str() else {
                return Some(error(id, -32602, "Expected a protocolVersion string"));
            };
            if !params["capabilities"].is_object()
                || !client["name"].is_string()
                || !client["version"].is_string()
            {
                return Some(error(id, -32602, "Expected capabilities and clientInfo"));
            }
            *initialized = true;
            let version = match version {
                "2025-06-18" => version,
                _ => PROTOCOL_VERSION,
            };
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name":"bumpthis","version":env!("CARGO_PKG_VERSION")}
            })
        }
        "ping" => json!({}),
        _ if !*initialized => return Some(error(id, -32600, "Initialize the session first")),
        "initialize" => return Some(error(id, -32600, "Session already initialized")),
        "tools/list" => json!({"tools": [tool]}),
        "tools/call" => match call(params, tool, next_version) {
            Ok(result) => result,
            Err(reason) => return Some(error(id, -32602, reason)),
        },
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0", "id":id, "result":result}))
}

fn next_tool() -> Value {
    json!({
        "name":"next_version",
        "description":"Predict the next release version from local Git history.",
        "inputSchema":{
            "type":"object", "additionalProperties":false,
            "properties":{
                "path":{"type":"string","description":"Repository directory, relative to the launch directory or absolute."},
                "component":{"type":"string","description":"Name of the configured component to inspect."}
            }
        },
        "annotations":{"readOnlyHint":true}
    })
}

fn call(
    params: &Value,
    tool: &Value,
    next_version: &impl Fn(NextRequest) -> Result<Value, Value>,
) -> Result<Value, &'static str> {
    if params["name"] != "next_version" {
        return Err("Expected tool name next_version");
    }
    let arguments = &params["arguments"];
    if params.get("arguments").is_some() {
        let args = arguments
            .as_object()
            .ok_or("Expected an object for arguments")?;
        if args.iter().any(|(key, value)| {
            tool["inputSchema"]["properties"].get(key).is_none() || !value.is_string()
        }) {
            return Err("Expected string values for the listed next_version arguments");
        }
    }
    if arguments.get("branch").is_some() && arguments.get("line").is_some() {
        return Err("Supply either branch or line.");
    }
    let path = arguments["path"].as_str().unwrap_or(".");
    let component = arguments["component"].as_str().map(str::to_owned);
    let (document, failed) = match next_version(NextRequest {
        path: path.into(),
        component,
        branch: arguments["branch"].as_str().map(str::to_owned),
        line: arguments["line"].as_str().map(str::to_owned),
    }) {
        Ok(document) => (document, false),
        Err(document) => (document, true),
    };
    Ok(json!({
        "content":[{"type":"text","text":document.to_string()}],
        "structuredContent":document,
        "isError":failed
    }))
}
