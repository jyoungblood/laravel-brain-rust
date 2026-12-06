#!/usr/bin/env bash
# Materialize fixture package manifests without making them nested Cargo packages
# in the source archive. The caller owns and removes the destination directory.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
destination="${1:?Usage: prepare-fixtures.sh DESTINATION}"
for name in lifecycle routes-models; do
  source="$root/fixtures/$name"
  mkdir -p "$destination/$name"
  cp "$source/Cargo.toml.in" "$destination/$name/Cargo.toml"
  cp "$source/Cargo.lock" "$destination/$name/Cargo.lock"
  mkdir -p "$destination/$name/src"
  cp -R "$source/src/." "$destination/$name/src/"
  if [[ -d "$source/resources" ]]; then
    mkdir -p "$destination/$name/resources"
    cp -R "$source/resources/." "$destination/$name/resources/"
  fi
done
