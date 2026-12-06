//! Import explicit scanner reports without executing anything from the scanned project.
use crate::{Result, graph::Graph};
use serde_json::{Value, json};
use std::{fs, path::Path};
pub fn configured(manifest: &toml::Value) -> Result<Vec<&str>> {
    let Some(value) = manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|p| p.get("laravel-brain"))
        .and_then(|p| p.get("security-reports"))
    else {
        return Ok(vec![]);
    };
    value
        .as_array()
        .ok_or("security-reports must be an array")?
        .iter()
        .map(|v| {
            v.as_str()
                .ok_or_else(|| "security-reports entries must be paths".into())
        })
        .collect()
}
pub fn read(root: &Path, file: &str) -> Result<Vec<u8>> {
    use std::io::Read;
    let root = root.canonicalize()?;
    let path = root.join(file).canonicalize()?;
    if !path.starts_with(root) || !path.is_file() {
        return Err("Security report must be a file inside the scanned project".into());
    }
    let mut bytes = vec![];
    fs::File::open(path)?
        .take(16_777_217)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 16_777_216 {
        return Err("Security report exceeds 16 MiB".into());
    }
    Ok(bytes)
}
pub fn apply(root: &Path, graph: &mut Graph, report: &Value, label: &str) -> Result<usize> {
    if report["errors"]
        .as_array()
        .is_some_and(|errors| !errors.is_empty())
    {
        return Err("External scanner reported errors; refusing to present incomplete output as a successful scan".into());
    }
    let mut findings = vec![];
    if let Some(rows) = report["findings"].as_array() {
        findings.extend(rows.iter().cloned());
    } else if let Some(runs) = report["runs"].as_array() {
        for run in runs {
            if run["invocations"].as_array().is_some_and(|invocations| {
                invocations.iter().any(|invocation| {
                    invocation["executionSuccessful"] == false
                        || [
                            "toolExecutionNotifications",
                            "toolConfigurationNotifications",
                        ]
                        .iter()
                        .any(|key| {
                            invocation[key].as_array().is_some_and(|notifications| {
                                notifications.iter().any(|n| n["level"] == "error")
                            })
                        })
                })
            }) {
                return Err("SARIF scanner failed; previous snapshot retained rather than treating failed analysis as clean".into());
            }
            for result in run["results"]
                .as_array()
                .ok_or("SARIF run is missing results")?
            {
                let location = &result["locations"][0]["physicalLocation"];
                findings.push(json!({"file":location["artifactLocation"]["uri"],"line":location["region"]["startLine"],"ruleId":result["ruleId"],"message":result["message"]["text"],"severity":match result["level"].as_str(){Some("error")=>"high",Some("note"|"none")=>"low",_=>"medium"}}));
            }
        }
    } else if let Some(rows) = report["results"].as_array() {
        // Semgrep's native JSON report.
        for row in rows {
            findings.push(json!({"file":row["path"],"line":row["start"]["line"],"ruleId":row["check_id"],"message":row["extra"]["message"],"severity":match row["extra"]["severity"].as_str(){Some("ERROR")=>"high",Some("INFO")=>"low",_=>"medium"}}));
        }
    } else if let Some(rows) = report["vulnerabilities"]["list"].as_array() {
        for row in rows {
            findings.push(json!({"dependency":row["package"],"ruleId":row["advisory"]["id"],"message":row["advisory"]["title"],"severity":"high","url":row["advisory"]["url"]}));
        }
        // Keep informational audit warnings visible too.
        if let Some(warnings) = report["warnings"].as_object() {
            for (kind, rows) in warnings {
                for row in rows.as_array().ok_or("Invalid cargo-audit warnings")? {
                    findings.push(json!({"dependency":row["package"],"ruleId":row["advisory"]["id"].as_str().unwrap_or(kind),"message":row["advisory"]["title"].as_str().unwrap_or(kind),"severity":"low"}));
                }
            }
        }
    } else {
        return Err(
            "Unrecognized security report; expected findings, SARIF, Semgrep or cargo-audit JSON"
                .into(),
        );
    }
    let count = findings.len();
    for finding in findings {
        let rule = finding["ruleId"].as_str().ok_or("Finding missing ruleId")?;
        let message = finding["message"]
            .as_str()
            .ok_or("Finding missing message")?;
        let line = finding["line"].as_u64();
        let file = finding["file"]
            .as_str()
            .and_then(|p| crate::intelligence::source_path(root, p).ok())
            .and_then(|p| {
                p.strip_prefix(root)
                    .ok()
                    .map(|p| p.to_string_lossy().into_owned())
            });
        let target = file.as_ref().and_then(|file| {
            graph
                .nodes
                .iter()
                .filter(|n| {
                    n.data["file"] == *file
                        && n.data["startLine"]
                            .as_u64()
                            .zip(n.data["endLine"].as_u64())
                            .is_some_and(|(start, end)| {
                                line.is_some_and(|line| line >= start && line <= end)
                            })
                })
                .min_by_key(|n| {
                    n.data["endLine"].as_u64().unwrap() - n.data["startLine"].as_u64().unwrap()
                })
                .map(|n| n.id.clone())
        });
        let id = target.unwrap_or_else(|| {
            format!(
                "external-security::{}",
                crate::digest(&format!("{label}:{file:?}:{}", finding["dependency"]))
            )
        });
        if !graph.nodes.iter().any(|n| n.id == id) {
            let name = finding["dependency"]["name"]
                .as_str()
                .map(|name| format!("Dependency: {name}"))
                .unwrap_or_else(|| {
                    format!("Security report: {}", file.as_deref().unwrap_or(label))
                });
            graph.node(&id,"service",name,json!({"file":file,"line":line,"dependency":finding["dependency"],"externalReport":label,"sourceLanguage":"rust"}));
        }
        let severity = finding["severity"]
            .as_str()
            .filter(|s| ["critical", "high", "medium", "low"].contains(s))
            .unwrap_or("medium");
        let issue = json!({"id":crate::digest(&finding.to_string()),"type":rule,"ruleId":rule,"severity":severity,"message":message,"file":file,"line":line,"evidence":"external scanner report; freshness and completeness depend on its producer","report":label});
        let node = graph.nodes.iter_mut().find(|n| n.id == id).unwrap();
        if !node.data["security"].is_object() {
            node.data["security"] = json!({"exposure":"","riskLevel":severity,"issues":[]});
        }
        if !node.data["security"]["issues"].is_array() {
            node.data["security"]["issues"] = json!([]);
        }
        node.data["security"]["issues"]
            .as_array_mut()
            .unwrap()
            .push(issue);
        let ranks = ["none", "low", "medium", "high", "critical"];
        let old = ranks
            .iter()
            .position(|r| node.data["security"]["riskLevel"] == *r)
            .unwrap_or(0);
        if ranks.iter().position(|r| *r == severity).unwrap_or(0) > old {
            node.data["security"]["riskLevel"] = json!(severity);
        }
    }
    graph.aggregate_security();
    Ok(count)
}
