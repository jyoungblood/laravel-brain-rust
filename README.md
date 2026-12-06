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

This is a Rust fork of the original [LaraMint\LaravelBrain](https://github.com/laramint/laravel-brain) package at [v2.7.1](https://github.com/laramint/laravel-brain/releases/tag/v2.7.1)

## Installation

Requires Rust 1.99 or newer.

```sh
cargo install laravel-brain --locked
laravel-brain serve --project /absolute/path/to/rust-app --watch
```

Open **http://127.0.0.1:5175/_laravel-brain/** to explore your project.
The viewer is bundled; no Node, PHP or database setup is needed.

Brain is a local development tool. The standalone CLI needs no application
dependency. For optional native integration, follow the
[development-only setup](docs/USAGE.md#laravel-rust-integration).

See [usage and source installation](docs/USAGE.md) or
[developer demo and verification](docs/DEVELOPER-DEMO.md).

## What is LaraMint\LaravelBrain?

LaraMint\LaravelBrain is a zero-config developer tool that analyzes your Laravel codebase and renders an interactive node graph of your application's architecture. It traces every route through its controller, services, repositories, models, jobs, events, Artisan commands, scheduled tasks, broadcast channels, and Filament panels — giving you a bird's-eye view of the entire application without reading a single line of code.

<p align="center">
  <img src="https://raw.githubusercontent.com/laramint/laravel-brain/v2.x/art/example.png" alt="Laravel Brain"/>
</p>

## License

Original code and design belong to the Laravel Brain contributors. This port replaces PHP discovery with Rust analysis and retains the upstream MIT attribution. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
