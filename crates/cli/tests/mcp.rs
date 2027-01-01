#[path = "support/commit_rules.rs"]
mod commit_rules;
mod support;

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use support::Repo;

struct Client {
    child: Child,
    next_id: u64,
    replies: BufReader<ChildStdout>,
}

impl Client {
    fn launch(repo: &Repo) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .args(["mcp", "--json"])
            .current_dir(&repo.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let replies = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            replies,
            next_id: 0,
        }
    }

    fn send(&mut self, message: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{message}").unwrap();
    }

    fn reply(&mut self) -> Value {
        let mut line = String::new();
        assert_ne!(
            self.replies.read_line(&mut line).unwrap(),
            0,
            "server exited"
        );
        serde_json::from_str(&line).unwrap()
    }

    fn initialize(&mut self, version: &str) -> Value {
        self.send(json!({"jsonrpc":"2.0","id":"hello","method":"initialize","params":{
            "protocolVersion":version, "capabilities":{}, "clientInfo":{"name":"client","version":"1"}
        }}));
        let reply = self.reply();
        assert_eq!(reply["jsonrpc"], "2.0");
        assert_eq!(reply["id"], "hello");
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        reply["result"].clone()
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        self.send(json!({"jsonrpc":"2.0", "id":self.next_id, "method":method, "params":params}));
        let reply = self.reply();
        assert_eq!(reply["id"], self.next_id);
        reply
    }

    fn modern(&mut self, method: &str, mut params: Value) -> Value {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion":"2026-07-28",
            "io.modelcontextprotocol/clientCapabilities":{}
        });
        self.request(method, params)
    }

    fn next(&mut self, arguments: Value) -> Value {
        self.request(
            "tools/call",
            json!({"name":"next_version","arguments":arguments}),
        )
    }

    fn disconnect(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
        assert_eq!(self.replies.lines().count(), 0);
    }
}

#[test]
fn preview_changelog_matches_cli_for_pending_and_quiet_repositories() {
    let launch = Repo::new();
    launch.commit("chore: base");
    launch.git(&["tag", "v1.0.0"]);
    let target = Repo::new();
    commit_rules::configure(&target);
    target.commit("fix(api): reject empty input");
    target.commit("SEARCH+ enable");

    let mut client = Client::launch(&launch);
    client.initialize("2025-11-25");
    let listed = client.request("tools/list", json!({}));
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "preview_changelog")
        .expect("preview_changelog is listed");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    assert_eq!(tool["inputSchema"]["properties"]["path"]["type"], "string");

    for (arguments, repo, entries) in [
        (json!({}), &launch, 0),
        (json!({"path": target.0}), &target, 2),
    ] {
        let cli = repo.run("changelog", &["--json"]);
        let plain = repo.run("changelog", &[]);
        assert!(cli.status.success() && plain.status.success());
        let expected: Value = serde_json::from_slice(&cli.stdout).unwrap();
        let reply = client.request(
            "tools/call",
            json!({"name":"preview_changelog","arguments":arguments}),
        );
        let result = &reply["result"];
        assert_eq!(result["isError"], false, "{reply}");
        let document = &result["structuredContent"];
        assert_eq!(*document, expected);
        assert_eq!(
            document["data"]["entries"].as_array().unwrap().len(),
            entries
        );
        assert_eq!(
            document["data"]["markdown"],
            String::from_utf8(plain.stdout).unwrap()
        );
        assert_eq!(
            result["content"],
            json!([{"type":"text","text":expected.to_string()}])
        );
    }
    client.disconnect();
}

#[test]
fn handshake_negotiates_tools_and_eof_stops_the_server() {
    let repo = Repo::new();
    for (requested, expected) in [
        ("2025-06-18", "2025-06-18"),
        ("2025-11-25", "2025-11-25"),
        ("2026-07-28", "2025-11-25"),
        ("future", "2025-11-25"),
    ] {
        let mut client = Client::launch(&repo);
        let info = client.initialize(requested);
        assert_eq!(info["protocolVersion"], expected);
        assert_eq!(info["serverInfo"]["name"], "bumpthis");
        assert_eq!(info["capabilities"], json!({"tools":{}}));
        assert!(info.get("resultType").is_none());
        assert_eq!(client.request("ping", json!({}))["result"], json!({}));
        client.disconnect();
    }
}

#[test]
fn modern_discovery_and_tool_diagnostics_share_the_same_stdio_stream() {
    let repo = Repo::new();
    let mut client = Client::launch(&repo);
    let discovery = client.modern("server/discover", json!({}));
    let info = &discovery["result"];
    assert_eq!(info["capabilities"], json!({"tools":{}}));
    assert_eq!(
        info["supportedVersions"],
        json!(["2026-07-28", "2025-11-25", "2025-06-18"])
    );
    client.send(
        json!({"jsonrpc":"2.0", "method":"notifications/cancelled", "params":{"requestId":1}}),
    );
    assert_eq!(client.modern("ping", json!({}))["error"]["code"], -32601);
    let listed = client.modern("tools/list", json!({}));
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 7);
    assert!(
        tools
            .iter()
            .all(|tool| tool["annotations"]["readOnlyHint"] == true)
    );
    assert_eq!(listed["result"]["_meta"], info["_meta"]);

    let invalid = client.modern(
        "tools/call",
        json!({"name":"next_version","arguments":{"path":false}}),
    );
    let result = &invalid["result"];
    assert_eq!(result["_meta"], info["_meta"]);
    assert_eq!(result["resultType"], "complete");
    assert_eq!(result["isError"], true);
    let document = &result["structuredContent"];
    assert_eq!(document["error"]["code"], "mcp.invalid_arguments");
    assert_eq!(
        result["content"],
        json!([{"type":"text","text":document.to_string()}])
    );
    client.disconnect();
}

#[test]
fn modern_calls_work_without_discovery_and_preserve_cli_success_and_failure_documents() {
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v1.2.3"]);
    repo.commit("fix: restore search");
    let refs = repo.git(&["show-ref"]);
    let mut client = Client::launch(&repo);
    for (arguments, args, failed) in [
        (json!({}), vec!["--json"], false),
        (
            json!({"path":"missing"}),
            vec!["--path", "missing", "--json"],
            true,
        ),
    ] {
        let reply = client.modern(
            "tools/call",
            json!({
                "name":"next_version", "arguments":arguments
            }),
        );
        let result = &reply["result"];
        assert_eq!(result["resultType"], "complete", "{reply}");
        assert_eq!(
            result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
            "bumpthis"
        );
        assert!(result.get("cacheScope").is_none());
        assert!(result.get("ttlMs").is_none());
        assert_eq!(result["isError"], failed);
        let cli = repo.run("next", &args);
        assert_eq!(cli.status.success(), !failed);
        let expected = serde_json::from_slice::<Value>(&cli.stdout).unwrap();
        assert_eq!(result["structuredContent"], expected);
        assert_eq!(
            result["content"],
            json!([{"type":"text","text":expected.to_string()}])
        );
    }
    assert_eq!(repo.git(&["show-ref"]), refs);
    assert!(repo.git(&["status", "--porcelain"]).is_empty());
    client.disconnect();
}

#[test]
fn list_components_matches_cli_for_the_launch_and_selected_repositories() {
    let launch = Repo::new();
    launch.commit("fix: initial release");
    let target = Repo::new();
    std::fs::write(
        target.0.join("bumpthis.toml"),
        "[components.api]\n[components.web]",
    )
    .unwrap();
    target.git(&["add", "."]);
    target.commit("chore: configure");
    for tag in ["api-v1.2.0", "web-v2.0.0"] {
        target.git(&["tag", tag]);
    }
    std::fs::create_dir(target.0.join("api")).unwrap();
    for path in ["api/search", "readme"] {
        std::fs::write(target.0.join(path), "new").unwrap();
    }
    target.git(&["add", "."]);
    target.commit("feat: extend search");

    let mut client = Client::launch(&launch);
    client.initialize("2025-11-25");
    let listed = client.request("tools/list", json!({}));
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "list_components")
        .expect("list_components is listed");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    assert_eq!(tool["inputSchema"]["properties"]["path"]["type"], "string");

    for (path, success) in [
        (None, true),
        (target.0.to_str(), true),
        (Some("missing"), false),
    ] {
        let mut args = vec!["--json"];
        let mut arguments = json!({});
        if let Some(path) = path {
            args.extend(["--path", path]);
            arguments["path"] = json!(path);
        }
        let cli = launch.run("components", &args);
        assert_eq!(cli.status.success(), success, "{cli:?}");
        let expected: Value = serde_json::from_slice(&cli.stdout).unwrap();
        let reply = client.request(
            "tools/call",
            json!({"name":"list_components","arguments":arguments}),
        );
        let result = &reply["result"];
        assert_eq!(result["isError"], !success, "{reply}");
        assert_eq!(result["structuredContent"], expected);
        assert_eq!(
            result["content"],
            json!([{"type":"text","text":expected.to_string()}])
        );
    }
    client.disconnect();
}

#[test]
fn listed_tool_predicts_from_the_selected_repository_on_each_call() {
    let launch = Repo::new();
    launch.commit("chore: base");
    launch.git(&["tag", "v2.1.0"]);
    let target = Repo::new();
    let nested = target.0.join("nested");
    std::fs::create_dir(&nested).unwrap();
    target.commit("chore: base");
    target.git(&["tag", "v3.0.0"]);
    target.commit("feat: add search");
    let relative = std::path::Path::new("..")
        .join(target.0.file_name().unwrap())
        .join("nested");

    let mut client = Client::launch(&launch);
    client.initialize("2025-11-25");
    let tools = client.request("tools/list", json!({}));
    let tool = &tools["result"]["tools"][0];
    assert_eq!(tool["name"], "next_version");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    for argument in ["path", "component"] {
        assert_eq!(
            tool["inputSchema"]["properties"][argument]["type"],
            "string"
        );
    }

    let refs = target.git(&["show-ref"]);
    for (arguments, current, version, bump) in [
        (json!({}), "2.1.0", None, "none"),
        (json!({"path":relative}), "3.0.0", Some("3.1.0"), "minor"),
        (json!({"path":nested}), "3.0.0", Some("3.1.0"), "minor"),
    ] {
        let mut cli_args = vec!["--json"];
        if let Some(path) = arguments["path"].as_str() {
            cli_args.extend(["--path", path]);
        }
        let cli = launch.run("next", &cli_args);
        assert!(cli.status.success());
        let reply = client.next(arguments);
        let result = &reply["result"];
        let document = &result["structuredContent"];
        assert_eq!(
            *document,
            serde_json::from_slice::<Value>(&cli.stdout).unwrap()
        );
        assert_eq!(document["schemaVersion"], 1, "{reply}");
        assert_eq!(document["command"], "next");
        assert_eq!(document["ok"], true);
        let data = &document["data"];
        assert_eq!(data["pending"], version.is_some());
        assert_eq!(data["currentVersion"], current);
        assert_eq!(data.get("nextVersion"), Some(&json!(version)));
        assert_eq!(data["bump"], bump);
        assert_eq!(
            serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap(),
            *document
        );
    }
    assert_eq!(target.git(&["show-ref"]), refs);
    assert!(target.git(&["status", "--porcelain"]).is_empty());
    launch.commit("fix: repair search");
    assert_eq!(
        client.next(json!({}))["result"]["structuredContent"]["data"]["nextVersion"],
        "2.1.1"
    );
    client.disconnect();
}

#[test]
fn explain_bump_reports_skipped_dependency_updates_in_cli_and_mcp() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[dependency-updates]\nexclude = ['starters/*/package.json']",
    )
    .unwrap();
    std::fs::write(
        repo.0.join("package.json"),
        r#"{"name":"widget","version":"1.0.0"}"#,
    )
    .unwrap();
    std::fs::create_dir_all(repo.0.join("starters/default")).unwrap();
    std::fs::write(
        repo.0.join("starters/default/package.json"),
        r#"{"dependencies":{"widget":"^1.0.0"}}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "v1.0.0"]);
    repo.commit("fix: update widget");

    let text = repo.run("explain", &[]);
    assert!(text.status.success(), "{text:?}");
    assert!(String::from_utf8_lossy(&text.stdout).contains(
        "Skip dependency rewrite in 'starters/default/package.json' (matches dependency-updates.exclude pattern 'starters/*/package.json')"
    ));

    let cli = repo.run("explain", &["--json"]);
    assert!(cli.status.success(), "{cli:?}");
    let doc: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(
        doc["data"]["skippedDependencyUpdates"],
        json!([{"path":"starters/default/package.json","pattern":"starters/*/package.json"}])
    );
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    let reply = client.request("tools/call", json!({"name":"explain_bump","arguments":{}}));
    assert_eq!(reply["result"]["structuredContent"], doc);
    client.disconnect();
}

#[test]
fn explain_bump_matches_cli_for_ties_reverts_and_repository_paths() {
    let launch = Repo::new();
    launch.commit("chore: base");
    launch.git(&["tag", "v2.0.0"]);
    let target = Repo::new();
    target.commit("chore: base");
    target.git(&["tag", "v1.0.0"]);
    target.commit("feat!: removed API");
    let cancelled = target.git(&["rev-parse", "HEAD"]);
    target.commit("feat: first surviving feature");
    let deciding = target.git(&["rev-parse", "HEAD"]);
    target.commit("feat: second surviving feature");
    target.commit(&format!("revert: {cancelled}"));

    let mut client = Client::launch(&launch);
    client.initialize("2025-11-25");
    let listed = client.request("tools/list", json!({}));
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "explain_bump")
        .expect("explain_bump is listed");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    assert_eq!(tool["inputSchema"]["properties"]["path"]["type"], "string");

    for (arguments, args, success, expected_id) in [
        (json!({}), vec!["--json"], true, Value::Null),
        (
            json!({"path":target.0}),
            vec!["--json", "--path", target.0.to_str().unwrap()],
            true,
            json!(deciding),
        ),
        (
            json!({"path":"missing"}),
            vec!["--json", "--path", "missing"],
            false,
            Value::Null,
        ),
    ] {
        let cli = launch.run("explain", &args);
        assert_eq!(cli.status.success(), success, "{cli:?}");
        let reply = client.request(
            "tools/call",
            json!({"name":"explain_bump", "arguments":arguments}),
        );
        let result = &reply["result"];
        assert_eq!(result["isError"], !success, "{reply}");
        let doc = &result["structuredContent"];
        assert_eq!(*doc, serde_json::from_slice::<Value>(&cli.stdout).unwrap());
        assert_eq!(
            result["content"],
            json!([{"type":"text","text":doc.to_string()}])
        );
        if success {
            assert_eq!(doc["data"].get("decidingCommit"), Some(&expected_id));
        }
        if !expected_id.is_null() {
            assert_eq!(doc["data"]["commits"][0]["id"], cancelled);
            assert_eq!(doc["data"]["commits"][0]["rule"], "cancelled by revert");
        }
    }
    client.disconnect();
}

#[test]
fn doctor_matches_cli_for_healthy_repositories_findings_and_errors() {
    let launch = Repo::new();
    launch.commit("chore: initialize");
    let target = Repo::new();
    std::fs::write(
        target.0.join("package.json"),
        r#"{"name":"test","version":"0.1.1"}"#,
    )
    .unwrap();
    target.git(&["add", "package.json"]);
    target.commit("chore: initialize");
    target.git(&["tag", "v0.1.0"]);

    let mut client = Client::launch(&launch);
    client.initialize("2025-11-25");
    let listed = client.request("tools/list", json!({}));
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "doctor")
        .expect("doctor is listed");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    assert_eq!(tool["inputSchema"]["properties"]["path"]["type"], "string");

    for (path, status) in [(None, 0), (target.0.to_str(), 1), (Some("missing"), 2)] {
        let mut args = vec!["--json"];
        let mut arguments = json!({});
        if let Some(path) = path {
            args.extend(["--path", path]);
            arguments["path"] = json!(path);
        }
        let cli = launch.run("doctor", &args);
        assert_eq!(cli.status.code(), Some(status), "{cli:?}");
        let expected: Value = serde_json::from_slice(&cli.stdout).unwrap();
        let reply = client.request("tools/call", json!({"name":"doctor","arguments":arguments}));
        let result = &reply["result"];
        assert_eq!(result["structuredContent"], expected, "{reply}");
        assert_eq!(result["isError"], status == 2);
        assert_eq!(
            result["content"],
            json!([{"type":"text","text":expected.to_string()}])
        );
    }
    client.disconnect();
}

#[test]
fn malformed_messages_are_protocol_errors_and_leave_the_session_usable() {
    let repo = Repo::new();
    let mut client = Client::launch(&repo);
    writeln!(client.child.stdin.as_mut().unwrap(), "{{").unwrap();
    let parse_error = client.reply();
    assert!(parse_error.get("id").is_none());
    assert_eq!(parse_error["error"]["code"], -32700);
    for (method, params, code) in [
        (
            "initialize",
            json!({"protocolVersion":"2025-11-25"}),
            -32602,
        ),
        ("tools/list", json!({}), -32602),
    ] {
        assert_eq!(client.request(method, params)["error"]["code"], code);
    }

    client.initialize("2025-11-25");
    for (method, params, code) in [
        ("unknown", json!({}), -32601),
        ("tools/list", json!([]), -32602),
        ("tools/call", json!([]), -32602),
        ("tools/call", json!({}), -32602),
        ("tools/call", json!({"name":"missing"}), -32602),
        (
            "tools/call",
            json!({"name":"next_version","arguments":[]}),
            -32602,
        ),
    ] {
        let reply = client.request(method, params);
        assert_eq!(reply["error"]["code"], code, "{reply}");
        assert!(reply.get("result").is_none());
    }
    assert!(client.request("ping", json!({}))["result"].is_object());
    client.disconnect();
}

#[test]
fn invalid_tool_arguments_return_actionable_diagnostics() {
    let repo = Repo::new();
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    for (arguments, key) in [
        (json!({"typo":1}), "typo"),
        (json!({"component":3}), "component"),
        (json!({"path":null}), "path"),
        (json!({"branch":false}), "branch"),
        (json!({"line":3}), "line"),
        (
            json!({"branch":"release/1.x","line":"[1.0.0,2.0.0)"}),
            "branch",
        ),
    ] {
        let reply = client.next(arguments);
        assert!(reply.get("error").is_none(), "{reply}");
        let result = &reply["result"];
        assert_eq!(result["isError"], true);
        let document = &result["structuredContent"];
        assert_eq!(
            result["content"],
            json!([{"type":"text","text":document.to_string()}])
        );
        assert_eq!(document["schemaVersion"], 1);
        assert_eq!(document["command"], "next");
        assert_eq!(document["ok"], false);
        let diagnostic = &document["error"];
        assert_eq!(diagnostic["code"], "mcp.invalid_arguments");
        assert!(diagnostic["message"].as_str().unwrap().contains(key));
        let suggestion = diagnostic["suggestion"].as_str().unwrap();
        for accepted in ["path", "component", "branch", "line"] {
            assert!(suggestion.contains(accepted), "{suggestion}");
        }
        assert_eq!(
            diagnostic["location"],
            json!({"kind":"command","value":"next_version"})
        );
    }
    client.disconnect();
}

#[test]
fn selected_components_match_next_json_for_pending_and_unchanged_releases() {
    let launch = Repo::new();
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\npath='packages/api'\ntag-template='api/{version}'\n[components.web]",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: configure components");
    repo.git(&["tag", "api/1.2.3"]);
    repo.git(&["tag", "web-v4.0.0"]);
    std::fs::create_dir_all(repo.0.join("packages/api")).unwrap();
    std::fs::write(repo.0.join("packages/api/endpoint"), "search").unwrap();
    repo.git(&["add", "packages/api"]);
    repo.commit("feat: add search endpoint");

    let mut client = Client::launch(&launch);
    client.initialize("2025-11-25");
    for (component, current, next, bump) in [
        ("api", "1.2.3", Some("1.3.0"), "minor"),
        ("web", "4.0.0", None, "none"),
    ] {
        let reply = client.next(json!({"path":repo.0, "component":component}));
        let result = &reply["result"];
        assert_eq!(result["isError"], false, "{reply}");
        let document = &result["structuredContent"];
        let cli = launch.run(
            "next",
            &[
                "--path",
                repo.0.to_str().unwrap(),
                "--component",
                component,
                "--json",
            ],
        );
        assert!(cli.status.success(), "{cli:?}");
        assert_eq!(
            *document,
            serde_json::from_slice::<Value>(&cli.stdout).unwrap()
        );
        let data = &document["data"];
        assert_eq!(data["currentVersion"], current);
        assert_eq!(data.get("nextVersion"), Some(&json!(next)));
        assert_eq!(data["pending"], next.is_some());
        assert_eq!(data["bump"], bump);
    }
    client.disconnect();
}

#[test]
fn component_selection_and_tool_errors_preserve_cli_diagnostics() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.api]\n[components.web]",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    repo.git(&["tag", "api-v4.2.0"]);
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    let selected = client.next(json!({"component":"api"}));
    assert_eq!(
        selected["result"]["structuredContent"]["data"]["currentVersion"],
        "4.2.0"
    );
    for (arguments, args, code) in [
        (json!({}), vec![], "cli.component_required"),
        (
            json!({"component":"nope"}),
            vec!["--component", "nope"],
            "cli.unknown_component",
        ),
        (
            json!({"path":"missing"}),
            vec!["--path", "missing"],
            "git.cannot_run",
        ),
    ] {
        let reply = client.next(arguments);
        assert!(reply.get("error").is_none(), "{reply}");
        assert_eq!(reply["result"]["isError"], true);
        let document = &reply["result"]["structuredContent"];
        assert_eq!(document["error"]["code"], code);
        let mut args = args;
        args.push("--json");
        let cli = repo.run("next", &args);
        assert_eq!(
            serde_json::from_slice::<Value>(&cli.stdout).unwrap(),
            *document
        );
    }
    client.disconnect();
}

#[test]
fn detached_predictions_accept_the_source_branch_or_range() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[maintenance-branches]\n'old/*' = '[1.0.0,2.0.0)'",
    )
    .unwrap();
    repo.git(&["add", "bumpthis.toml"]);
    repo.commit("chore: base");
    repo.git(&["tag", "v1.1.0"]);
    repo.git(&["tag", "v2.0.0"]);
    repo.commit("fix: backport");
    repo.git(&["checkout", "--detach"]);
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    for arguments in [json!({"branch":"old/v1"}), json!({"line":"[1.0.0, 2.0.0)"})] {
        let reply = client.next(arguments);
        assert_eq!(
            reply["result"]["structuredContent"]["data"]["nextVersion"], "1.1.1",
            "{reply}"
        );
    }
    client.disconnect();
}

#[test]
fn lint_title_matches_cli_findings_and_version_context() {
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v2.0.0"]);
    let blocked = Repo::new();
    std::fs::write(blocked.0.join(".releaserc"), "plugins: [custom-analyzer]").unwrap();
    blocked.git(&["add", "."]);
    blocked.commit("chore: configure");
    let outside = Repo::new();
    let standalone = outside.0.with_extension("standalone");
    std::fs::create_dir(&standalone).unwrap();
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    let listed = client.request("tools/list", json!({}));
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "lint_title")
        .expect("lint_title is advertised");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    assert_eq!(tool["inputSchema"]["required"], json!(["title"]));

    let breaking = "feat: replace parser\n\nBREAKING CHANGE: remove old API";
    for (title, path, valid) in [
        (breaking, &repo.0, true),
        (breaking, &blocked.0, true),
        (breaking, &outside.0, true),
        (breaking, &standalone, true),
        ("feat(api)!:search", &repo.0, false),
        ("", &repo.0, false),
    ] {
        let reply = client.request(
            "tools/call",
            json!({
                "name":"lint_title", "arguments":{"title":title,"path":path}
            }),
        );
        let cli = repo.run(
            "lint",
            &["--json", "--path", path.to_str().unwrap(), "--", title],
        );
        let result = &reply["result"];
        let doc = &result["structuredContent"];
        assert_eq!(result["isError"], false, "{reply}");
        assert_eq!(*doc, serde_json::from_slice::<Value>(&cli.stdout).unwrap());
        assert_eq!(doc["data"]["valid"], valid);
        if title == "feat(api)!:search" {
            assert_eq!(
                doc["data"]["findings"][0]["suggestion"],
                "Example: feat(api)!: search"
            );
        }
        assert_eq!(
            result["content"],
            json!([{"type":"text","text":doc.to_string()}])
        );
    }
    client.disconnect();
    std::fs::remove_dir(&standalone).unwrap();
}

#[test]
fn lint_title_distinguishes_findings_from_tool_errors() {
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "api-v1.0.0"]);
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    for (policy, component, status) in [
        ("warn", "api", 0),
        ("error", "api", 1),
        ("warn", "absent", 2),
    ] {
        std::fs::write(
            repo.0.join("bumpthis.toml"),
            format!("lint-type-policy='{policy}'\n[components.api]\n[components.web]"),
        )
        .unwrap();
        let title = "fet(api)!: search";
        let cli = repo.run("lint", &["--json", "--component", component, title]);
        assert_eq!(cli.status.code(), Some(status));
        let reply = client.request(
            "tools/call",
            json!({
                "name":"lint_title", "arguments":{"component":component, "title":title}
            }),
        );
        let result = &reply["result"];
        assert_eq!(result["isError"], status == 2, "{reply}");
        assert_eq!(
            result["structuredContent"],
            serde_json::from_slice::<Value>(&cli.stdout).unwrap()
        );
    }
    for params in [
        json!({"name":"lint_title"}),
        json!({"name":"lint_title","arguments":{}}),
        json!({"name":"lint_title","arguments":{"title":false}}),
    ] {
        let reply = client.request("tools/call", params);
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        let diagnostic = &reply["result"]["structuredContent"]["error"];
        assert_eq!(diagnostic["code"], "mcp.invalid_arguments");
        assert!(diagnostic["message"].as_str().unwrap().contains("title"));
    }
    client.disconnect();
}

#[test]
fn impact_of_change_previews_messages_without_changing_the_repository() {
    let launch = Repo::new();
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v2.1.0"]);
    repo.commit("feat: extend API");
    let refs = repo.git(&["show-ref"]);
    let mut client = Client::launch(&launch);
    client.initialize("2025-11-25");
    let listed = client.request("tools/list", json!({}));
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "impact_of_change")
        .expect("impact_of_change is listed");
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    assert_eq!(tool["inputSchema"]["required"], json!(["message"]));

    for (message, bump, after) in [
        ("fix: sort", "patch", "2.2.0"),
        (
            "feat: replace\n\nBREAKING CHANGE: remove API",
            "major",
            "3.0.0",
        ),
    ] {
        let proposal = json!({"message":message,"paths":["README.md"]});
        let mut cli = Command::new(env!("CARGO_BIN_EXE_bumpthis"))
            .current_dir(&repo.0)
            .args(["impact", "--json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        serde_json::to_writer(cli.stdin.take().unwrap(), &proposal).unwrap();
        let output = cli.wait_with_output().unwrap();
        assert!(output.status.success());
        let reply = client.request(
            "tools/call",
            json!({"name":"impact_of_change","arguments":{"message":message,"paths":proposal["paths"],"path":repo.0}}),
        );
        let result = &reply["result"];
        assert_eq!(result["isError"], false, "{reply}");
        let doc = &result["structuredContent"];
        assert_eq!(
            *doc,
            serde_json::from_slice::<Value>(&output.stdout).unwrap()
        );
        assert_eq!(doc["schemaVersion"], 1);
        assert_eq!(
            doc["data"]["components"],
            json!([{"name":".","beforeNextVersion":"2.2.0","afterNextVersion":after,"bump":bump}])
        );
    }
    assert_eq!(repo.git(&["show-ref"]), refs);
    assert!(repo.git(&["status", "--porcelain"]).is_empty());
    client.disconnect();
}

#[test]
fn impact_selects_components_from_proposed_paths_or_an_explicit_name() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[components.parent]\npath='./pkg'\n[components.nested]\npath='pkg/api'\n[components.web]",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in ["nested-v0.2.0", "parent-v2.0.0", "web-v3.0.0"] {
        repo.git(&["tag", tag]);
    }
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    for (mut args, expected) in [
        (
            json!({"paths":["./pkg/api/new","pkg/api/other","web/site","pkg-extra/file"],"component":"parent"}),
            vec![("nested", "minor", "0.3.0"), ("web", "major", "4.0.0")],
        ),
        (
            json!({"paths":["pkg/parent"]}),
            vec![("parent", "major", "3.0.0")],
        ),
        (json!({"paths":["unclaimed/doc"]}), vec![]),
        (json!({"component":"web"}), vec![("web", "major", "4.0.0")]),
    ] {
        args["message"] = json!("feat!: revise");
        let reply = client.request(
            "tools/call",
            json!({"name":"impact_of_change","arguments":args}),
        );
        assert_eq!(reply["result"]["isError"], false, "{reply}");
        let rows = &reply["result"]["structuredContent"]["data"]["components"];
        assert_eq!(rows.as_array().unwrap().len(), expected.len());
        for (row, (name, bump, after)) in rows.as_array().unwrap().iter().zip(expected) {
            assert_eq!(
                row,
                &json!({"name":name,"bump":bump,"beforeNextVersion":null,"afterNextVersion":after})
            );
        }
    }
    let reply = client.request(
        "tools/call",
        json!({"name":"impact_of_change","arguments":{"message":"fix: repair"}}),
    );
    let err = &reply["result"]["structuredContent"]["error"];
    assert_eq!(err["code"], "cli.component_required");
    for key in ["paths", "component"] {
        assert!(err["suggestion"].as_str().unwrap().contains(key), "{err}");
    }
    client.disconnect();
}

#[test]
fn impact_rejects_invalid_proposals_with_the_cli_lint_diagnostic() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "lint-type-policy='error'\n[components.api]",
    )
    .unwrap();
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    for message in ["feat:bad header", "fet: typo"] {
        let lint = repo.run("lint", &["--json", message]);
        let lint: Value = serde_json::from_slice(&lint.stdout).unwrap();
        let reply = client.request(
            "tools/call",
            json!({"name":"impact_of_change","arguments":{"message":message}}),
        );
        assert_eq!(reply["result"]["isError"], true, "{reply}");
        assert_eq!(
            reply["result"]["structuredContent"]["error"],
            lint["data"]["findings"][0]
        );
    }
    for args in [
        json!({"paths":[]}),
        json!({"message":"fix: x","paths":"api/file"}),
        json!({"message":"fix: x","paths":[3]}),
        json!({"message":"fix: x","paths":["../file"]}),
    ] {
        let reply = client.request(
            "tools/call",
            json!({"name":"impact_of_change","arguments":args}),
        );
        assert_eq!(
            reply["result"]["structuredContent"]["error"]["code"],
            "mcp.invalid_arguments"
        );
    }
    let reply = client.request(
        "tools/call",
        json!({"name":"impact_of_change","arguments":{"message":"fix: valid"}}),
    );
    assert_eq!(
        reply["result"]["structuredContent"]["data"]["components"][0],
        json!({"name":"api","beforeNextVersion":null,"afterNextVersion":"0.1.0","bump":"patch"})
    );
    client.disconnect();
}

#[test]
fn impact_replays_a_proposed_revert_against_the_current_release_range() {
    let repo = Repo::new();
    repo.commit("feat: released");
    repo.git(&["tag", "v1.0.0"]);
    let released = repo.git(&["rev-parse", "HEAD"]);
    repo.commit("feat: pending");
    let pending = repo.git(&["rev-parse", "HEAD"]);
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    for (target, bump, after) in [(pending, "none", None), (released, "patch", Some("1.1.0"))] {
        let reply = client.request(
            "tools/call",
            json!({"name":"impact_of_change","arguments":{"message":format!("revert: {target}")}}),
        );
        let row = &reply["result"]["structuredContent"]["data"]["components"][0];
        assert_eq!(row["beforeNextVersion"], "1.1.0");
        assert_eq!(row["afterNextVersion"], json!(after));
        assert_eq!(row["bump"], bump);
    }
    client.disconnect();
}

#[test]
fn impact_scores_an_unresolved_proposed_revert_with_no_history() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[type-bumps]\nrevert = 'patch'\n",
    )
    .unwrap();
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    let message = "revert: roll back the dependency upgrade";
    let reply = client.request(
        "tools/call",
        json!({"name":"impact_of_change","arguments":{"message":message}}),
    );
    let row = &reply["result"]["structuredContent"]["data"]["components"][0];
    assert_eq!(row["beforeNextVersion"], Value::Null);
    assert_eq!(row["afterNextVersion"], "0.1.0");
    assert_eq!(row["bump"], "patch");

    repo.commit(message);
    let reply = client.request("tools/call", json!({"name":"explain_bump","arguments":{}}));
    let mcp = &reply["result"]["structuredContent"]["data"]["commits"][0];
    let cli = repo.run("explain", &["--json"]);
    assert!(cli.status.success(), "{cli:?}");
    let cli: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(mcp, &cli["data"]["commits"][0]);
    client.disconnect();
}

#[test]
fn impact_respects_the_rules_of_each_selected_component() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("release-please-config.json"),
        r#"{
        "release-type":"simple", "packages":{
            "api":{"component":"api","bump-patch-for-minor-pre-major":true},
            "ui":{"component":"ui"}
        }
    }"#,
    )
    .unwrap();
    std::fs::write(
        repo.0.join(".release-please-manifest.json"),
        r#"{"api":"0.2.0","ui":"0.2.0"}"#,
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in ["api-v0.2.0", "ui-v0.2.0"] {
        repo.git(&["tag", tag]);
    }
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    let reply = client.request("tools/call",json!({"name":"impact_of_change","arguments":{"message":"feat: extend","paths":["api/file","ui/file"]}}));
    let rows = &reply["result"]["structuredContent"]["data"]["components"];
    for (i, name, bump, after) in [(0, "api", "patch", "0.2.1"), (1, "ui", "minor", "0.3.0")] {
        assert_eq!(
            rows[i],
            json!({"name":name,"bump":bump,"beforeNextVersion":null,"afterNextVersion":after}),
            "{reply}"
        );
    }
    client.disconnect();
}

#[test]
fn proposed_releases_include_dependent_versions() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "bump-dependents=true\n[components.api]\n[components.web]",
    )
    .unwrap();
    for (name, manifest) in [
        ("api", json!({"name":"api"})),
        ("web", json!({"name":"web","dependencies":{"api":"*"}})),
    ] {
        std::fs::create_dir(repo.0.join(name)).unwrap();
        std::fs::write(repo.0.join(name).join("package.json"), manifest.to_string()).unwrap();
    }
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for name in ["api", "web"] {
        repo.git(&["tag", &format!("{name}-v1.0.0")]);
    }
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    for (component, message, before, after, bump) in [
        ("api", "feat: extend", Value::Null, json!("1.0.1"), "patch"),
        ("web", "chore: tidy", json!("1.0.1"), json!("1.0.1"), "none"),
    ] {
        let reply = client.request("tools/call",json!({"name":"impact_of_change","arguments":{"message":message,"component":component}}));
        let rows = reply["result"]["structuredContent"]["data"]["components"]
            .as_array()
            .unwrap();
        let web = rows
            .iter()
            .find(|r| r["name"] == "web")
            .expect("consumer prediction");
        assert_eq!(
            web,
            &json!({"name":"web","bump":bump,"beforeNextVersion":before,"afterNextVersion":after})
        );
        if component == "api" {
            std::fs::write(repo.0.join("api/file"), "feature").unwrap();
            repo.git(&["add", "."]);
            repo.commit(message);
        }
    }
    client.disconnect();
}

#[test]
fn build_predictions_accept_the_same_date_and_channel_as_the_cli() {
    let repo = Repo::new();
    repo.commit("feat: first release");
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    for channel in ["nightly", "snapshot", "rc"] {
        let reply = client.next(json!({"prerelease":channel, "date":"2024-02-29"}));
        let cli = repo.run(
            "next",
            &["--prerelease", channel, "--date", "2024-02-29", "--json"],
        );
        assert!(cli.status.success(), "{cli:?}");
        assert_eq!(
            reply["result"]["structuredContent"],
            serde_json::from_slice::<Value>(&cli.stdout).unwrap()
        );
    }
    client.disconnect();
}

#[test]
fn proposed_changes_forecast_the_linked_group() {
    let repo = Repo::new();
    std::fs::write(
        repo.0.join("bumpthis.toml"),
        "[linked-groups]\nsuite=['api','ui']\n[components.api]\n[components.ui]",
    )
    .unwrap();
    repo.git(&["add", "."]);
    repo.commit("chore: configure");
    for tag in ["api-v1.0.0", "ui-v1.0.0"] {
        repo.git(&["tag", tag]);
    }
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    for args in [
        json!({"message":"feat: add","paths":["api/file"]}),
        json!({"message":"feat: add","component":"api"}),
    ] {
        let reply = client.request(
            "tools/call",
            json!({"name":"impact_of_change","arguments":args}),
        );
        let rows = &reply["result"]["structuredContent"]["data"]["components"];
        assert_eq!(
            rows,
            &json!([
                {"name":"api","bump":"minor","beforeNextVersion":null,"afterNextVersion":"1.1.0"},
                {"name":"ui","bump":"minor","beforeNextVersion":null,"afterNextVersion":"1.1.0"}
            ])
        );
    }
    client.disconnect();
}

#[test]
fn a_proposal_cannot_consume_the_following_protocol_frame() {
    let repo = Repo::new();
    repo.commit("chore: base");
    repo.git(&["tag", "v1.0.0"]);
    let mut client = Client::launch(&repo);
    client.initialize("2025-11-25");
    client.send(json!({"jsonrpc":"2.0","id":"proposal","method":"tools/call","params":{
        "name":"impact_of_change","arguments":{"message":"fix: correct the parser\n\n--help","paths":["a file","--version"]}
    }}));
    client.send(json!({"jsonrpc":"2.0","id":9,"method":"ping","params":{}}));
    let mut replies = [client.reply(), client.reply()];
    replies.sort_by_key(|r| r["id"].is_string());
    assert_eq!(replies[0], json!({"jsonrpc":"2.0","id":9,"result":{}}));
    assert_eq!(replies[1]["id"], "proposal");
    assert_eq!(
        replies[1]["result"]["structuredContent"]["ok"], true,
        "{replies:?}"
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
    client.disconnect();
}
