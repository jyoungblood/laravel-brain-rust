<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="art/laravel-brain-mark.png"/>
    <img src="https://raw.githubusercontent.com/laramint/laravel-brain/v2.x/art/banner.png" alt="Laravel Brain" width="300px"/>
  </picture>
</p>

<p align="center">
  <strong>Visualize your Laravel application's full request lifecycle as an interactive graph.</strong><br/>
  Understand how routes, controllers, services, models, jobs, events, commands, and channels connect — in seconds.
</p>


---

Explore your Rust application's request lifecycle as an interactive graph.

Follow routes through handlers, services, models, jobs and events using
[Laravel Brain](https://github.com/laramint/laravel-brain)'s original viewer,
backed by a Rust source analyzer. Includes a CLI, MCP tools and optional
Laravel Rust integration.

Brain is a local development tool. Native integration is opt-in and rejects
normal release builds; see the [development-only setup](docs/USAGE.md#laravel-rust-integration).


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

This checks formatting, Clippy, Rust tests, API docs and the packaged crate. It needs Rust with rustfmt and Clippy. The [verification guide](docs/VERIFICATION.md) covers the optional viewer, MCP and pinned PHP reference checks.

Tests and their source fixtures ship with the crate. Demo scripts and development harnesses stay in this repository. A separate demo repository is unnecessary: the bundled example stays versioned with the behavior it demonstrates.

## Use your own project

```sh
cargo install --path . --locked
laravel-brain serve --project /absolute/path/to/rust-app --watch
```

The viewer assets are bundled. Scanning reads source; it does not compile or run the target application. Runtime-selected values and unsupported macros are reported as uncertain. Graphs use local JSON snapshots; no database is required.

Select a package containing `Cargo.toml`. Laravel Rust **0.2.0** is the tested framework version. Virtual workspace roots and combined multi-application graphs are not supported.

| Next step | Guide |
| --- | --- |
| CLI, native provider, MCP or database metadata | [Usage](docs/USAGE.md) |
| Supported behavior and exclusions | [Parity](docs/PARITY.md) |
| Make a change or prepare a release | [Contributing](CONTRIBUTING.md) |
| Architecture and lessons for the Go port | [Porting notes](docs/PORTING.md) |

## Attribution

The viewer comes from Laravel Brain at `07df09a40269db5bdac7ec242141bb825eae4e51`. Original code and design belong to its contributors. This port replaces PHP discovery with Rust analysis and retains the upstream MIT attribution. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
