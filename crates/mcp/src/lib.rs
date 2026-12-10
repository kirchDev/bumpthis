//! Read-only MCP tools over newline-delimited JSON-RPC on stdio.

use bumpthis_core::{Diagnostic, Location, output::failure_document};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

const PROTOCOL_VERSION: &str = "2025-11-25";

/// Repository and version-line context shared by the read-only tools.
pub struct RepositoryRequest {
    pub path: PathBuf,
    pub component: Option<String>,
    pub branch: Option<String>,
    pub line: Option<String>,
}

/// Repository context for the next_version tool.
pub type NextRequest = RepositoryRequest;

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
    serve_tools(
        input,
        output,
        &[next_tool(&next_version, true), explain_tool(&explain_bump)],
    )
}

/// Serve prediction, explanation and title linting with the CLI's versioned documents.
pub fn serve_with_lint(
    input: impl BufRead,
    output: impl Write,
    next_version: impl Fn(NextRequest) -> Result<Value, Value>,
    explain_bump: impl Fn(PathBuf) -> Result<Value, Value>,
    lint_title: impl Fn(RepositoryRequest, &str) -> Result<Value, Value>,
) -> io::Result<()> {
    serve_tools(
        input,
        output,
        &[
            next_tool(&next_version, true),
            explain_tool(&explain_bump),
            lint_tool(&lint_title),
        ],
    )
}

/// A hypothetical commit and the repository in which to preview it.
pub struct ImpactRequest {
    pub repository: RepositoryRequest,
    pub message: String,
    pub paths: Option<Vec<PathBuf>>,
}

/// Serve the CLI tools including a read-only preview of a proposed change.
pub fn serve_with_impact(
    input: impl BufRead,
    output: impl Write,
    next_version: impl Fn(NextRequest) -> Result<Value, Value>,
    explain_bump: impl Fn(PathBuf) -> Result<Value, Value>,
    lint_title: impl Fn(RepositoryRequest, &str) -> Result<Value, Value>,
    impact_of_change: impl Fn(ImpactRequest) -> Result<Value, Value>,
) -> io::Result<()> {
    serve_tools(
        input,
        output,
        &[
            next_tool(&next_version, true),
            explain_tool(&explain_bump),
            lint_tool(&lint_title),
            impact_tool(&impact_of_change),
        ],
    )
}

/// Serve the CLI tools including release diagnostics for the selected repository.
pub fn serve_with_doctor(
    input: impl BufRead,
    output: impl Write,
    next_version: impl Fn(NextRequest) -> Result<Value, Value>,
    explain_bump: impl Fn(PathBuf) -> Result<Value, Value>,
    lint_title: impl Fn(RepositoryRequest, &str) -> Result<Value, Value>,
    impact_of_change: impl Fn(ImpactRequest) -> Result<Value, Value>,
    doctor: impl Fn(RepositoryRequest) -> Result<Value, Value>,
) -> io::Result<()> {
    serve_tools(
        input,
        output,
        &[
            next_tool(&next_version, true),
            explain_tool(&explain_bump),
            lint_tool(&lint_title),
            impact_tool(&impact_of_change),
            doctor_tool(&doctor),
        ],
    )
}

/// Register release diagnostics for the selected repository.
pub fn doctor_tool(run: &dyn Fn(RepositoryRequest) -> Result<Value, Value>) -> Tool<'_> {
    Tool {
        definition: tool_definition(
            "doctor",
            "Diagnose release issues in a local repository and suggest fixes.",
        ),
        command: "doctor",
        run: Handler::Repository(run),
    }
}

/// Register the CLI's component listing for an optional repository path.
pub fn list_components_tool(run: &dyn Fn(PathBuf) -> Result<Value, Value>) -> Tool<'_> {
    Tool {
        definition: tool_definition(
            "list_components",
            "List each component's current version, next version and bump kind.",
        ),
        command: "components",
        run: Handler::Path(run),
    }
}

/// Register a preview of the pending release notes for an optional repository path.
pub fn preview_changelog_tool(run: &dyn Fn(RepositoryRequest) -> Result<Value, Value>) -> Tool<'_> {
    Tool {
        definition: tool_definition(
            "preview_changelog",
            "Preview the pending release notes as Markdown and ordered changelog entries.",
        ),
        command: "changelog",
        run: Handler::Repository(run),
    }
}

/// Register a hypothetical change preview.
pub fn impact_tool(run: &dyn Fn(ImpactRequest) -> Result<Value, Value>) -> Tool<'_> {
    let mut definition = repository_tool_definition(
        "impact_of_change",
        "Predict each affected component's next version before and after a proposed commit.",
        true,
    );
    let schema = &mut definition["inputSchema"];
    schema["properties"]["message"] =
        json!({"type":"string","description":"Proposed PR title or complete commit message."});
    schema["properties"]["paths"] = json!({"type":"array","items":{"type":"string"},"description":"Changed paths relative to the repository root. Returns every affected component."});
    schema["required"] = json!(["message"]);
    Tool {
        definition,
        command: "impact",
        run: Handler::Impact(run),
    }
}

/// Register title linting against repository rules.
pub fn lint_tool(run: &dyn Fn(RepositoryRequest, &str) -> Result<Value, Value>) -> Tool<'_> {
    let mut definition = repository_tool_definition(
        "lint_title",
        "Check a PR title or full commit message and report its prospective bump.",
        true,
    );
    let schema = &mut definition["inputSchema"];
    schema["properties"]["title"] = json!({"type":"string","description":"PR title or complete commit message, including any body and footers."});
    schema["required"] = json!(["title"]);
    Tool {
        definition,
        command: "lint",
        run: Handler::Lint(run),
    }
}

pub struct BuildRequest {
    pub repository: RepositoryRequest,
    pub prerelease: Option<bumpthis_core::BuildChannel>,
    pub date: Option<bumpthis_core::UtcDate>,
}

/// Register next_version with calendar and pre-release build options.
pub fn next_build_tool(run: &dyn Fn(BuildRequest) -> Result<Value, Value>) -> Tool<'_> {
    build_tool(next_definition(true), "next", run)
}

/// Register release diagnostics with the same build options as next_version.
pub fn doctor_build_tool(run: &dyn Fn(BuildRequest) -> Result<Value, Value>) -> Tool<'_> {
    build_tool(
        repository_tool_definition(
            "doctor",
            "Diagnose release issues in a local repository and suggest fixes.",
            true,
        ),
        "doctor",
        run,
    )
}

/// Register the release explanation with calendar and pre-release build options.
pub fn explain_build_tool(run: &dyn Fn(BuildRequest) -> Result<Value, Value>) -> Tool<'_> {
    build_tool(
        repository_tool_definition(
            "explain_bump",
            "Explain the next release version and the commits that decide it.",
            true,
        ),
        "explain",
        run,
    )
}

fn build_tool<'a>(
    mut definition: Value,
    command: &'static str,
    run: &'a dyn Fn(BuildRequest) -> Result<Value, Value>,
) -> Tool<'a> {
    let properties = &mut definition["inputSchema"]["properties"];
    properties["prerelease"] = json!({"type":"string","description":"Candidate channel such as rc or beta, or nightly or snapshot."});
    properties["date"] =
        json!({"type":"string","description":"Explicit UTC date in YYYY-MM-DD format."});
    Tool {
        definition,
        command,
        run: Handler::Build(run),
    }
}

enum Handler<'a> {
    Build(&'a dyn Fn(BuildRequest) -> Result<Value, Value>),
    Impact(&'a dyn Fn(ImpactRequest) -> Result<Value, Value>),
    Repository(&'a dyn Fn(RepositoryRequest) -> Result<Value, Value>),
    Path(&'a dyn Fn(PathBuf) -> Result<Value, Value>),
    Lint(&'a dyn Fn(RepositoryRequest, &str) -> Result<Value, Value>),
}

/// A tool definition paired with its validated argument handler.
pub struct Tool<'a> {
    definition: Value,
    command: &'static str,
    run: Handler<'a>,
}

/// Register a release bump explanation.
pub fn explain_tool(run: &dyn Fn(PathBuf) -> Result<Value, Value>) -> Tool<'_> {
    Tool {
        definition: tool_definition(
            "explain_bump",
            "Explain the bump and deciding commit from local Git history.",
        ),
        command: "explain",
        run: Handler::Path(run),
    }
}

/// Serve the supplied read-only tools until EOF.
pub fn serve_tools(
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

fn repository_tool_definition(name: &str, description: &str, with_lines: bool) -> Value {
    let mut definition = tool_definition(name, description);
    let schema = &mut definition["inputSchema"];
    schema["properties"]["component"] =
        json!({"type":"string","description":"Name of the configured component to inspect."});
    if with_lines {
        schema["properties"]["branch"] =
            json!({"type":"string","description":"Source branch name for a detached checkout."});
        schema["properties"]["line"] = json!({"type":"string","description":"Explicit maintenance range such as [1.0.0, 2.0.0)."});
        schema["not"] = json!({"required":["branch","line"]});
    }
    definition
}

/// Register a version prediction, optionally accepting maintenance-line arguments.
pub fn next_tool(run: &dyn Fn(NextRequest) -> Result<Value, Value>, with_lines: bool) -> Tool<'_> {
    Tool {
        definition: next_definition(with_lines),
        command: "next",
        run: Handler::Repository(run),
    }
}

fn next_definition(with_lines: bool) -> Value {
    repository_tool_definition(
        "next_version",
        "Predict the next release version from local Git history.",
        with_lines,
    )
}

fn call(params: &Value, tools: &[Tool<'_>]) -> Result<Value, &'static str> {
    let name = params["name"].as_str().ok_or("Expected a tool name")?;
    let tool = tools
        .iter()
        .find(|tool| tool.definition["name"] == name)
        .ok_or("Unknown tool name")?;
    let arguments = &params["arguments"];
    let properties = tool.definition["inputSchema"]["properties"]
        .as_object()
        .expect("tool declares its argument properties");
    if params.get("arguments").is_some() {
        let args = arguments
            .as_object()
            .ok_or("Expected an object for arguments")?;
        for (key, value) in args {
            let message = match properties.get(key) {
                Some(schema) if schema["type"] == "array" => {
                    if value
                        .as_array()
                        .is_some_and(|items| items.iter().all(Value::is_string))
                    {
                        continue;
                    }
                    format!("Argument {key:?} must be an array of strings.")
                }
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
    if let Some(required) = tool.definition["inputSchema"]["required"].as_array() {
        for key in required.iter().filter_map(Value::as_str) {
            if arguments.get(key).is_none() {
                return Ok(invalid_arguments(
                    tool.command,
                    name,
                    properties,
                    format!("Supply the required {key} argument."),
                ));
            }
        }
    }
    let path = arguments["path"].as_str().unwrap_or(".");
    let component = arguments["component"].as_str().map(str::to_owned);
    let request = RepositoryRequest {
        path: path.into(),
        component,
        branch: arguments["branch"].as_str().map(str::to_owned),
        line: arguments["line"].as_str().map(str::to_owned),
    };
    let outcome = match tool.run {
        Handler::Build(run) => {
            let channel = arguments["prerelease"].as_str().map(str::parse).transpose();
            let date = arguments["date"].as_str().map(str::parse).transpose();
            match (channel, date) {
                (Ok(prerelease), Ok(date)) => run(BuildRequest {
                    repository: request,
                    prerelease,
                    date,
                }),
                (Err(reason), _) => {
                    return Ok(invalid_arguments(
                        tool.command,
                        name,
                        properties,
                        format!("prerelease: {reason}"),
                    ));
                }
                (_, Err(reason)) => {
                    return Ok(invalid_arguments(
                        tool.command,
                        name,
                        properties,
                        format!("date: {reason}"),
                    ));
                }
            }
        }
        Handler::Repository(run) => run(request),
        Handler::Path(run) => run(request.path),
        Handler::Lint(lint) => lint(
            request,
            arguments["title"].as_str().expect("validated title"),
        ),
        Handler::Impact(run) => run(ImpactRequest {
            repository: request,
            message: arguments["message"]
                .as_str()
                .expect("validated message")
                .to_owned(),
            paths: arguments["paths"].as_array().map(|items| {
                items
                    .iter()
                    .map(|item| PathBuf::from(item.as_str().expect("validated path")))
                    .collect()
            }),
        }),
    };
    Ok(tool_result(outcome))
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
        format!("The accepted arguments are {keys}."),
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
