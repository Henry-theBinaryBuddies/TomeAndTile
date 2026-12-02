#!/usr/bin/env bash
# Mint invite links (ADR 0017). Arguments go to the tool, e.g.
#   bash tools/mint-invites.sh --out ~/tt-members.json --base-url https://example.com
# Writes only hashes to --out and prints each member's link once; see
# crates/server/README.md.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
exec cargo run --quiet --manifest-path "$root/Cargo.toml" -p tt-server --bin mint-invites -- "$@"
