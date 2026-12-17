# Developer demo and verification

Brain is a local development tool. Native integration is opt-in and rejects
normal release builds; see the [development-only setup](USAGE.md#laravel-rust-integration).

## Try the demo

From a repository checkout, with Rust 1.99 or newer. No Node, PHP, database or application setup is needed.

```sh
./scripts/demo.sh
```

Open **http://127.0.0.1:5175/_laravel-brain/**. The demo uses a bundled Laravel Rust fixture. Explore its routes, models and lifecycle graph; select a node to inspect its source. Stop with Ctrl+C.

## Verify the package

```sh
./scripts/verify.sh
```

This checks formatting, Clippy, Rust tests, API docs and the packaged crate. It needs Rust with rustfmt and Clippy. The [verification guide](VERIFICATION.md) covers the optional viewer, MCP and pinned PHP reference checks.

Tests and their source fixtures ship with the crate. Demo scripts and development harnesses stay in this repository. A separate demo repository is unnecessary: the bundled example stays versioned with the behavior it demonstrates.

## Use your own project

```sh
cargo install --path . --locked
laravel-brain serve --project /absolute/path/to/rust-app --watch
```

The viewer assets are bundled. Scanning reads source; it does not compile or run the target application. Runtime-selected values and unsupported macros are reported as uncertain. Graphs use local JSON snapshots; no database is required.

Select a package containing `Cargo.toml`. Framework compatibility checks cover Laravel Rust 0.2.0, 0.3.0 and 0.4.0. Virtual workspace roots and combined multi-application graphs are not supported.

| Next step | Guide |
| --- | --- |
| CLI, native provider, MCP or database metadata | [Usage](USAGE.md) |
| Supported behavior and exclusions | [Parity](PARITY.md) |
| Make a change or prepare a release | [Contributing](../CONTRIBUTING.md) |
| Architecture and lessons for the Go port | [Porting notes](PORTING.md) |
