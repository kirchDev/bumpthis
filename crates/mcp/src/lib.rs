//! Read-only MCP tools over newline-delimited JSON-RPC on stdio.

//!
//! The CLI uses [`serve_cli`] with a fixed child command for each call.
//! The callback-based `serve*` API remains available for existing library
//! users during the deprecation period. Its removal requires a breaking
//! minor release with migration instructions.

use bumpthis_core::{Diagnostic, Location, output::failure_document};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use zunder_mcp::{
    Effect, JsonTool, Server,
    metadata::{self, valid_client_info, valid_retry_params},
};

const CURRENT_VERSION: &str = "2026-07-28";
const LATEST_LEGACY_VERSION: &str = "2025-11-25";
const JUNE_VERSION: &str = "2025-06-18";
const SUPPORTED_VERSIONS: &[&str] = &[CURRENT_VERSION, LATEST_LEGACY_VERSION, JUNE_VERSION];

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

/// Serve the CLI's read-only catalog. Only the definitions cross into the
/// server. The child validates inputs and executes the selected calculation.
pub fn serve_cli(
    input: impl BufRead,
    output: impl Write + Send,
    tools: &[Tool<'_>],
) -> io::Result<()> {
    let server = Server {
        name: "bumpthis",
        version: env!("CARGO_PKG_VERSION"),
        tools: &[],
    };
    let mut session = server
        .session()
        .strict()
        .private_catalog()
        .compact_metadata();
    for tool in tools {
        session = session.json_tool(JsonTool {
            command: &["__mcp-call"],
            definition: tool.definition.clone(),
            effect: Effect::Local,
        });
    }
    session.serve(input, output)
}

/// Run the typed adapter only in the re-executed child. Keep the public
/// `impact` stdin contract separate from MCP's optional paths selection.
pub fn cli_document(name: &str, input: &str, tools: &[Tool<'_>]) -> Result<Value, Value> {
    let invalid = |message: &str| {
        failure_document(
            "mcp",
            &Diagnostic::new(
                "mcp.invalid_arguments",
                message,
                "Choose a listed tool and supply a JSON object.",
            ),
        )
    };
    let arguments: Value = serde_json::from_str(input).map_err(|_| invalid("Expected JSON."))?;
    call(&json!({"name":name,"arguments":arguments}), tools).map_err(invalid)?
}

/// Serve the supplied read-only tools until EOF.
pub fn serve_tools(
    mut input: impl BufRead,
    mut output: impl Write,
    tools: &[Tool<'_>],
) -> io::Result<()> {
    let mut legacy_initialized = false;
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? != 0 {
        let reply = match serde_json::from_slice::<Value>(&line) {
            Ok(message) => handle(&message, &mut legacy_initialized, tools),
            Err(_) => Some(error(None, -32700, "Parse error")),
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

fn error(id: Option<&Value>, code: i32, message: &str) -> Value {
    let mut reply = json!({"jsonrpc":"2.0", "error":{"code":code, "message":message}});
    if let Some(id) = id {
        reply["id"] = id.clone();
    }
    reply
}

fn server_info() -> Value {
    json!({"name":"bumpthis","version":env!("CARGO_PKG_VERSION")})
}

fn valid_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}

fn handle(message: &Value, legacy_initialized: &mut bool, tools: &[Tool<'_>]) -> Option<Value> {
    let response = message.get("result").is_some() || message.get("error").is_some();
    if response && message.get("method").is_none() {
        return None; // Never answer a response with another response.
    }
    let id = message.get("id");
    if id.is_some_and(|id| !valid_id(id)) {
        return Some(error(None, -32600, "Invalid request id"));
    }
    let method = message["method"].as_str();
    if message["jsonrpc"] != "2.0" || method.is_none() || response {
        return Some(error(id, -32600, "Invalid Request"));
    }
    let request_id = id?; // Notifications never run a handler or receive a reply.
    if message
        .get("params")
        .is_some_and(|params| !params.is_object())
    {
        return Some(error(id, -32602, "Expected an object for params"));
    }
    let params = &message["params"];
    let method = method?;
    let modern = match metadata::request_version(method, params, *legacy_initialized) {
        Ok(None) => false,
        Ok(Some(CURRENT_VERSION)) => true,
        Ok(Some(version)) if SUPPORTED_VERSIONS.contains(&version) => {
            return Some(error(
                id,
                -32602,
                "Use initialize for legacy protocol versions",
            ));
        }
        Ok(Some(requested)) => {
            let mut reply = error(id, -32022, "Unsupported protocol version");
            reply["error"]["data"] = json!({"requested":requested, "supported":SUPPORTED_VERSIONS});
            return Some(reply);
        }
        Err(reason) => return Some(error(id, -32602, reason)),
    };
    let mut result = match method {
        "server/discover" => {
            json!({
                "supportedVersions": SUPPORTED_VERSIONS,
                "capabilities": {"tools": {}}
            })
        }
        "initialize" if !modern => {
            if *legacy_initialized {
                return Some(error(id, -32600, "Session already initialized"));
            }
            let client = &params["clientInfo"];
            let Some(version) = params["protocolVersion"].as_str() else {
                return Some(error(id, -32602, "Expected a protocolVersion string"));
            };
            let version = match version {
                JUNE_VERSION => version,
                _ => LATEST_LEGACY_VERSION,
            };
            if !params["capabilities"].is_object() || !valid_client_info(client, version) {
                return Some(error(id, -32602, "Expected capabilities and clientInfo"));
            }
            *legacy_initialized = true;
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": server_info()
            })
        }
        "ping" if !modern => json!({}),
        "tools/list" => {
            // The whole catalog fits on one page, so no cursor has been issued.
            if modern && params.get("cursor").is_some() {
                return Some(error(id, -32602, "Invalid cursor"));
            }
            json!({"tools": tools.iter().map(|tool| &tool.definition).collect::<Vec<_>>()})
        }
        "tools/call" if modern && !valid_retry_params(params) => {
            return Some(error(id, -32602, "Invalid requestState or inputResponses"));
        }
        "tools/call" => match call(params, tools).map(tool_result) {
            Ok(result) => result,
            Err(reason) => return Some(error(id, -32602, reason)),
        },
        _ => return Some(error(id, -32601, "Method not found")),
    };
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo": server_info()});
        if matches!(method, "server/discover" | "tools/list") {
            result["ttlMs"] = json!(0);
            result["cacheScope"] = json!("private");
        }
    }
    let mut reply = json!({"jsonrpc":"2.0", "id":request_id});
    reply["result"] = result;
    Some(reply)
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

type Document = Result<Value, Value>;

fn call(params: &Value, tools: &[Tool<'_>]) -> Result<Document, &'static str> {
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
    Ok(outcome)
}

fn invalid_arguments(
    command: &str,
    name: &str,
    properties: &serde_json::Map<String, Value>,
    message: impl Into<String>,
) -> Document {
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
    Err(failure_document(command, &diagnostic))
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
