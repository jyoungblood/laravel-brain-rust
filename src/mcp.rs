//! MCP stdio transport. Tools read the last persisted scan; only brain_rescan reads new source.
use crate::Result;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::Path,
};
const TOOLS: &[(&str, &str)] = &[
    ("brain_get_manifest", "Get route and architecture tabs"),
    ("brain_get_context", "Get focused architecture context"),
    ("brain_find_usages", "Find direct callers grouped by file"),
    ("brain_get_route_security", "Get declared route security"),
    ("brain_get_subgraph", "Get a tab by id"),
    ("brain_get_graph", "Get all graph nodes and edges"),
    (
        "brain_get_agent_rules",
        "Preview agent rules without writing",
    ),
    (
        "brain_get_file_history",
        "Get Git history for a scanned node",
    ),
    ("brain_get_riskiest_files", "Get churn × complexity ranking"),
    (
        "brain_rescan",
        "Rescan Rust source and persist a fresh snapshot",
    ),
];
/// Resolve source ownership without reading or trusting a caller-supplied path.
pub fn resolve_file_path<'a>(graph: &'a crate::graph::Graph, node_id: &str) -> Option<&'a str> {
    graph.nodes.iter().find(|n| n.id == node_id)?.data["file"].as_str()
}
pub fn tool(project: &Path, snapshot: &Path, name: &str, args: &Value) -> Result<Value> {
    if name == "brain_rescan" {
        return Ok(crate::store::rescan(project, snapshot)?.manifest);
    }
    let scan = crate::store::load_for_project(snapshot, project)?;
    let arg = |k: &str| args[k].as_str();
    match name {
        "brain_get_manifest" => Ok(scan.manifest),
        "brain_get_context" => crate::intelligence::context(
            &scan,
            project,
            arg("nodeId"),
            arg("route"),
            args["budget"].as_u64().unwrap_or(6000) as usize,
        ),
        "brain_find_usages" => {
            let result =
                crate::intelligence::usages(&scan.graph, arg("nodeId").ok_or("nodeId required")?)?;
            if result.is_null() {
                Err("Node not found".into())
            } else {
                Ok(result)
            }
        }
        "brain_get_route_security" => {
            let routes:Vec<_>=scan.graph.nodes.iter().filter(|n|n.kind=="route"
                && arg("exposure").is_none_or(|v|n.data["security"]["exposure"]==v)
                && arg("riskLevel").is_none_or(|v|n.data["security"]["riskLevel"]==v)
                && arg("uriContains").is_none_or(|v|n.data["uri"].as_str().unwrap_or("").contains(v)))
                .map(|n|json!({"routeId":n.id,"method":n.data["method"],"uri":n.data["uri"],"name":n.data["name"],"exposure":n.data["security"]["exposure"].as_str().unwrap_or("unknown"),"riskLevel":n.data["security"]["riskLevel"].as_str().unwrap_or("none"),"issues":n.data["security"]["issues"].as_array().cloned().unwrap_or_default()})).collect();
            Ok(json!({"count":routes.len(),"routes":routes}))
        }
        "brain_get_subgraph" => Ok(serde_json::to_value(
            scan.tabs
                .get(arg("tabId").or_else(|| arg("id")).ok_or("tabId required")?)
                .ok_or("Tab not found")?,
        )?),
        "brain_get_graph" => {
            let types: Vec<_> = args["nodeTypes"]
                .as_array()
                .map(|values| values.iter().filter_map(Value::as_str).collect())
                .unwrap_or_else(|| arg("type").into_iter().collect());
            let graph = if !types.is_empty() {
                scan.graph.subset(
                    &scan
                        .graph
                        .nodes
                        .iter()
                        .filter(|n| types.contains(&n.kind.as_str()))
                        .map(|n| n.id.clone())
                        .collect(),
                )
            } else {
                scan.graph
            };
            Ok(serde_json::to_value(graph)?)
        }
        "brain_get_agent_rules" => Ok(
            json!({"content":crate::intelligence::rules(&scan,arg("target").unwrap_or("agents"))?}),
        ),
        "brain_get_file_history" => {
            let id = arg("nodeId").ok_or("nodeId required")?;
            let path = resolve_file_path(&scan.graph, id).ok_or("Node has no source file")?;
            Ok(json!({"history":crate::history::file_history(project, path)?}))
        }
        "brain_get_riskiest_files" => {
            let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 1_000_000) as usize;
            let files: Vec<_> = scan.manifest["riskiestFiles"]
                .as_array()
                .into_iter()
                .flatten()
                .take(limit)
                .cloned()
                .collect();
            Ok(json!({"count":files.len(),"files":files}))
        }
        _ => Err("Unknown tool".into()),
    }
}

fn tool_definition(name: &str, description: &str) -> Value {
    let keys: &[&str] = match name {
        "brain_get_context" => &["nodeId", "route", "budget", "format"],
        "brain_find_usages" | "brain_get_file_history" => &["nodeId"],
        "brain_get_subgraph" => &["tabId"],
        "brain_get_graph" => &["nodeTypes", "type"],
        "brain_get_riskiest_files" => &["limit"],
        "brain_get_agent_rules" => &["target"],
        "brain_get_route_security" => &["exposure", "riskLevel", "uriContains"],
        _ => &[],
    };
    let properties: serde_json::Map<String, Value> = keys
        .iter()
        .map(|k| {
            (
                k.to_string(),
                if ["budget", "limit"].contains(k) {
                    json!({"type":"integer","minimum":1,"maximum":1000000})
                } else if *k == "nodeTypes" {
                    json!({"type":"array","items":{"type":"string"}})
                } else if *k == "format" {
                    json!({"type":"string","enum":["markdown","json"],"default":"markdown"})
                } else if *k == "target" {
                    json!({"type":"string","enum":crate::intelligence::TARGETS.iter().map(|(t,_,_)|*t).collect::<Vec<_>>()})
                } else {
                    json!({"type":"string"})
                },
            )
        })
        .collect();
    let required = match name {
        "brain_find_usages" | "brain_get_file_history" => vec!["nodeId"],
        "brain_get_subgraph" => vec!["tabId"],
        "brain_get_agent_rules" => vec!["target"],
        _ => vec![],
    };
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},
        "annotations":{"readOnlyHint":name!="brain_rescan","destructiveHint":false,"idempotentHint":true,"openWorldHint":false}})
}
fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
/// Handle one request. Keeping transport separate allows protocol regressions without a subprocess.
pub fn request(project: &Path, snapshot: &Path, request: &Value) -> Option<Value> {
    request_with_refresh(project, snapshot, request, || {
        tool(project, snapshot, "brain_rescan", &json!({}))
    })
}
pub(crate) fn request_with_refresh(
    project: &Path,
    snapshot: &Path,
    request: &Value,
    refresh: impl FnOnce() -> Result<Value>,
) -> Option<Value> {
    let id = request.get("id").unwrap_or(&Value::Null);
    if !request.is_object()
        || request["jsonrpc"] != "2.0"
        || !request["method"].is_string()
        || !(id.is_null() || id.is_string() || id.is_number())
    {
        return Some(error(&Value::Null, -32600, "Invalid request"));
    }
    request.get("id")?;
    let empty = json!({});
    let params = request.get("params").unwrap_or(&empty);
    if !params.is_object() {
        return Some(error(id, -32602, "params must be an object"));
    }
    let method = request["method"].as_str().unwrap();
    let result: Result<Value> = match method {
        "initialize" => {
            const SUPPORTED: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
            let requested = params["protocolVersion"].as_str().unwrap_or("");
            Ok(
                json!({"protocolVersion":if SUPPORTED.contains(&requested) {requested} else {SUPPORTED[0]},
                "capabilities":{"tools":{},"resources":{}},"serverInfo":{"name":"laravel-brain","version":env!("CARGO_PKG_VERSION")}}),
            )
        }
        "ping" => Ok(json!({})),
        "tools/list" => {
            Ok(json!({"tools":TOOLS.iter().map(|(n,d)|tool_definition(n,d)).collect::<Vec<_>>()}))
        }
        "tools/call" => {
            let Some((name, description)) = TOOLS.iter().find(|(n, _)| params["name"] == *n) else {
                return Some(error(id, -32602, "Unknown tool"));
            };
            let args = params.get("arguments").unwrap_or(&empty);
            let definition = tool_definition(name, description);
            let schema = &definition["inputSchema"];
            let valid = args.as_object().is_some_and(|args| {
                schema["required"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|k| args.contains_key(k.as_str().unwrap()))
                    && args.iter().all(|(k, v)| {
                        let ty = &schema["properties"][k]["type"];
                        (ty == "string"
                            && v.is_string()
                            && schema["properties"][k]["enum"]
                                .as_array()
                                .is_none_or(|values| values.contains(v)))
                            || (ty == "integer"
                                && v.as_u64().is_some_and(|n| (1..=1_000_000).contains(&n)))
                            || (ty == "array"
                                && v.as_array()
                                    .is_some_and(|values| values.iter().all(Value::is_string)))
                    })
            });
            if !valid {
                return Some(error(
                    id,
                    -32602,
                    "Invalid tool arguments; see tools/list inputSchema",
                ));
            }
            Ok(
                match if *name == "brain_rescan" {
                    refresh()
                } else {
                    tool(project, snapshot, name, args)
                } {
                    Ok(mut v) => {
                        if *name == "brain_rescan" {
                            v["nodes"] = v["totalNodes"].clone();
                            v["edges"] = v["totalEdges"].clone();
                            v["routes"] = v["totalRoutes"].clone();
                            for (key, category) in
                                [("commands", "Command"), ("channels", "Channel")]
                            {
                                v[key] = json!(
                                    v["tabs"]
                                        .as_array()
                                        .into_iter()
                                        .flatten()
                                        .filter(|t| t["category"] == category)
                                        .count()
                                );
                            }
                            v["filamentResources"] = json!(0);
                        }
                        let text = if *name == "brain_get_context" && args["format"] != "json" {
                            v["markdown"].as_str().unwrap_or("").to_owned()
                        } else if *name == "brain_get_agent_rules" {
                            v["content"].as_str().unwrap_or("").to_owned()
                        } else {
                            v.to_string()
                        };
                        let mut result =
                            json!({"content":[{"type":"text","text":text}],"isError":false});
                        if [
                            "brain_get_manifest",
                            "brain_get_graph",
                            "brain_find_usages",
                            "brain_get_route_security",
                            "brain_get_file_history",
                            "brain_get_riskiest_files",
                            "brain_rescan",
                        ]
                        .contains(name)
                        {
                            result["structuredContent"] = v;
                        }
                        result
                    }
                    Err(e) => {
                        json!({"content":[{"type":"text","text":e.to_string()}],"isError":true})
                    }
                },
            )
        }
        "resources/list" => Ok(
            json!({"resources":[{"uri":"brain://manifest","name":"Brain manifest","mimeType":"application/json"}]}),
        ),
        "resources/templates/list" => Ok(
            json!({"resourceTemplates":[{"uriTemplate":"brain://subgraph/{id}","name":"Brain subgraph","mimeType":"application/json"}]}),
        ),
        "resources/read" => {
            let Some(uri) = params["uri"].as_str() else {
                return Some(error(id, -32602, "uri required"));
            };
            let result = if uri == "brain://manifest" {
                tool(project, snapshot, "brain_get_manifest", &empty)
            } else if let Some(id) = uri.strip_prefix("brain://subgraph/") {
                tool(project, snapshot, "brain_get_subgraph", &json!({"id":id}))
            } else {
                return Some(error(id, -32002, "Resource not found"));
            };
            match result {
                Ok(v) => Ok(
                    json!({"contents":[{"uri":uri,"mimeType":"application/json","text":v.to_string()}]}),
                ),
                Err(e) => return Some(error(id, -32002, &e.to_string())),
            }
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(match result {
        Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
        Err(e) => error(id, -32603, &e.to_string()),
    })
}
pub fn serve(project: &Path, snapshot: &Path) -> Result<()> {
    serve_with_catalogue(project, snapshot, None)
}
pub fn serve_with_catalogue(
    project: &Path,
    snapshot: &Path,
    catalogue: Option<&Path>,
) -> Result<()> {
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut stdout = io::stdout().lock();
    loop {
        // Bound memory even for malformed clients. An oversized frame closes the transport.
        let mut line = Vec::new();
        let count = std::io::Read::take(&mut reader, 1_048_577).read_until(b'\n', &mut line)?;
        if count == 0 {
            break;
        }
        if count > 1_048_576 {
            return Err("MCP request exceeds 1 MiB".into());
        }
        let response = match serde_json::from_slice(&line) {
            Ok(value) => request_with_refresh(project, snapshot, &value, || {
                Ok(crate::store::rescan_with_catalogue(project, snapshot, catalogue)?.manifest)
            }),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(response) = response {
            writeln!(stdout, "{response}")?;
            stdout.flush()?;
        }
    }
    Ok(())
}
