#!/usr/bin/env bash
# Run the bundled source-analysis demo. No database, PHP, Node, or app setup.
set -euo pipefail
cd "$(dirname "$0")/.."
demo="$(mktemp -d "${TMPDIR:-/tmp}/brain-demo.XXXXXX")"
trap 'rm -rf "$demo"' EXIT
./scripts/prepare-fixtures.sh "$demo"
printf 'Demo: http://127.0.0.1:%s/_laravel-brain/\nStop with Ctrl+C.\n' "${BRAIN_DEMO_PORT:-5175}"
cargo run --locked -- serve --project "$demo/lifecycle" --store "$demo/snapshot.json" --port "${BRAIN_DEMO_PORT:-5175}"
