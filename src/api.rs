//! Embeddable Axum router with the same HTTP paths as Laravel Brain's viewer.
use crate::{Result, graph::Scan};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Request, Response, StatusCode},
    response::IntoResponse,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Instant};
use tokio::sync::{Mutex, RwLock};

mod stress;

#[derive(serde::Deserialize)]
struct GenerateRulesRequest {
    #[serde(default)]
    targets: Vec<String>,
    #[serde(default)]
    force: bool,
}
include!(concat!(env!("OUT_DIR"), "/assets.rs"));
/// Shared viewer state. Clones share the current scan and refresh serialization.
/// Configure the exact browser authority to enforce Host and same-origin checks.
#[derive(Clone)]
pub struct BrainState {
    pub project: PathBuf,
    pub snapshot: PathBuf,
    pub scan: Arc<RwLock<Scan>>,
    pub authority: String,
    /// Transport scheme supplied by the trusted embedding server (never a forwarded header).
    /// The standalone local viewer uses HTTP; TLS embedders must set this to `https`.
    pub scheme: String,
    pub catalogue: Option<PathBuf>,
    scan_lock: Arc<Mutex<()>>,
    jobs: Arc<RwLock<BTreeMap<String, Value>>>,
}
impl BrainState {
    /// Construct state from an existing scan. No scan or filesystem write occurs.
    /// `authority` is the browser-facing host and optional port, without a scheme.
    pub fn new(project: PathBuf, snapshot: PathBuf, scan: Scan, authority: String) -> Self {
        Self {
            project,
            snapshot,
            scan: Arc::new(RwLock::new(scan)),
            authority,
            scheme: "http".into(),
            catalogue: None,
            scan_lock: Arc::new(Mutex::new(())),
            jobs: Arc::default(),
        }
    }
    /// Serialize UI and watch refreshes so publication and in-memory state agree.
    pub async fn refresh(&self) -> Result<Value> {
        let _guard = self.scan_lock.lock().await;
        let project = self.project.clone();
        let snapshot = self.snapshot.clone();
        let catalogue = self.catalogue.clone();
        let fresh = tokio::task::spawn_blocking(move || {
            crate::store::rescan_with_catalogue(&project, &snapshot, catalogue.as_deref())
        })
        .await??;
        let at = fresh.manifest["analyzedAt"].clone();
        *self.scan.write().await = fresh;
        Ok(at)
    }
}
/// Serve the bundled viewer and API below `/_laravel-brain/`.
/// The embedding application controls the listener; use a trusted local interface.
pub fn router(state: BrainState) -> Router {
    Router::new().fallback(handle).with_state(state)
}
fn response(status: u16, mime: &str, body: impl Into<Body>) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("Content-Type", mime)
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .body(body.into())
        .unwrap()
}
fn json_response(status: u16, value: Value) -> Response<Body> {
    response(status, "application/json", value.to_string())
}
fn error(status: u16, message: impl ToString) -> Response<Body> {
    json_response(status, json!({"error":message.to_string()}))
}
pub(crate) async fn handle(State(state): State<BrainState>, req: Request<Body>) -> Response<Body> {
    let host = req
        .headers()
        .get("host")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if host != state.authority {
        return error(
            403,
            "Host does not match the configured local viewer authority",
        );
    }
    let expected_origin = reqwest::Url::parse(&format!("{}://{}", state.scheme, state.authority))
        .map(|url| url.origin().ascii_serialization())
        .unwrap_or_default();
    let same_origin = |source: &str| {
        reqwest::Url::parse(source).ok().is_some_and(|url| {
            ["http", "https"].contains(&url.scheme())
                && url.origin().ascii_serialization() == expected_origin
        })
    };
    if let Some(origin) = req.headers().get("origin")
        && !origin.to_str().ok().is_some_and(same_origin)
    {
        return error(403, "Cross-origin requests are not allowed");
    }
    if req
        .headers()
        .get("sec-fetch-site")
        .is_some_and(|v| v == "cross-site")
    {
        return error(403, "Cross-site requests are not allowed");
    }
    let method = req.method().as_str().to_owned();
    let path = req.uri().path().to_owned();
    let params: BTreeMap<String, String> =
        serde_urlencoded::from_str(req.uri().query().unwrap_or("")).unwrap_or_default();
    if path == "/" {
        return Response::builder()
            .status(302)
            .header("Location", "/_laravel-brain/")
            .body(Body::empty())
            .unwrap();
    }
    let Some(path) = path
        .strip_prefix("/_laravel-brain/")
        .or_else(|| (path == "/_laravel-brain").then_some(""))
    else {
        return error(404, "Not found");
    };
    if path == "mcp" {
        if method != "POST" {
            return response(
                405,
                "application/json",
                json!({"error":"Stateless MCP supports POST; SSE sessions are not offered"})
                    .to_string(),
            );
        }
        if !req
            .headers()
            .get("content-type")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|h| h.split(';').next() == Some("application/json"))
        {
            return error(415, "MCP requires application/json");
        }
        if let Some(version) = req
            .headers()
            .get("mcp-protocol-version")
            .and_then(|h| h.to_str().ok())
            && !["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"].contains(&version)
        {
            return error(400, "Unsupported MCP protocol version");
        }
        let request = match to_bytes(req.into_body(), 1024 * 1024).await {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(value) => value,
                Err(_) => {
                    return json_response(
                        400,
                        json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}),
                    );
                }
            },
            Err(_) => return error(413, "Request too large"),
        };
        // The same lock and publication path serve viewer refresh, watch, and MCP rescan.
        let _guard = state.scan_lock.lock().await;
        let project = state.project.clone();
        let snapshot = state.snapshot.clone();
        let catalogue = state.catalogue.clone();
        return match tokio::task::spawn_blocking(move || {
            let mut fresh = None;
            let response = crate::mcp::request_with_refresh(&project, &snapshot, &request, || {
                let scan =
                    crate::store::rescan_with_catalogue(&project, &snapshot, catalogue.as_deref())?;
                let manifest = scan.manifest.clone();
                fresh = Some(scan);
                Ok(manifest)
            });
            (response, fresh)
        })
        .await
        {
            Ok((result, fresh)) => {
                if let Some(scan) = fresh {
                    *state.scan.write().await = scan;
                }
                if let Some(result) = result {
                    json_response(200, result)
                } else {
                    response(202, "application/json", Body::empty())
                }
            }
            Err(e) => error(500, e),
        };
    }
    // Browser mutations require proof of same origin. MCP clients may omit Origin,
    // but any Origin they supply is still validated above, per the MCP transport spec.
    if method == "POST" {
        let source = req
            .headers()
            .get("origin")
            .or_else(|| req.headers().get("referer"));
        if !source
            .and_then(|v| v.to_str().ok())
            .is_some_and(same_origin)
        {
            return error(403, "Cross-origin request blocked");
        }
    }
    let cookie = req
        .headers()
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let mut body = if method == "POST" {
        match to_bytes(req.into_body(), 1024 * 1024).await {
            Ok(bytes) if bytes.is_empty() => json!({}),
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(v) => v,
                Err(_) => return error(422, "Invalid JSON"),
            },
            Err(_) => return error(413, "Request too large"),
        }
    } else {
        Value::Null
    };
    if path == "api/stress-test" && body["includeCsrf"] == true && !cookie.is_empty() {
        let headers = body
            .as_object_mut()
            .unwrap()
            .entry("headers")
            .or_insert_with(|| json!({}));
        if headers.is_null() {
            *headers = json!({});
        }
        if let Some(headers) = headers.as_object_mut() {
            if !headers.keys().any(|k| {
                k.eq_ignore_ascii_case("x-csrf-token") || k.eq_ignore_ascii_case("x-xsrf-token")
            }) {
                for part in cookie.split(';') {
                    if let Some(token) = part.trim().strip_prefix("XSRF-TOKEN=") {
                        let decoded: BTreeMap<String, String> =
                            serde_urlencoded::from_str(&format!("token={token}"))
                                .unwrap_or_default();
                        if let Some(token) = decoded.get("token") {
                            headers.insert("X-XSRF-TOKEN".into(), json!(token));
                        }
                    }
                }
            }
            if !headers.keys().any(|k| k.eq_ignore_ascii_case("cookie")) {
                headers.insert("Cookie".into(), json!(cookie));
            }
        }
    }
    let result = dispatch(&state, &method, path, &params, body).await;
    match result {
        Ok(r) => r,
        Err(e) => error(400, e),
    }
}
async fn dispatch(
    state: &BrainState,
    method: &str,
    path: &str,
    p: &BTreeMap<String, String>,
    body: Value,
) -> Result<Response<Body>> {
    let get = |key: &str| p.get(key).map(String::as_str);
    if method == "POST" {
        return match path {
            "api/scan" => {
                let at = state.refresh().await?;
                Ok(json_response(
                    200,
                    json!({"success":true,"message":"Project scan completed successfully.","analyzedAt":at}),
                ))
            }
            "api/generate-rules" => {
                if !body.is_object() {
                    return Err("Rule generation requires a JSON object".into());
                }
                let request: GenerateRulesRequest = serde_json::from_value(body)?;
                let scan = state.scan.read().await;
                let (status, value) = crate::intelligence::generate_rules(
                    &scan,
                    &state.project,
                    &request.targets,
                    request.force,
                    false,
                )?;
                Ok(json_response(status, value))
            }
            "api/stress-test" => {
                let config: stress::Config = serde_json::from_value(body)?;
                let prepared = config.prepare().await?;
                let id = crate::digest(&format!("{:?}", Instant::now()));
                state
                    .jobs
                    .write()
                    .await
                    .insert(id.clone(), json!({"status":"running"}));
                let state = state.clone();
                let job = id.clone();
                tokio::spawn(async move {
                    let result = prepared.run().await;
                    state.jobs.write().await.insert(
                        job,
                        match result {
                            Ok(result) => json!({"status":"done","result":result}),
                            Err(e) => json!({"status":"failed","error":e.to_string()}),
                        },
                    );
                });
                Ok(json_response(200, json!({"jobId":id,"status":"running"})))
            }
            _ => Ok(error(404, "Unknown endpoint")),
        };
    }
    if method != "GET" && method != "HEAD" {
        return Ok(error(405, "Method not allowed"));
    }
    let scan = state.scan.read().await;
    if let Some(id) = path.strip_prefix("api/stress-test/") {
        return Ok(state
            .jobs
            .read()
            .await
            .get(id)
            .cloned()
            .map(|v| json_response(200, v))
            .unwrap_or_else(|| error(404, "Unknown stress job")));
    }
    let value = match path {
        ".graph-manifest.json" => Some(scan.manifest.clone()),
        "graph.json" => Some(serde_json::to_value(&scan.graph)?),
        "capabilities.json" => Some(scan.capabilities.clone()),
        "diagnostics.json" => Some(json!(scan.diagnostics)),
        "api/source" => {
            let path = crate::intelligence::source_path(&state.project, get("path").unwrap_or(""))?;
            Some(json!({"content":std::fs::read_to_string(path)?}))
        }
        "api/file-history" => Some(
            json!({"history":crate::history::file_history(&state.project,get("path").unwrap_or(""))?}),
        ),
        "api/usages" => {
            let result = crate::intelligence::usages(&scan.graph, get("nodeId").unwrap_or(""))?;
            if result.is_null() {
                return Err("Node not found".into());
            }
            Some(result)
        }
        "api/context" => {
            let value = crate::intelligence::context(
                &scan,
                &state.project,
                get("nodeId"),
                get("route"),
                get("budget").and_then(|s| s.parse().ok()).unwrap_or(6000),
            )?;
            if get("format") == Some("json") {
                Some(value)
            } else {
                return Ok(response(
                    200,
                    "text/markdown; charset=utf-8",
                    value["markdown"].as_str().unwrap_or("").to_owned(),
                ));
            }
        }
        "api/method-flow" => {
            let project = state.project.clone();
            let fresh = tokio::task::spawn_blocking(move || crate::scan(&project)).await??;
            let node = fresh
                .graph
                .nodes
                .iter()
                .find(|n| {
                    n.data["fqcn"].as_str() == get("fqcn")
                        && n.data["method"].as_str() == get("method")
                })
                .ok_or("Method not found")?;
            Some(json!({"flowSteps":node.data["flowSteps"],"declaringFqcn":node.data["fqcn"]}))
        }
        _ => None,
    };
    if let Some(value) = value {
        return Ok(json_response(200, value));
    }
    if let Some(id) = path
        .strip_prefix(".graph-")
        .and_then(|s| s.strip_suffix(".json"))
    {
        return Ok(scan
            .tabs
            .get(id)
            .map(|g| json_response(200, serde_json::to_value(g).unwrap()))
            .unwrap_or_else(|| error(404, "Tab not found")));
    }
    if path.starts_with("api/") || path.starts_with('.') || path.contains("..") {
        return Ok(error(404, "Not found"));
    }
    let asset = if path.is_empty() { "index.html" } else { path };
    if let Some((_, bytes)) = ASSETS.iter().find(|(p, _)| *p == asset) {
        let mime = if asset.ends_with(".html") {
            "text/html; charset=utf-8"
        } else if asset.ends_with(".js") {
            "text/javascript"
        } else if asset.ends_with(".css") {
            "text/css"
        } else if asset.ends_with(".svg") {
            "image/svg+xml"
        } else if asset.ends_with(".png") {
            "image/png"
        } else if asset.ends_with(".woff2") {
            "font/woff2"
        } else {
            "application/octet-stream"
        };
        return Ok(response(200, mime, *bytes));
    }
    Ok(StatusCode::NOT_FOUND.into_response())
}
