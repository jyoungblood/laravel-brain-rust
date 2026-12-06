# Historical final-review findings — 2026-12-05

This is a historical defect record, superseded by [VERIFICATION.md](../VERIFICATION.md) for current verification. Earlier references to untranslated applicable tests are obsolete: **674 original declarations are covered, 236 have reviewed exclusions, and zero remain pending** out of **910 declarations / 941 reference runs**.

## Defects corrected

- MCP argument names, filtering and response shapes now follow the supported upstream contracts.
- Failed security report executions reject refresh and preserve the prior snapshot.
- Watch mode recovers after invalid source edits and fingerprints templates, package metadata and supplied catalogues.
- Project/snapshot mismatches are rejected; additional Cargo targets are reported explicitly.
- Context exports include specific unresolved analysis notes.
- Later original-test translations corrected lifecycle, resource, route/model, query/cache/HTTP and graph behavior. Final scope regressions prevent match arms, potentially empty loops and callbacks from falsely establishing HTTP settings.

## Plain-language meaning of dynamic behavior

A function might accept a callback and call it without revealing which function the caller supplied. A job may be selected from runtime configuration. A custom macro can generate declarations that do not exist in the source text. In these situations the scanner can retain known dependencies and report uncertainty, but cannot truthfully invent a unique target.

This does not mean applicable upstream tests remain deferred. All such cases have translations; language/framework exclusions have individual source evidence in the [inventory](../upstream-case-inventory.json). The original PHP analyzer also records unresolved dispatches and unfollowable references. A detector for every unconventional application pattern would be a separate feature.

## Current scope decisions

Scanning reads the selected Cargo target, declared modules and declared in-project path dependency sources. It neither compiles nor executes the scanned application. Graphs remain atomic JSON; database graph storage was explicitly excluded by the user. Database catalogue inspection is optional. PHP-specific SDKs and mechanisms without a Laravel Rust 0.2 equivalent are excluded, rather than represented with fabricated APIs.

User acceptance confirmed PNG export and resizing. Browser automation was not used. Current native fixture, integration, MCP, UI and package results—including any environment limits—belong in VERIFICATION.md. Historical run counts here have been removed to avoid presenting earlier partial runs as the final combined result.
