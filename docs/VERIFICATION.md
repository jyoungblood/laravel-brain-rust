# Verification

## Framework compatibility — December 17, 2026

Checked Laravel Rust 0.2.0, 0.3.0 and 0.4.0 with both native fixtures and
the [development provider](USAGE.md#laravel-rust-integration). The fixture
lockfiles still pin 0.2.0. Temporary manifests exercised each newer minor.
The [upgrade guide](https://github.com/laravel/rust-framework/blob/v0.4.0/docs/upgrade.md)
and [changelog](https://github.com/laravel/rust-framework/blob/v0.4.0/CHANGELOG.md)
cover the SQLx removal and new APIs. Brain's optional database catalogue uses
SQLx directly and does not import Laravel's removed re-export.

`cargo test --locked --all-features --test framework_versions --test laravel_package`
checks source handling and all three provider implementations. Fallback routes
use GET and HEAD for explicit 0.3 and 0.4 requirements. Unrecognized or
inherited versions retain the 0.2 wildcard behavior. Runtime-generated API
fallbacks are outside the source inventory.

## Full local result — December 6, 2026

`./scripts/verify.sh --full` passed on macOS with Rust 1.100.1 after removing
the previously generated lifecycle snapshot. The workflow creates its own test
data before running viewer assertions.

- 646 default-feature Rust checks and 653 packaged all-feature checks passed,
  including the compiling API example; none were ignored.
- 12 viewer tests passed with no skips; production assets rebuilt successfully.
- Formatting, Clippy and rustdoc passed with warnings denied where applicable.
- Both native fixtures compiled. The shared PHP/Rust fixture contract and
  official MCP SDK checks passed over stdio and HTTP.
- Rust 1.99.0 checked all targets and features. `scripts/check-dev-only.sh` checks
  that the standalone CLI builds in release mode and native integration is rejected.
- The demo script served the bundled viewer and six fixture routes without an
  application server. Browser interaction remains a human check.
- RustSec and npm audits reported no known vulnerabilities in the current Rust,
  viewer and MCP-client lockfiles.

The optional geometry comparison also passed both orientations against the saved
PHP/Rust application graphs. Those are historical captures; this run did not
recollect application data, rerun the original PHP suite, or start MySQL/PostgreSQL.
CI configuration is included; these local results do not imply CI has run remotely.

## One-command package check

```sh
./scripts/verify.sh
```

Requires Rust 1.99 or newer, rustfmt and Clippy, plus Bash, tar and sed. It checks formatting, Clippy and default-feature tests, then builds the crate archive and runs all-feature tests and rustdoc checks from the packaged source. Node, Python, PHP and database servers are not required. The tests use temporary files and loopback HTTP servers.

For a visual check, run `./scripts/demo.sh` and open the printed URL. Set `BRAIN_DEMO_PORT` if the default port 5175 is occupied. Confirm that routes and models load, a selected node shows source, and graph export works. The example ships with the repository; no personal application or saved local snapshot is needed.

## Full repository check

```sh
./scripts/verify.sh --full
```

Also requires Node/npm and Python 3. It rebuilds and tests the viewer, checks the upstream inventory and frontend fidelity, compiles the native fixtures, compares the paired lifecycle contract, smoke-tests the CLI, and exercises both MCP transports with the official client SDK. Review generated asset changes before committing them.

To rerun the pinned PHP suite, supply a checkout of `laramint/laravel-brain` at `07df09a40269db5bdac7ec242141bb825eae4e51` with its locked Composer dependencies:

```sh
BRAIN_UPSTREAM_PATH=/path/to/laravel-brain \
BRAIN_UPSTREAM_PHP=/path/to/php \
./scripts/verify.sh --full
```

The pinned lockfile requires PHP 8.4.1 or newer. Optional MySQL/PostgreSQL harnesses require disposable database instances; they are not part of the routine package gate. See the relevant `scripts/smoke-mysql.py` and `scripts/smoke-postgres.py` command help.

## Evidence and limits

The [upstream inventory](upstream-case-inventory.json) accounts for 910 original declarations: 674 mapped to Rust behavior assertions and 236 reviewed exclusions. Dataset expansion produces 941 reference runs. These counts describe coverage of the pinned suite, not a guarantee about every application or future framework version.

The [December 5 verification record](history/2026-12-05-VERIFICATION.md) preserves the previous execution results, including PHP, MCP and disposable database checks. They are historical evidence, not a substitute for rerunning checks on a changed tree.

Source analysis cannot determine arbitrary runtime choices or unavailable macro expansions. Automated DOM/geometry checks cannot establish browser-wide visual identity. See [parity](PARITY.md) and [analysis boundaries](RUST-RELIABILITY.md).
