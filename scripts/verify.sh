#!/usr/bin/env bash
# Verify the source and the exact crate archive a maintainer would distribute.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${1:-}" in
  '') full=false ;;
  --full) full=true ;;
  *) printf 'Usage: %s [--full]\n' "$0" >&2; exit 2 ;;
esac
if [[ $# -gt 1 ]]; then
  printf 'Usage: %s [--full]\n' "$0" >&2
  exit 2
fi
root="$PWD"
# Keep builds in one known directory, including builds from the extracted archive.
export CARGO_TARGET_DIR="$root/target"
work="$(mktemp -d "${TMPDIR:-/tmp}/brain-verify.XXXXXX")"
trap 'rm -rf "$work"' EXIT

if $full; then
  python3 scripts/check-parity-acceptance.py
  python3 scripts/verify-upstream-behavior.py --require-complete
  python3 scripts/check-ui-fidelity.py
  (cd frontend && npm ci --ignore-scripts && npm run build)
fi

cargo fmt --check
cargo clippy --all-features --all-targets --locked -- -D warnings
cargo test --locked
# Tests below compile and exercise the extracted archive with every feature.
cargo package --locked --no-verify
# Select this package version, rather than an archive left by an older release.
version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)"
tar -xzf "$CARGO_TARGET_DIR/package/laravel-brain-$version.crate" -C "$work"
package="$work/laravel-brain-$version"
for unwanted in frontend scripts artifacts .brain; do
  if [[ -e "$package/$unwanted" ]]; then
    printf 'Unexpected development content in crate: %s\n' "$unwanted" >&2
    exit 1
  fi
done
for required in tests/scanner.rs fixtures/lifecycle/Cargo.toml.in fixtures/routes-models/Cargo.toml.in resources/assets/index.html; do
  test -f "$package/$required"
done
cargo test --manifest-path "$package/Cargo.toml" --all-features --locked
RUSTDOCFLAGS='-D warnings' cargo doc --manifest-path "$package/Cargo.toml" --all-features --no-deps --locked

if $full; then
  ./scripts/check-dev-only.sh
  mkdir -p artifacts
  ./scripts/prepare-fixtures.sh "$work/fixtures"
  for name in lifecycle routes-models; do
    cargo check --locked --manifest-path "$work/fixtures/$name/Cargo.toml"
  done
  cargo build --locked
  binary="$CARGO_TARGET_DIR/debug/laravel-brain"
  "$binary" scan --project "$work/fixtures/lifecycle" --store artifacts/lifecycle.json
  python3 scripts/compare-oracle.py
  (cd frontend && npm test)
  python3 scripts/smoke-package.py "$binary"
  npm ci --prefix scripts/mcp-client --ignore-scripts
  BRAIN_FIXTURE_ROOT="$work/fixtures" node scripts/mcp-client/verify.mjs "$binary"
  BRAIN_FIXTURE_ROOT="$work/fixtures" node scripts/mcp-client/verify.mjs "$binary" --http
  if [[ -n "${BRAIN_UPSTREAM_PATH:-}" ]]; then
    python3 scripts/verify-upstream-behavior.py --require-complete --upstream "$BRAIN_UPSTREAM_PATH" --php "${BRAIN_UPSTREAM_PHP:-php}"
  fi
  if [[ -n "${BRAIN_TEST_POSTGRES_ADMIN_URL:-}" ]]; then
    python3 scripts/smoke-postgres.py --psql "${BRAIN_TEST_PSQL:-psql}"
  fi
  if [[ -n "${BRAIN_TEST_MYSQL_BIN:-}" ]]; then
    python3 scripts/smoke-mysql.py --mysql-bin "$BRAIN_TEST_MYSQL_BIN"
  fi
fi
printf '\nPASS: source checks, default tests, packaged all-feature tests, and API documentation.\n'
if $full; then
  printf 'PASS: viewer build/tests, parity records, native fixtures, CLI smoke, and official MCP SDK.\n'
fi
