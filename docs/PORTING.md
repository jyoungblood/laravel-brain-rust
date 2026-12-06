# Architecture and porting lessons

## Baseline and architecture

This is a direct Laravel Brain port intended for review by the Brain maintainers. Preserve the viewer and observable behaviors; replace PHP parsing/framework discovery with Rust source discovery. Upstream is pinned at `07df09a40269db5bdac7ec242141bb825eae4e51`. No application binary or runtime route dump is used by this scanner.

Layers:

1. `extract/source*`: Cargo/module discovery, `syn` syntax tree, import/symbol/type heuristics, Laravel Rust adapters, flow/effect extraction.
2. `graph.rs`, `lib.rs`: normalized nodes/edges, original viewer metadata, tab splitting and explicit diagnostics/capabilities.
3. `store.rs`: atomic file snapshot, source-change fingerprint, failure retention, previous-scan change labels.
4. `intelligence.rs`, `history.rs`: shared context, usages, rules and Git facts.
5. `api.rs`, `mcp.rs`, `main.rs`, `laravel.rs`: HTTP, stdio MCP, CLI and optional native framework integration.
6. `frontend/`: actual upstream UI. `build.rs` embeds prebuilt assets for a self-contained installed Rust package.

Stable node IDs derive from Rust symbol paths and routes. Tab filenames use a stable digest. Determinism tests exclude timestamps and previous-scan comparisons. Source snippets for exported context come from the snapshot, while the source/flow inspection endpoints read current source. Snapshots contain source text and belong in local development storage.

## Evidence gained

A compiler check alone did not detect incompatible viewer data. Rendering every generated fixture node through the real Sidebar in light/dark themes exposed an event metadata shape mismatch. Fixing the backend contract preserved the original UI. Checking the actual frontend stress payload exposed nullable body handling and CSRF forwarding requirements that a hand-written simplified API test missed.

The test target must exercise actual framework syntax. The lifecycle fixture compiles against `laravel-rust = 0.2.0` with its own Cargo.lock. `scripts/prepare-fixtures.sh` materializes its manifest from `Cargo.toml.in`; keeping the template allows Cargo to include the fixture source in the crate. Full repository verification also compiles the separate route/model application; current results are recorded in VERIFICATION.md. Application scans never invoke that compiler: compile checks are a separate fixture-development gate. A test adds a failing build script and verifies changed source still scans with no target artifacts.

The local Workhole app is a useful large source corpus, not a safe integration sandbox. Its source was scanned read-only. A saved historical route registration dump was used only as a comparison oracle; no Workhole binary, request, migration, mail or stress job was executed. One framework-generated workflow route in that dump has no application source declaration.

## Differential testing

`fixtures/php-lifecycle` and `fixtures/lifecycle` represent overlapping application behavior in PHP and Rust. `scripts/upstream-oracle.php` runs the real pinned PHP ProjectAnalyzer without booting an application or connecting to its database. `scripts/compare-oracle.py` compares a deliberately narrow normalized contract: two routes, four lifecycle links, two model relationships, one cache operation and a loop-query warning. PHP class listener and Rust event-handler identities are mapped explicitly. It does not prove all edges, all metadata, all PHP fixtures or all framework integrations equivalent.

To regenerate rather than silently overwrite the baseline:

```sh
# In a separate checkout of the exact upstream commit, install its locked Composer dependencies.
# That upstream lock currently requires PHP >= 8.4.1.
php scripts/upstream-oracle.php /path/to/pinned/upstream artifacts/upstream-lifecycle.json
python3 scripts/compare-oracle.py --record-upstream artifacts/upstream-lifecycle.json
./scripts/prepare-fixtures.sh /tmp/brain-fixtures
cargo run --locked -- scan --project /tmp/brain-fixtures/lifecycle --store artifacts/lifecycle.json
python3 scripts/compare-oracle.py
```

Review changes to the expected JSON as contract changes. Keep the upstream hash fixed when changing only a native collector. UI fidelity checks hash every original src/public file, exempting eight declared adaptations. Production builds use locked, patched dependencies; package upgrades can change appearance despite identical application source, so browser acceptance remains necessary.

## Roadmap and reuse

First share this Rust port with the Brain maintainers, then build a Go port. Use the two implementations to identify repeatable work for Polyforge, a separate package-porting orchestrator. No Go implementation is part of this repository.

For the Go port, keep `frontend/`, its API payloads, fixture expectations and the parity ledger shared. Implement language parsing, framework registration patterns, package installation and commands natively. Reuse graph transformations only when their semantics are demonstrated by fixtures. Reevaluate each PHP-only exclusion against the Go framework before deciding what applies.

For each change: state observable behavior; extend the paired fixture; run the pinned oracle where applicable; implement the native adapter; check full JSON shape against the viewer; test an installed package in a tiny native app; update the ledger with evidence and remaining limitations. Add adversarial fixture cases for aliases, macros, shadowing, loops, dynamic registration, failed scans and path boundaries. An unchecked box stays unchecked even when a nearby feature works.

The Spatie reports ([Rust](https://spatie.be/blog/weve-brought-our-packages-to-rust), [Go](https://spatie.be/blog/weve-brought-our-packages-to-go)) are useful examples of carrying package behavior and tests into native ecosystems. They are reference material, not evidence that this analyzer has equivalent behavior. The reusable Polyforge output here is the pinned baseline, native test fixture, differential contract, shared viewer, install gate and explicit evidence ledger. Defer generalized orchestration until the Go port reveals which steps actually repeat.

## What the screenshot comparison changed

Renderer-source fidelity and successful DOM rendering were necessary but insufficient. They did not validate graph contents. A request with 52 nodes was inflated by unrelated model associations; an ERD with only nine links omitted eleven query-builder relationships. Fixing collection and splitting restored all twenty relationships from the PHP app and removed transaction leakage. A geometry test now checks the independently collected shared graph in both orientations, with only language-specific IDs/order normalized. Four remaining extra model cards are actual Rust-only Timeline models.

Keep class registration, executable call edges, ERD relationships and invocation-region ownership separate. Never infer that an actor User parameter makes User the subject of every policy. Exercise model flags and generated relationship accessors in the compileable fixtures. Any future port must pass semantic graph tests before a successful renderer smoke test can count as UI parity evidence.

## Dynamic analysis and security follow-up

The source-only boundary supports more analysis than the initial implementation provided: macro arguments, bounded forwarding, scoped aliases, callbacks, possible trait targets and finite view choices can be inspected without executing target code. Security rules now track request data and distinguish parameter binding, field selection and validated inputs. Use `tests/hardening.rs` and `docs/HARDENING.md` as the cross-runtime contract for the Go port. Do not turn a possible dispatch edge or syntax-only raw-template warning into a confirmed runtime fact. Workhole exposed false alarms from prelude imports, constructed throttles, checked in-handler rate limits and authenticated extractors; each now has a regression test.

## Rust closure lessons — 2026-12-05

Compilable fixtures and real integration clients catch failures that parser fixtures miss. Live PostgreSQL exposed SQLx Any decoding of identifier/domain types; the official MCP SDK checked protocol negotiation and rescan configuration persistence. Include partial/expression/covering indexes, read-only users, failed refreshes, and cleanup in disposable database tests. Test packaged binaries from outside the checkout, and expose uncertainty in the product instead of relying on a separate ledger. Current evidence is in VERIFICATION.md and supported boundaries in RUST-RELIABILITY.md.
