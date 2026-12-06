use sha2::{Digest, Sha256};
use std::{env, fs, io, path::Path};

fn sorted_entries(directory: &Path) -> io::Result<Vec<std::path::PathBuf>> {
    let mut entries = fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort();
    Ok(entries)
}

fn hash_sources(directory: &Path, hash: &mut Sha256) -> io::Result<()> {
    for path in sorted_entries(directory)? {
        if path.is_dir() {
            hash_sources(&path, hash)?;
        } else {
            hash.update(path.to_string_lossy().as_bytes());
            hash.update(fs::read(path)?);
        }
    }
    Ok(())
}

fn embed_assets(directory: &Path, root: &Path, entries: &mut Vec<String>) -> io::Result<()> {
    for path in sorted_entries(directory)? {
        if path.is_dir() {
            embed_assets(&path, root, entries)?;
        } else {
            let relative = path
                .strip_prefix(root)
                .expect("asset must be below the assets directory")
                .to_string_lossy()
                .replace('\\', "/");
            entries.push(format!(
                "({relative:?}, include_bytes!({:?}) as &'static [u8]),",
                path.canonicalize()?
            ));
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for path in ["src", "Cargo.lock", "Cargo.toml", "resources/assets"] {
        println!("cargo:rerun-if-changed={path}");
    }

    // Changing the engine or its dependency resolution invalidates saved scans.
    let mut engine = Sha256::new();
    hash_sources(Path::new("src"), &mut engine)?;
    engine.update(fs::read("Cargo.toml")?);
    engine.update(fs::read("Cargo.lock")?);
    println!("cargo:rustc-env=BRAIN_ENGINE_HASH={:x}", engine.finalize());

    let assets = Path::new("resources/assets");
    if !assets.join("index.html").is_file() {
        return Err(
            "Missing bundled viewer: restore resources/assets, or run npm run build in frontend"
                .into(),
        );
    }
    let mut entries = Vec::new();
    embed_assets(assets, assets, &mut entries)?;
    fs::write(
        Path::new(&env::var("OUT_DIR")?).join("assets.rs"),
        format!(
            "pub static ASSETS: &[(&str, &[u8])] = &[{}];",
            entries.join("\n")
        ),
    )?;
    Ok(())
}
