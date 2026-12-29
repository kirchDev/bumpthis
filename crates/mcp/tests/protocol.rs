use serde_json::{Value, json};

fn metadata() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {}
    })
}

fn exchange(messages: &[Value]) -> Vec<Value> {
    exchange_with_tool(messages, || panic!("unexpected tool invocation"))
}

fn exchange_with_tool(messages: &[Value], run: impl Fn() -> Value) -> Vec<Value> {
    let mut input = Vec::new();
    for message in messages {
        serde_json::to_writer(&mut input, message).unwrap();
        input.push(b'\n');
    }
    let mut output = Vec::new();
    bumpthis_mcp::serve(input.as_slice(), &mut output, |_, _| Ok(run())).unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn discovery_reports_both_eras_and_only_the_tools_capability_without_initialization() {
    let replies = exchange(&[json!({
        "jsonrpc": "2.0", "id": "probe", "method": "server/discover",
        "params": {"_meta": metadata()}
    })]);
    assert_eq!(
        replies,
        [json!({
            "jsonrpc": "2.0", "id": "probe",
            "result": {
                "resultType": "complete",
                "supportedVersions": ["2026-07-28", "2025-11-25", "2025-06-18"],
                "capabilities": {"tools": {}},
                "_meta": {"io.modelcontextprotocol/serverInfo": {
                    "name": "bumpthis", "version": env!("CARGO_PKG_VERSION")
                }},
                "ttlMs": 0, "cacheScope": "private"
            }
        })]
    );
}

#[test]
fn malformed_metadata_never_inherits_a_previous_requests_version_or_capabilities() {
    let discover = json!({
        "jsonrpc":"2.0", "id":0, "method":"server/discover", "params":{"_meta":metadata()}
    });
    for (i, params) in [
        json!({}),
        json!({"_meta":null}),
        json!({"_meta":[]}),
        json!({"_meta":{"io.modelcontextprotocol/clientCapabilities":{}}}),
        json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}),
        json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2099-01-01"}}),
        json!({"_meta":{
            "io.modelcontextprotocol/protocolVersion":7,
            "io.modelcontextprotocol/clientCapabilities":{}
        }}),
        json!({"_meta":{
            "io.modelcontextprotocol/protocolVersion":"2026-07-28",
            "io.modelcontextprotocol/clientCapabilities":[]
        }}),
    ]
    .into_iter()
    .enumerate()
    {
        let id = i + 1;
        let request = json!({
            "jsonrpc":"2.0", "id":id, "method":"server/discover", "params":params
        });
        let replies = exchange(&[discover.clone(), request]);
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[1]["id"], id);
        assert_eq!(replies[1]["error"]["code"], -32602, "{params}");
        assert!(replies[1].get("result").is_none());
    }
}

#[test]
fn unsupported_versions_are_rejected_before_method_or_tool_dispatch() {
    for (id, method, version) in [
        (json!("probe"), "server/discover", "1900-01-01"),
        (json!(-1), "tools/call", "2025-03-26"),
        (json!(0), "ping", "2099-12-31"),
        (json!("unknown"), "unknown", "2099-12-31"),
    ] {
        let mut meta = metadata();
        meta["io.modelcontextprotocol/protocolVersion"] = json!(version);
        let replies = exchange(&[json!({
            "jsonrpc":"2.0", "id":id, "method":method,
            "params":{"_meta":meta, "name":"next_version"}
        })]);
        assert_eq!(
            replies,
            [json!({"jsonrpc":"2.0", "id":id, "error":{
                "code":-32022, "message":"Unsupported protocol version",
                "data":{"requested":version, "supported":["2026-07-28", "2025-11-25", "2025-06-18"]}
            }})]
        );
    }
}

#[test]
fn unsupported_versions_are_reported_before_validating_version_specific_metadata() {
    for (field, value) in [
        (
            "io.modelcontextprotocol/clientCapabilities",
            json!({"roots":true}),
        ),
        (
            "io.modelcontextprotocol/clientInfo",
            json!({"name":"client","version":"1","icons":null}),
        ),
    ] {
        let mut meta = metadata();
        meta["io.modelcontextprotocol/protocolVersion"] = json!("2099-01-01");
        meta[field] = value;
        let replies = exchange(&[json!({
            "jsonrpc":"2.0", "id":1, "method":"server/discover", "params":{"_meta":meta}
        })]);
        assert_eq!(replies[0]["error"]["code"], -32022, "{field}");
        assert_eq!(
            replies[0]["error"]["data"],
            json!({"requested":"2099-01-01","supported":["2026-07-28","2025-11-25","2025-06-18"]})
        );
    }
}

#[test]
fn malformed_metadata_cannot_bypass_an_existing_legacy_session() {
    let init = json!({"jsonrpc":"2.0", "id":1, "method":"initialize", "params":{
        "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"client","version":"1"}
    }});
    for meta in [
        json!(null),
        json!(false),
        json!({"io.modelcontextprotocol/clientInfo":{"name":"client", "version":"1"}}),
        json!({"io.modelcontextprotocol/protocolVersion":"", "io.modelcontextprotocol/clientCapabilities":{}}),
        json!({"io.modelcontextprotocol/protocolVersion":"2025-11-25", "io.modelcontextprotocol/clientCapabilities":{}}),
    ] {
        let replies = exchange(&[
            init.clone(),
            json!({"jsonrpc":"2.0", "id":2, "method":"tools/call", "params":{
                "_meta":meta, "name":"next_version"
            }}),
            json!({"jsonrpc":"2.0", "id":3, "method":"ping"}),
        ]);
        assert_eq!(replies[1]["id"], 2);
        assert_eq!(replies[1]["error"]["code"], -32602, "{meta}");
        assert_eq!(replies[2]["result"], json!({}));
    }
}

#[test]
fn list_is_independent_of_discovery_and_does_not_initialize_the_process() {
    let mut meta = metadata();
    meta["io.modelcontextprotocol/clientInfo"] = json!({"name":"test", "version":"1"});
    meta["io.modelcontextprotocol/clientCapabilities"] = json!({
        "extensions":{"com.example/demo":{}}
    });
    meta["com.example/context"] = json!(["one", "two"]);
    let replies = exchange(&[
        json!({"jsonrpc":"2.0", "id":1, "method":"tools/list", "params":{"_meta":meta}}),
        json!({"jsonrpc":"2.0", "id":2, "method":"tools/list"}),
        json!({"jsonrpc":"2.0", "id":3, "method":"tools/list", "params":{"_meta":metadata()}}),
    ]);
    assert_eq!(replies.len(), 3);
    let result = &replies[0]["result"];
    assert_eq!(result["resultType"], "complete", "{replies:?}");
    assert_eq!(
        result["_meta"],
        json!({"io.modelcontextprotocol/serverInfo":{
            "name":"bumpthis", "version":env!("CARGO_PKG_VERSION")
        }})
    );
    assert_eq!(result["cacheScope"], "private");
    assert_eq!(result["ttlMs"], 0);
    assert_eq!(result["tools"].as_array().unwrap().len(), 1);
    assert_eq!(result["tools"][0]["name"], "next_version");
    assert_eq!(result["tools"][0]["annotations"]["readOnlyHint"], true);
    assert_eq!(replies[1]["error"]["code"], -32602);
    assert_eq!(&replies[2]["result"], result);
}

#[test]
fn legacy_handshake_validates_only_client_fields_known_to_the_negotiated_version() {
    let init = |id: u32, version: &str, info: Value| {
        json!({"jsonrpc":"2.0", "id":id, "method":"initialize", "params":{
            "protocolVersion":version, "capabilities":{}, "clientInfo":info
        }})
    };
    let info = json!({"name":"x", "version":"1", "icons":null});
    let mut meta = metadata();
    meta["io.modelcontextprotocol/clientInfo"] = info.clone();
    let bad_title = json!({"name":"x","version":"1","title":null});
    let replies = exchange(&[
        init(1, "2025-06-18", json!({"name":"x","version":1})),
        init(2, "2025-06-18", bad_title),
        init(3, "2025-11-25", info.clone()),
        init(4, "2025-06-18", info),
        json!({"jsonrpc":"2.0", "method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0", "id":5, "method":"tools/list", "params":{"_meta":meta}}),
        json!({"jsonrpc":"2.0", "id":6, "method":"tools/list"}),
    ]);
    assert_eq!(replies.len(), 6);
    for i in [0, 1, 2, 4] {
        assert_eq!(replies[i]["error"]["code"], -32602);
    }
    assert_eq!(replies[3]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[5]["result"]["tools"][0]["name"], "next_version");
    assert!(replies[5]["result"].get("resultType").is_none());
}

#[test]
fn modern_metadata_never_uses_or_mutates_a_legacy_handshake() {
    let init = json!({
        "protocolVersion":"2025-06-18", "capabilities":{},
        "clientInfo":{"name":"legacy", "version":"1"}
    });
    let mut modern_init = init.clone();
    modern_init["_meta"] = metadata();
    let replies = exchange(&[
        json!({"jsonrpc":"2.0", "id":1, "method":"initialize", "params":modern_init}),
        json!({"jsonrpc":"2.0", "id":2, "method":"ping", "params":{"_meta":metadata()}}),
        json!({"jsonrpc":"2.0", "id":3, "method":"ping"}),
        json!({"jsonrpc":"2.0", "id":4, "method":"initialize", "params":init}),
        json!({"jsonrpc":"2.0", "method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0", "id":5, "method":"tools/list", "params":{"_meta":{"progressToken":7}}}),
        json!({"jsonrpc":"2.0", "id":6, "method":"tools/list", "params":{"_meta":metadata()}}),
        json!({"jsonrpc":"2.0", "id":7, "method":"tools/call", "params":{
            "_meta":{"io.modelcontextprotocol/clientCapabilities":{}}, "name":"next_version"
        }}),
        json!({"jsonrpc":"2.0", "id":8, "method":"ping", "params":{"_meta":metadata()}}),
        json!({"jsonrpc":"2.0", "id":9, "method":"initialize", "params":init}),
        json!({"jsonrpc":"2.0", "id":10, "method":"ping"}),
    ]);
    assert_eq!(replies.len(), 10);
    for (i, reply) in replies.iter().enumerate() {
        assert_eq!(reply["id"], i + 1);
    }
    assert_eq!(replies[0]["error"]["code"], -32601);
    assert_eq!(replies[1]["error"]["code"], -32601);
    assert_eq!(replies[2]["result"], json!({}));
    assert_eq!(replies[3]["result"]["protocolVersion"], "2025-06-18");
    assert!(replies[3]["result"].get("resultType").is_none());
    assert_eq!(
        replies[4]["result"],
        json!({"tools":replies[5]["result"]["tools"]})
    );
    assert_eq!(replies[5]["result"]["resultType"], "complete");
    assert_eq!(replies[6]["error"]["code"], -32602);
    assert_eq!(replies[7]["error"]["code"], -32601);
    assert_eq!(replies[8]["error"]["code"], -32600);
    assert_eq!(replies[9]["result"], json!({}));
}

#[test]
fn notifications_and_incoming_responses_do_not_execute_tools_or_get_replies() {
    let replies = exchange(&[
        json!({"jsonrpc":"2.0", "method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0", "method":"notifications/cancelled", "params":{"requestId":1}}),
        json!({"jsonrpc":"2.0", "method":"server/discover", "params":{}}),
        json!({"jsonrpc":"2.0", "method":"tools/call", "params":{
            "_meta":metadata(), "name":"next_version"
        }}),
        json!({"jsonrpc":"2.0", "id":1, "result":{"resultType":"complete"}}),
        json!({"jsonrpc":"2.0", "id":2, "error":{"code":-32601, "message":"Unknown method"}}),
        json!({"jsonrpc":"2.0", "error":{"code":-32700, "message":"Parse error"}}),
        json!({"jsonrpc":"2.0", "id":3, "method":"tools/list"}),
    ]);
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["id"], 3);
    assert_eq!(replies[0]["error"]["code"], -32602);
}

#[test]
fn malformed_envelopes_only_echo_readable_string_or_integer_ids() {
    for id in [json!(null), json!(false), json!(1.5), json!([]), json!({})] {
        let replies = exchange(&[json!({
            "jsonrpc":"2.0", "id":id, "method":"tools/call",
            "params":{"_meta":metadata(), "name":"next_version"}
        })]);
        assert_eq!(replies[0]["error"]["code"], -32600);
        assert!(replies[0].get("id").is_none(), "{replies:?}");
    }
    let replies = exchange(&[
        json!({"jsonrpc":"1.0", "id":"readable", "method":"tools/list"}),
        json!({"jsonrpc":"2.0", "id":0, "method":null}),
        json!([]),
    ]);
    assert_eq!(replies[0]["id"], "readable");
    assert_eq!(replies[1]["id"], 0);
    assert!(replies[2].get("id").is_none());
    assert!(replies.iter().all(|r| r["error"]["code"] == -32600));
}

#[test]
fn malformed_optional_metadata_is_rejected_before_a_tool_runs() {
    for (field, value) in [
        ("io.modelcontextprotocol/clientInfo", json!(null)),
        ("io.modelcontextprotocol/clientInfo", json!({"name":"test"})),
        (
            "io.modelcontextprotocol/clientInfo",
            json!({"name":"test","version":1}),
        ),
        (
            "io.modelcontextprotocol/clientInfo",
            json!({"name":"test","version":"1","icons":[{}]}),
        ),
        (
            "io.modelcontextprotocol/clientCapabilities",
            json!({"roots":true}),
        ),
        (
            "io.modelcontextprotocol/clientCapabilities",
            json!({"extensions":{"com.example/tool":false}}),
        ),
        (
            "io.modelcontextprotocol/clientCapabilities",
            json!({"extensions":{"unprefixed":{}}}),
        ),
        (
            "io.modelcontextprotocol/clientCapabilities",
            json!({"sampling":{"tools":false}}),
        ),
        ("io.modelcontextprotocol/logLevel", json!("verbose")),
        ("progressToken", json!(false)),
        ("invalid prefix/key", json!("sample")),
        ("com.example/invalid/key", json!("sample")),
    ] {
        let mut meta = metadata();
        meta[field] = value;
        let replies = exchange(&[json!({
            "jsonrpc":"2.0", "id":"call", "method":"tools/call",
            "params":{"_meta":meta, "name":"next_version"}
        })]);
        assert_eq!(replies[0]["id"], "call");
        assert_eq!(replies[0]["error"]["code"], -32602, "{meta}");
    }
}

#[test]
fn malformed_input_responses_never_reach_the_tool() {
    for invalid in [
        json!(false),
        json!(null),
        json!(42),
        json!("text"),
        json!([]),
        json!({"resultType":false}),
        json!({"_meta":null}),
    ] {
        let replies = exchange(&[json!({
            "jsonrpc":"2.0", "id":"call", "method":"tools/call", "params":{
                "_meta":metadata(), "name":"next_version",
                "inputResponses":{"a":{"action":"decline"}, "x":invalid}
            }
        })]);
        assert_eq!(replies[0]["id"], "call");
        assert_eq!(replies[0]["error"]["code"], -32602, "{invalid}");
    }
}

#[test]
fn retry_fields_are_checked_only_on_modern_calls_and_unknown_results_are_ignored() {
    let replies = exchange_with_tool(
        &[
            json!({"jsonrpc":"2.0", "id":1, "method":"initialize", "params":{
                "protocolVersion":"2025-11-25", "capabilities":{},
                "clientInfo":{"name":"legacy","version":"1"}
            }}),
            json!({"jsonrpc":"2.0", "id":2, "method":"tools/call", "params":{
                "_meta":metadata(), "name":"next_version", "inputResponses":{"x":false}
            }}),
            json!({"jsonrpc":"2.0", "id":3, "method":"tools/call", "params":{
                "_meta":metadata(), "name":"next_version", "requestState":"opaque",
                "inputResponses":{
                    "login":{"action":"accept","content":{"name":"client"}},
                    "root":{"resultType":"complete","roots":[]},
                    "extension":{"resultType":"custom","_meta":{},"unknown":false}
                }
            }}),
            json!({"jsonrpc":"2.0", "id":4, "method":"tools/call", "params":{
                "name":"next_version", "inputResponses":{"x":false}
            }}),
        ],
        || json!({"version":"1.0.0"}),
    );
    assert_eq!(replies[1]["error"]["code"], -32602);
    assert_eq!(replies[2]["result"]["resultType"], "complete");
    assert!(replies[3]["result"].get("resultType").is_none());
    for reply in &replies[2..] {
        assert_eq!(reply["result"]["structuredContent"]["version"], "1.0.0");
    }
}

#[test]
fn malformed_calls_and_unavailable_features_return_protocol_errors() {
    for (method, mut params, code) in [
        ("tools/list", json!({"cursor":"unissued"}), -32602),
        ("tools/call", json!({"name":"release"}), -32602),
        (
            "tools/call",
            json!({"name":"next_version","arguments":[]}),
            -32602,
        ),
        (
            "tools/call",
            json!({"name":"next_version","requestState":42}),
            -32602,
        ),
        (
            "tools/call",
            json!({"name":"next_version","inputResponses":[]}),
            -32602,
        ),
        ("resources/list", json!({}), -32601),
        ("subscriptions/listen", json!({}), -32601),
        ("logging/setLevel", json!({"level":"info"}), -32601),
    ] {
        params["_meta"] = metadata();
        let replies = exchange(&[json!({
            "jsonrpc":"2.0", "id":"call", "method":method, "params":params
        })]);
        assert_eq!(replies[0]["id"], "call");
        assert_eq!(replies[0]["error"]["code"], code, "{method} {params}");
        assert!(replies[0].get("result").is_none());
    }
}
