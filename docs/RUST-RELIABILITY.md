# Rust reliability

See [PARITY.md](PARITY.md) for upstream coverage and exclusions, and [VERIFICATION.md](VERIFICATION.md) for checks you can run.

## Supported operation

The scanner reads a selected Cargo library or binary, its declared modules, and declared in-project path dependency sources. It reports other targets instead of silently presenting a combined multi-application graph. It does not compile the application, run build scripts, expand arbitrary procedural macros by executing them, or inspect a compiled binary.

Snapshots are written atomically as JSON. Incremental scans reuse safe facts and fall back to rebuilding when needed; `scan --full` is the clean comparison. Database catalogue inspection is optional and separate from storage. SQLite tests use temporary files; no user SQLite setup is needed. Live database checks use disposable fixtures, never an application database.

The port covers the native equivalents of upstream graph, route/model, lifecycle, service/container, view, HTTP/cache/query, security, history, context and MCP behavior. PHP-only SDKs and language mechanisms without a Rust counterpart have individual exclusions with source evidence. Optional database graph storage is explicitly excluded by design. Additional language ports are separate projects.

## What the output establishes

A literal route, resolved method or declared model relationship is source evidence. A runtime-selected job, injected implementation or callback can have several possible targets. The graph records known candidates and uncertainty; it cannot prove which branch ran in a particular request.

For example, if two branches configure different HTTP hosts, the result must not claim that the final source branch's host is certain. Regression tests now enforce this for conditionals, matches, potentially empty loops and callbacks. Unknown settings remain unknown. A custom macro whose expansion is unavailable likewise cannot be treated as an empty implementation.

Security findings are bounded source checks and optional imported reports. No findings does not prove security; an absent call edge does not prove dead code. This is the same distinction between source analysis and runtime proof that applies to the original package, not outstanding translated-test work.

## Verification scope

The maintained verification commands, final run counts, native fixture compilation, MCP client checks, UI checks and package results are recorded in VERIFICATION.md. The lifecycle fixture compiles against actual Laravel Rust 0.2.0; source tests also include intentionally incomplete examples to verify honest uncertainty. The full repository gate compiles both native fixtures.

User acceptance confirmed PNG export and resizing. Automated DOM/geometry checks do not claim cross-browser pixel identity. The recorded local runs used macOS. Check CI results for other platforms; those runs are not implied by the local evidence. MCP supports stdio and stateless HTTP, not stateful SSE subscriptions.
