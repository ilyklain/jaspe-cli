#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
shared="$root/templates/_shared"

for dir in "$root"/templates/plugin/*/; do
  name="$(basename "$dir")"
  mkdir -p "$dir/src" "$dir/.github/workflows"
  cp "$shared/sdk.rs" "$dir/src/sdk.rs"
  cp "$shared/main.rs" "$dir/src/main.rs"
  cp "$shared/gitignore" "$dir/.gitignore"
  cp "$shared/jaspe.toml.tmpl" "$dir/jaspe.toml.tmpl"
  cp "$shared/workflows/ci.yml" "$dir/.github/workflows/ci.yml"
  cp "$shared/workflows/release.yml.tmpl" "$dir/.github/workflows/release.yml.tmpl"
  cp "$shared/Cargo.toml.tmpl" "$dir/Cargo.toml.tmpl"
  if [ "$name" = "filesystem" ]; then
    printf '\n[dev-dependencies]\ntempfile = "3"\n' >> "$dir/Cargo.toml.tmpl"
  fi
done
echo "synchronised plugin templates"
