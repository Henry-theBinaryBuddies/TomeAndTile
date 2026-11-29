# Mint invite links (ADR 0017). Arguments go to the tool, e.g.
#   tools/mint-invites.ps1 --out C:\private\tt-members.json --base-url https://example.com
# Writes only hashes to --out and prints each member's link once; see
# crates/server/README.md.
$root = Split-Path -Parent $PSScriptRoot
& cargo run --quiet --manifest-path (Join-Path $root 'Cargo.toml') -p tt-server --bin mint-invites -- @args
exit $LASTEXITCODE
