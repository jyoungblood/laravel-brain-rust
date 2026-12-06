# Historical completion audit — 2026-12-05

This records an earlier review, not outstanding work. Current results and reproducible commands are in [VERIFICATION.md](../VERIFICATION.md).

That review found and fixed MCP argument/result mismatches, failed SARIF executions being treated as empty findings, watch processes exiting on invalid edits, incomplete watch fingerprints, snapshots from a different selected project, and Cargo binary target discovery. Context exports gained concrete analysis notes.

Subsequent work completed incremental scanning and all applicable pinned original behavior coverage: **674 covered declarations, 236 reviewed exclusions, zero pending**, from **910 declarations / 941 reference runs**. The [inventory](../upstream-case-inventory.json) contains exact reasons and provenance; [PARITY.md](../PARITY.md) describes current scope.

File graph storage is the user's explicit choice. Combining independent Cargo applications is not required. PHP-specific language/framework contracts without a native Rust counterpart have documented exclusions. Source uncertainty is reported honestly rather than counted as proof of runtime behavior. No Go/PHP implementation work belongs to this Rust verification effort.
