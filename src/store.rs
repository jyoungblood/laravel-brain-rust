//! Publish a complete snapshot with one atomic rename; a failed scan preserves the last good one.
use crate::{Result, graph::Scan};
use std::{fs, io::Write, path::Path};
/// Read a snapshot without checking which project owns it.
/// Use [`load_for_project`] when serving a user-selected project.
pub fn load(path: &Path) -> Result<Scan> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
/// Read a snapshot only if its recorded root matches the canonical project path.
pub fn load_for_project(path: &Path, project: &Path) -> Result<Scan> {
    let scan = load(path)?;
    let root = project.canonicalize()?;
    if scan.graph.meta["root"].as_str() != Some(root.to_string_lossy().as_ref()) {
        return Err("Snapshot belongs to a different project; rescan the selected project before using this store".into());
    }
    Ok(scan)
}
/// Atomically replace a snapshot and annotate changes relative to its predecessor.
/// Missing parent directories are created. A write failure preserves the old file.
pub fn save(path: &Path, scan: &mut Scan) -> Result<()> {
    if let Ok(old) = load(path)
        && old.graph.meta["root"] == scan.graph.meta["root"]
    {
        scan.manifest["previousAnalyzedAt"] = old.manifest["analyzedAt"].clone();
        if let Some(tabs) = scan.manifest["tabs"].as_array_mut() {
            for tab in tabs {
                let id = tab["id"].as_str().unwrap_or("");
                let status = match (old.tabs.get(id), scan.tabs.get(id)) {
                    (Some(a), Some(b)) if a.nodes == b.nodes && a.edges == b.edges => "unchanged",
                    (Some(_), _) => "changed",
                    _ => "new",
                };
                tab["changeStatus"] = status.into();
            }
        }
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut file, scan)?;
    file.write_all(b"\n")?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}
/// Reuse valid cached analysis, then atomically publish a complete snapshot.
/// Returns an error if input changes during scanning, preserving the previous file.
pub fn rescan(project: &Path, path: &Path) -> Result<Scan> {
    rescan_with_catalogue(project, path, None)
}
/// Changes to an explicitly supplied database catalogue also invalidate a scan.
pub fn input_fingerprint(project: &Path, catalogue: Option<&Path>) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(env!("BRAIN_ENGINE_HASH"));
    hash.update(crate::fingerprint(project)?);
    hash.update(crate::history::fingerprint(project));
    if let Some(path) = catalogue {
        hash.update(path.canonicalize()?.to_string_lossy().as_bytes());
        hash.update(fs::read(path)?);
    }
    Ok(format!("{:x}", hash.finalize()))
}
pub fn rescan_with_catalogue(
    project: &Path,
    path: &Path,
    catalogue: Option<&Path>,
) -> Result<Scan> {
    rescan_with_options(project, path, catalogue, false)
}
/// Force a cold rebuild for differential verification or discarding the disposable cache.
pub fn rescan_with_options(
    project: &Path,
    path: &Path,
    catalogue: Option<&Path>,
    full: bool,
) -> Result<Scan> {
    let before = input_fingerprint(project, catalogue)?;
    let previous = (!full)
        .then(|| load_for_project(path, project).ok())
        .flatten();
    if let Some(mut scan) = previous.clone()
        && scan
            .analysis_cache
            .as_ref()
            .is_some_and(|c| c.engine == env!("BRAIN_ENGINE_HASH") && c.input_fingerprint == before)
    {
        scan.manifest["analysis"] = serde_json::json!({"mode":"unchanged","analyzedFunctions":0,"reusedFunctions":scan.analysis_cache.as_ref().unwrap().functions.len(),"reason":"all content and history fingerprints unchanged"});
        // Guard the fast path too: a concurrent edit cannot publish a stale success.
        if before != input_fingerprint(project, catalogue)? {
            return Err("Source changed during scan; previous snapshot retained. Retry.".into());
        }
        save(path, &mut scan)?;
        return Ok(scan);
    }
    let mut scan = crate::scan_cached(
        project,
        previous.as_ref().and_then(|s| s.analysis_cache.as_ref()),
    )?;
    if let Some(path) = catalogue {
        crate::catalogue::apply_file(&mut scan, path)?;
    }
    if before != input_fingerprint(project, catalogue)? {
        return Err("Source changed during scan; previous snapshot retained. Retry.".into());
    }
    if let Some(cache) = scan.analysis_cache.as_mut() {
        cache.input_fingerprint = before;
    }
    save(path, &mut scan)?;
    Ok(scan)
}
