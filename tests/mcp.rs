mod common;
use serde_json::json;
#[test]
fn protocol_negotiation_schemas_and_errors_are_precise() {
    let root = common::fixture("lifecycle");
    let dir = tempfile::tempdir().unwrap();
    let snapshot = dir.path().join("scan.json");
    laravel_brain::store::rescan(&root, &snapshot).unwrap();
    let call = |method, params| {
        laravel_brain::mcp::request(
            &root,
            &snapshot,
            &json!({"jsonrpc":"2.0","id":7,"method":method,"params":params}),
        )
        .unwrap()
    };
    assert_eq!(
        call("initialize", json!({"protocolVersion":"2099-01-01"}))["result"]["protocolVersion"],
        "2025-11-25"
    );
    assert_eq!(
        call("initialize", json!({"protocolVersion":"2024-11-05"}))["result"]["protocolVersion"],
        "2024-11-05"
    );
    let tools = call("tools/list", json!({}));
    let tools = tools["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 10);
    assert!(
        tools
            .iter()
            .filter(|t| t["name"] != "brain_rescan")
            .all(|t| t["annotations"]["readOnlyHint"] == true)
    );
    for params in [
        json!({"name":"missing"}),
        json!({"name":"brain_find_usages"}),
        json!({"name":"brain_get_context","arguments":{"budget":-1}}),
        json!({"name":"brain_get_manifest","arguments":{"ignored":true}}),
    ] {
        assert_eq!(call("tools/call", params)["error"]["code"], -32602);
    }
    assert_eq!(
        call(
            "tools/call",
            json!({"name":"brain_get_subgraph","arguments":{"tabId":"absent"}})
        )["result"]["isError"],
        true
    );
    assert_eq!(
        call("resources/read", json!({"uri":"brain://absent"}))["error"]["code"],
        -32002
    );
    assert_eq!(call("missing", json!({}))["error"]["code"], -32601);
    assert_eq!(call("ping", json!([]))["error"]["code"], -32602);
    assert_eq!(
        laravel_brain::mcp::request(&root, &snapshot, &json!([])).unwrap()["error"]["code"],
        -32600
    );
    assert!(
        laravel_brain::mcp::request(
            &root,
            &snapshot,
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .is_none()
    );
}

#[test]
fn upstream_tool_options_and_result_shapes_are_supported() {
    let root = common::fixture("lifecycle");
    let dir = tempfile::tempdir().unwrap();
    let snapshot = dir.path().join("scan.json");
    let mut scan = laravel_brain::store::rescan(&root, &snapshot).unwrap();
    scan.diagnostics.push(json!({"code":"demo_unknown","subject":"fixture callback","message":"Callback target is unresolved"}));
    scan.manifest["riskiestFiles"] = json!([{"file":"src/one.rs"},{"file":"src/two.rs"}]);
    laravel_brain::store::save(&snapshot, &mut scan).unwrap();
    let call = |name: &str, args| {
        laravel_brain::mcp::request(&root, &snapshot,
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})).unwrap()
    };
    let tab = scan.manifest["tabs"][0]["id"].as_str().unwrap();
    let sub = call("brain_get_subgraph", json!({"tabId":tab}));
    assert_eq!(sub["result"]["isError"], false, "{sub}");
    let filtered = call("brain_get_graph", json!({"nodeTypes":["route","model"]}));
    let filtered: serde_json::Value =
        serde_json::from_str(filtered["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(
        filtered["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["type"] == "route" || n["type"] == "model")
    );
    let empty_filter = call("brain_get_graph", json!({"nodeTypes":[]}));
    let empty_filter: serde_json::Value = serde_json::from_str(
        empty_filter["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        empty_filter["nodes"].as_array().unwrap().len(),
        scan.graph.nodes.len()
    );
    let ranked = call("brain_get_riskiest_files", json!({"limit":1}));
    assert_eq!(ranked["result"]["structuredContent"]["count"], 1);
    let ranked: serde_json::Value =
        serde_json::from_str(ranked["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ranked, json!({"files":[{"file":"src/one.rs"}],"count":1}));
    let markdown = call(
        "brain_get_context",
        json!({"route":"/API/ORDERS","format":"markdown"}),
    );
    assert_eq!(markdown["result"]["isError"], false, "{markdown}");
    assert!(
        markdown["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("# ")
    );
    assert!(
        markdown["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Callback target is unresolved")
    );
    let context = call("brain_get_context", json!({"format":"json"}));
    let context: serde_json::Value =
        serde_json::from_str(context["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(context["diagnostics"].is_array());
    let rules = call("brain_get_agent_rules", json!({"target":"agents"}));
    assert!(
        rules["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("# ")
    );
    let history = call(
        "brain_get_file_history",
        json!({"nodeId":"fn::crate::services::load"}),
    );
    let history: serde_json::Value =
        serde_json::from_str(history["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(history.get("history").is_some());
    for (name, args) in [
        ("brain_get_graph", json!({"nodeTypes":[12]})),
        ("brain_get_context", json!({"format":"pdf"})),
        ("brain_get_agent_rules", json!({})),
        ("brain_get_riskiest_files", json!({"limit":0})),
    ] {
        assert_eq!(call(name, args)["error"]["code"], -32602);
    }
}
