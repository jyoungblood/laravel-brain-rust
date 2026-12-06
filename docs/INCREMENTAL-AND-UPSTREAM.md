# Incremental scans and original behavior coverage

Current execution results are maintained in [VERIFICATION.md](VERIFICATION.md). The pinned reference is `laramint/laravel-brain@07df09a40269db5bdac7ec242141bb825eae4e51`.

## Upstream coverage

[PARITY.md](PARITY.md) summarizes the pinned suite, mapped Rust behavior and reviewed exclusions. The [case inventory](upstream-case-inventory.json) and [behavior map](upstream-behavior-map.json) preserve the per-case evidence. Mapped tests cover native equivalents; PHP-only language and framework mechanisms have explicit exclusions.

## Incremental behavior

Unchanged fingerprints reuse the snapshot. Compatible body edits reuse unchanged function facts while refreshing global security, reachability and graph composition. Changes to declarations, imports, templates, macros, configuration or call relationships invalidate unsafe reuse. Engine/dependency and content hashes prevent stale cache reuse; failed scans preserve the previous snapshot. `scan --full` forces a clean scan.

Regression tests compare nodes, edges, tabs, source snippets and diagnostics against clean scans. Earlier disposable Workhole-copy measurements showed median times of 4.00s clean, 3.68s unchanged and 3.91s after a body edit, reusing 406 of 411 functions. These historical measurements in `artifacts/incremental-release-benchmark.json` are not a general speed guarantee.

## Reproduce provenance checks

```sh
python3 scripts/verify-upstream-behavior.py --require-complete
python3 scripts/verify-upstream-behavior.py --require-complete \
  --upstream /path/to/pinned/laravel-brain --php /path/to/php84
cargo test --all-features --locked
```

The first command verifies the checked-in inventory and test annotations. Supplying the pinned checkout and PHP executable also runs the original reference suite and mapped Rust test targets. The checkout needs its Composer dependencies. The gate rejects missing cases, duplicate mappings, unknown titles and changed upstream suite hashes.

Rust source fixtures replace PHP syntax; many deliberately exercise unresolved or invalid source and are not compilable applications. `fixtures/lifecycle` separately compiles against Laravel Rust 0.2.0. The additional `fixtures/routes-models` compilation result is tracked in VERIFICATION.md. The scanner itself never compiles or executes its input.

## What an unknown means

For `queue::dispatch(select_job_at_runtime())`, the scanner can identify dispatch but may not know which job the function returns. It retains proven edges and reports unresolved evidence instead of inventing a target. Likewise, a caller-supplied callback may have no uniquely identifiable body, and a custom procedural macro may generate code unavailable in the source text.

Original Brain also reports specific unresolved dispatches and unfollowable references; it does not flag every departure from Laravel conventions. These visible uncertainties are analysis results, not deferred upstream test translations.
