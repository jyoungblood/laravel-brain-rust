#!/usr/bin/env bash
# The standalone CLI supports optimized builds; native integration is development-only.
set -euo pipefail
cd "$(dirname "$0")/.."
log="$(mktemp "${TMPDIR:-/tmp}/brain-release-guard.XXXXXX")"
trap 'rm -f "$log"' EXIT
cargo check --release --no-default-features --bin laravel-brain --locked
if cargo check --release --features laravel --lib --locked >"$log" 2>&1; then
  printf 'FAIL: native Brain integration compiled in release mode.\n' >&2
  exit 1
fi
if ! grep -Fq 'native Brain integration is development-only' "$log"; then
  cat "$log" >&2
  exit 1
fi
printf 'PASS: standalone release build allowed; native release integration rejected.\n'
