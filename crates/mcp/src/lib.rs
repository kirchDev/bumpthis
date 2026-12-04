//! Read-only MCP tools over newline-delimited JSON-RPC on stdio.

use bumpthis_core::{Diagnostic, Location, output::failure_document};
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
    let next = |request: NextRequest| next_version(request.path, request.component);
    serve_tools(input, output, &[next_tool(&next, false)])
}

/// Serve next_version with explicit maintenance-line selection for detached checkouts.
pub fn serve_with_lines(
    input: impl BufRead,
    output: impl Write,
    next_version: impl Fn(NextRequest) -> Result<Value, Value>,
) -> io::Result<()> {
    serve_tools(input, output, &[next_tool(&next_version, true)])
}

/// Serve the CLI's read-only prediction and explanation tools together.
pub fn serve_with_explain(
    input: impl BufRead,
    output: impl Write,
    next_version: impl Fn(NextRequest) -> Result<Value, Value>,
    explain_bump: impl Fn(PathBuf) -> Result<Value, Value>,
) -> io::Result<()> {
    let explain = |request: NextRequest| explain_bump(request.path);
    let tools = [
        next_tool(&next_version, true),
        Tool {
            definition: tool_definition(
                "explain_bump",
                "Explain the bump and deciding commit from local Git history.",
            ),
            command: "explain",
            run: &explain,
        },
    ];
    serve_tools(input, output, &tools)
}

struct Tool<'a> {
    definition: Value,
    command: &'static str,
    run: &'a dyn Fn(NextRequest) -> Result<Value, Value>,
}

fn serve_tools(
    mut input: impl BufRead,
    mut output: impl Write,
    tools: &[Tool<'_>],
) -> io::Result<()> {
    let mut initialized = false;
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? != 0 {
        let reply = match serde_json::from_slice::<Value>(&line) {
            Ok(message) => handle(&message, &mut initialized, tools),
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

fn handle(message: &Value, initialized: &mut bool, tools: &[Tool<'_>]) -> Option<Value> {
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
        "tools/list" => {
            json!({"tools": tools.iter().map(|tool| &tool.definition).collect::<Vec<_>>()})
        }
        "tools/call" => match call(params, tools) {
            Ok(result) => result,
            Err(reason) => return Some(error(id, -32602, reason)),
        },
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0", "id":id, "result":result}))
}

fn tool_definition(name: &str, description: &str) -> Value {
    json!({
        "name":name,
        "description":description,
        "inputSchema":{
            "type":"object", "additionalProperties":false,
            "properties":{
                "path":{"type":"string","description":"Repository directory, relative to the launch directory or absolute."}
            }
        },
        "annotations":{"readOnlyHint":true}
    })
}

fn next_tool(run: &dyn Fn(NextRequest) -> Result<Value, Value>, with_lines: bool) -> Tool<'_> {
    let mut definition = tool_definition(
        "next_version",
        "Predict the next release version from local Git history.",
    );
    let schema = &mut definition["inputSchema"];
    schema["properties"]["component"] =
        json!({"type":"string","description":"Name of the configured component to inspect."});
    if with_lines {
        schema["properties"]["branch"] =
            json!({"type":"string","description":"Source branch name for a detached checkout."});
        schema["properties"]["line"] = json!({"type":"string","description":"Explicit maintenance range such as [1.0.0, 2.0.0)."});
        schema["not"] = json!({"required":["branch","line"]});
    }
    Tool {
        definition,
        command: "next",
        run,
    }
}

fn call(params: &Value, tools: &[Tool<'_>]) -> Result<Value, &'static str> {
    let name = params["name"].as_str().ok_or("Expected a tool name")?;
    let tool = tools
        .iter()
        .find(|tool| tool.definition["name"] == name)
        .ok_or("Unknown tool name")?;
    let arguments = &params["arguments"];
    if params.get("arguments").is_some() {
        let args = arguments
            .as_object()
            .ok_or("Expected an object for arguments")?;
        let properties = tool.definition["inputSchema"]["properties"]
            .as_object()
            .expect("tool declares its argument properties");
        for (key, value) in args {
            let message = match properties.get(key) {
                Some(_) if value.is_string() => continue,
                Some(_) => format!("Argument {key:?} must be a string."),
                None => format!("Unknown argument {key:?}."),
            };
            return Ok(invalid_arguments(tool.command, name, properties, message));
        }
        if args.contains_key("branch") && args.contains_key("line") {
            return Ok(invalid_arguments(
                tool.command,
                name,
                properties,
                "Supply either branch or line.",
            ));
        }
    }
    let path = arguments["path"].as_str().unwrap_or(".");
    let component = arguments["component"].as_str().map(str::to_owned);
    Ok(tool_result((tool.run)(NextRequest {
        path: path.into(),
        component,
        branch: arguments["branch"].as_str().map(str::to_owned),
        line: arguments["line"].as_str().map(str::to_owned),
    })))
}

fn invalid_arguments(
    command: &str,
    name: &str,
    properties: &serde_json::Map<String, Value>,
    message: impl Into<String>,
) -> Value {
    let keys = properties
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let diagnostic = Diagnostic::new(
        "mcp.invalid_arguments",
        message,
        format!("The accepted string arguments are {keys}."),
    )
    .at(Location::Command(name.into()));
    tool_result(Err(failure_document(command, &diagnostic)))
}

fn tool_result(outcome: Result<Value, Value>) -> Value {
    let (document, failed) = match outcome {
        Ok(document) => (document, false),
        Err(document) => (document, true),
    };
    json!({
        "content":[{"type":"text","text":document.to_string()}],
        "structuredContent":document,
        "isError":failed
    })
}
