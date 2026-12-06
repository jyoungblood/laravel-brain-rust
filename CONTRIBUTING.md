# Contributing

## Make a change

Run `./scripts/verify.sh` before sending a change. It checks the Rust package without Node, PHP or a running database. Run `./scripts/verify.sh --full` when changing framework fixtures, the viewer, API payloads or upstream behavior mappings; this also needs Node/npm and Python 3.

Keep changes focused. Parser tests should describe observable graph behavior and include the relevant negative case. Use real Laravel Rust syntax in the compilable fixtures. Fixture manifests are stored as `Cargo.toml.in` so Cargo includes their source in the crate. Run `./scripts/prepare-fixtures.sh /tmp/brain-fixtures` to create standalone Cargo projects for manual compilation or scanning.

Some parser-only fixtures deliberately contain unresolved or invalid source; they must not become a reason to compile scanned applications.

## Repository layout

| Path | Purpose |
| --- | --- |
| `src/extract/` | Source discovery, framework adapters and graph extraction |
| `src/graph/`, `src/graph.rs` | Graph traversal and viewer metadata |
| `src/api.rs`, `src/mcp.rs`, `src/main.rs` | HTTP, MCP and CLI entry points |
| `src/laravel.rs` | Optional native service provider |
| `tests/`, `fixtures/` | Regression tests and portable source fixtures |
| `resources/assets/` | Prebuilt viewer shipped in the crate |
| `frontend/` | Viewer source and development tests; repository only |
| `scripts/` | Verification and demo tools; repository only |
| `docs/` | Usage, supported behavior and upstream provenance |
| `artifacts/` | Local generated output; do not distribute |

Keep the demo in this repository so each revision uses the matching fixture and analyzer. Split it into a separate repository only if it becomes a separately maintained application.

## Viewer changes

See [frontend/README.md](frontend/README.md). Rebuild committed assets after changing source or dependencies. Preserve the upstream source hashes and document intentional adaptations in `docs/upstream-frontend.json`; do not reset the baseline to hide a change.

The Rust tests, viewer tests and upstream mapping answer different questions. A mapping proves that a source case has been accounted for; executing its assertions supplies behavior evidence. A successful DOM test does not replace a human check of the demo's rendering and interactions.

## Prepare a release

1. Run `./scripts/verify.sh --full` from a clean checkout. Inspect the demo in a browser.
2. Review the packaged file list and the supported framework/toolchain versions. Keep tests, required fixtures and attribution in the crate; omit local output and development harnesses.
3. Agree the crate name, repository URL and publisher ownership with the Brain maintainers. Add the confirmed repository metadata to `Cargo.toml`.
4. Update the version and release notes, then run `cargo publish --dry-run --locked`. Publish only after maintainer agreement.

No package has been published by this preparation work. Existing upstream exclusions are explicit in [PARITY.md](docs/PARITY.md). Reassess language-specific exclusions for the Go port instead of copying them automatically.
