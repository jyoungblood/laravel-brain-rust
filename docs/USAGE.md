# Using Laravel Brain (Rust)

## Scan and serve

Install the CLI from crates.io with Rust 1.99 or newer:

```sh
cargo install laravel-brain --locked
laravel-brain serve --project /absolute/path/to/rust-app --watch
```

Open <http://127.0.0.1:5175/_laravel-brain/>. Select a package directory containing `Cargo.toml`; virtual workspace roots are not supported. Framework compatibility checks cover Laravel Rust 0.2.0, 0.3.0 and 0.4.0. Plain Rust declarations and calls can also be inspected, but framework adapters drive route and model discovery.

The scanner reads source without compiling or running the target. It does not load `.env`, run build scripts, or execute procedural macros. Runtime-selected values and unavailable macro expansions remain uncertain in the graph.

Snapshots default to `.brain/snapshot.json` under the **current working directory**, independently of `--project`. Use an explicit `--store` when working with several projects. Snapshots contain source text; keep them in local development storage.

Unchanged scans reuse the snapshot. Compatible edits reuse function analysis, with a full rebuild when structural inputs or call edges change. Add `--full` to bypass the cache. [Incremental scanning](INCREMENTAL-AND-UPSTREAM.md) explains the boundary.

## Install from source

To use a repository checkout instead of the published package:

```sh
git clone https://github.com/jyoungblood/laravel-brain-rust.git
cd laravel-brain-rust
cargo install --path . --locked
```

If you already have a checkout, run the install command from its root. Add
`--features database` to include database metadata support:

```sh
cargo install --path . --locked --features database
```

## Commands

```sh
laravel-brain scan --project /path/to/app --output graph.json
laravel-brain scan --project /path/to/app --watch --interval 3
laravel-brain export-context --project /path/to/app --route /api/orders --budget 6000
laravel-brain export-context --project /path/to/app --node 'fn::crate::services::load' --format json
laravel-brain generate-rules --project /path/to/app --dry-run
laravel-brain generate-rules --project /path/to/app --target claude
laravel-brain mcp --project /path/to/app
```

Context export, rule generation and MCP read the stored scan; pass the same `--store` as the scan command. Existing rules are preserved unless `--force` is explicit. `generate-rules --dry-run` lists the eight output targets. The `brain:scan`, `brain:export-context` and `brain:generate-rules` aliases are available.

MCP supports stdio JSON lines and stateless HTTP at `/_laravel-brain/mcp` on the viewer server. Configure the executable as `laravel-brain` with arguments `mcp --project /path/to/app --store /absolute/path/to/snapshot.json`. Its ten tools use the viewer's graph. No model or API key is needed.

## Laravel Rust integration

Make Brain an optional application dependency and enable it only for development.
Keep `brain` out of your application's default features. Match the provider
feature to the application's Laravel Rust minor. Each minor has a separate
`ServiceProvider` trait.

| Laravel Rust | Brain feature |
| --- | --- |
| 0.2 | `laravel` |
| 0.3 | `laravel-0-3` |
| 0.4 | `laravel-0-4` |

The example uses 0.2. For 0.3 and 0.4, use Brain 0.1.2 or later and
substitute the matching feature.

```toml
[dependencies]
laravel-brain = { version = "0.1.2", optional = true, features = ["laravel"] }

[features]
brain = ["dep:laravel-brain"]
```

For a local checkout, replace `version = "0.1.2"` with `path = "../brain-rust"`
(adjust the path to your checkout). Keep the optional dependency and feature settings.

Guard both construction and registration in the application's provider list:

```rust,ignore
// Inside Application::configure()'s builder chain:
.with_providers(|providers| {
    #[cfg(all(debug_assertions, feature = "brain"))]
    {
        let brain = laravel_brain::laravel::BrainServiceProvider::new(
            "/absolute/path/to/app",
            "/absolute/path/to/app/.brain/snapshot.json",
            "127.0.0.1:8000", // browser Host, including port
        ).expect("initialize development Brain viewer");
        providers.add(brain);
    }
})
```

Run the application with `cargo run --features brain` during development. Build
production with `cargo build --release` without that feature; Brain is then absent
from the application's build. Do not use `--all-features` for that production build.
If any native provider feature is accidentally included in a normal release build,
compilation fails with a development-only error. This guard uses Rust's
`debug_assertions` configuration; do not enable debug assertions in production.
Bind the development application to `127.0.0.1` or `::1`, not a public interface.

Rust's `[dev-dependencies]` is for tests, examples and benchmarks, so it cannot
supply the provider to normal application code. The optional feature is the native
integration pattern. The standalone CLI needs no application dependency at all.

For HTTPS development, call `.with_https()` on the provider. Direct Axum integrations set `BrainState.scheme` to `https`. Viewer POSTs require a matching Origin or Referer; command-line HTTP callers must supply it too. MCP clients may omit Origin, but a supplied Origin must match the configured scheme, host and port.

The stress panel sends real requests. Its Base URL must point to a disposable target app, not the standalone viewer. Native installation uses the app's origin by default.

## Database metadata

Source scans do not connect to databases. Add a catalogue explicitly:

```sh
cargo install laravel-brain --locked --features database
# Set BRAIN_DATABASE_URL to a metadata/read-only connection.
laravel-brain catalogue --output catalogue.json
laravel-brain serve --project /path/to/app --catalogue catalogue.json
```

Catalogues contain columns, indexes and foreign keys. SQLite row counts remain unknown; MySQL/PostgreSQL statistics are estimates. The catalogue scanner never reads `.env` or selects application rows. Graph snapshots remain JSON files. [Verification](VERIFICATION.md) distinguishes routine SQLite checks from optional server checks.

## Source-analysis configuration

Disable cache-operation extraction in the scanned package's Cargo manifest:

```toml
[package.metadata.laravel-brain.cache-operations]
enabled = false
```

Import an existing SARIF, Semgrep, cargo-audit or generic findings report:

```toml
[package.metadata.laravel-brain]
security-reports = [".brain/security.json"]
```

Reports must remain inside the scanned package. A rescan fingerprints and rereads them. Invalid reports and failed scanner reports reject the refresh and retain the previous snapshot. Laravel Brain imports reports; it does not execute an external scanner. See [supported analysis and configuration](HARDENING.md).


## Readable tab links

The viewer uses links such as `?tab=get-api-tickets`. Commands, schedules and
other categories receive a category prefix. Colliding readable names receive a
stable internal-ID suffix; ordering the manifest differently does not change it.
Existing hashed tab bookmarks still work and open the same graph. Opening an old
bookmark replaces its URL in place without adding a browser-history entry.
Graph IDs, snapshot files and MCP tab identifiers remain unchanged.
