#!/usr/bin/env bash
# Enforces the dependency rule from ARCHITECTURE.md:
#   integrations/ and web/ may depend on contracts and nothing else in this
#   repository; rules and renderer must not depend on the server.
# Exits non-zero and lists every violation.
set -euo pipefail

cd "$(dirname "$0")/.."
fail=0

report() {
  echo "BOUNDARY VIOLATION: $1"
  fail=1
}

# Crates that code outside crates/ must never use.
internal='tt-server|tt-rules|tt-renderer|tt-plugin-host'

# 1. Cargo manifests under integrations/ must not name an internal crate or
#    point a path dependency into crates/.
while IFS= read -r manifest; do
  if grep -nE "^\s*(${internal})\s*=" "$manifest" >/dev/null; then
    report "$manifest depends on an internal crate"
  fi
  if grep -nE 'path\s*=\s*"[^"]*crates/' "$manifest" >/dev/null; then
    report "$manifest has a path dependency into crates/"
  fi
done < <(find integrations -name Cargo.toml 2>/dev/null)

# 2. Rust source under integrations/ must not import an internal crate.
if grep -rnE "\b(tt_server|tt_rules|tt_renderer|tt_plugin_host)::" \
    --include='*.rs' integrations 2>/dev/null; then
  report "integrations/ imports an internal crate (lines above)"
fi

# 3. web/ must not import from crates/ or integrations/ by relative path.
if [ -d web ]; then
  if grep -rnE "from\s+['\"][^'\"]*(crates|integrations)/" \
      --include='*.ts' --include='*.svelte' --include='*.js' \
      --exclude-dir=node_modules web 2>/dev/null; then
    report "web/ imports from crates/ or integrations/ (lines above)"
  fi
  # 4. Panel code must reach web/media only through its index.
  if grep -rnE "from\s+['\"][^'\"]*media/[^'\"]+/[^'\"]+['\"]" \
      --include='*.ts' --include='*.svelte' --include='*.js' \
      --exclude-dir=node_modules --exclude-dir=media web 2>/dev/null; then
    report "web/ reaches into web/media internals (lines above)"
  fi
  # 4b. The 3D dice library is imported in web/src/lib/dice3d/library.ts (and declared in
  #     dice-box-threejs.d.ts) and nowhere else.
  if grep -rnE "['\"]@3d-dice/" \
      --include='*.ts' --include='*.svelte' --include='*.js' \
      --exclude-dir=node_modules --exclude-dir=.svelte-kit --exclude-dir=build web 2>/dev/null \
      | grep -vE '^web/src/lib/dice3d/(library|dice-box-threejs\.d)\.ts:'; then
    report "web/ imports the 3D dice library outside web/src/lib/dice3d/library.ts (lines above)"
  fi
  # 4c. The rest of the app reaches web/src/lib/dice3d only through its index.
  if grep -rnE "from\s+['\"][^'\"]*dice3d/[^'\"]+['\"]" \
      --include='*.ts' --include='*.svelte' --include='*.js' \
      --exclude-dir=node_modules --exclude-dir=dice3d web 2>/dev/null; then
    report "web/ reaches into web/src/lib/dice3d internals (lines above)"
  fi
fi

# 5. rules and renderer must not depend on the server.
for crate in rules renderer plugin-host; do
  manifest="crates/${crate}/Cargo.toml"
  if [ -f "$manifest" ] && grep -nE '^\s*tt-server\s*=' "$manifest" >/dev/null; then
    report "$manifest depends on tt-server"
  fi
done

# 6. The mock server is a recorded-data stand-in: it must not depend on the
#    real server, the rules engine or the plugin host.
manifest="crates/mock-server/Cargo.toml"
if [ -f "$manifest" ] && grep -nE '^\s*(tt-server|tt-rules|tt-plugin-host)\s*=' "$manifest" >/dev/null; then
  report "$manifest depends on the server, the rules engine or the plugin host"
fi

# 7. crates/server may use the asset pipeline (ADR 0014) and the Creature
#    Cauldron importer (ADR 0015), and no other crate under integrations/:
#    any other path dependency into integrations/<x> is a violation.
manifest="crates/server/Cargo.toml"
if [ -f "$manifest" ]; then
  while IFS= read -r line; do
    dep_dir=$(printf '%s\n' "$line" | sed -E 's|.*integrations/([^/"]+).*|\1|')
    case "$dep_dir" in
      asset-pipeline|cauldron-import) ;;
      *) report "$manifest depends on integrations/$dep_dir (only asset-pipeline and cauldron-import are allowed, ADR 0014 and ADR 0015)" ;;
    esac
  done < <(grep -E 'path\s*=\s*"[^"]*integrations/' "$manifest" || true)
fi

# 8. The integrations crates the server may use must stay pure: no async or
#    I/O crates, and no tt- crate other than tt-contracts. Parsing crates
#    such as serde and serde_json are fine.
# True if the manifest names dependency $2 (an ERE for the crate name) as an
# inline key, a dotted key (`name.version = ..`) or a table header
# (`[dependencies.name]`, also dev- and build-).
names_dep() {
  grep -qE "^\s*(${2})\s*=|^\s*(${2})\.|^\s*\[(dev-|build-)?dependencies\.(${2})\]" "$1"
}
# check_pure <manifest> <what> <adr>
check_pure() {
  local manifest="$1" what="$2" adr="$3"
  [ -f "$manifest" ] || return 0
  if names_dep "$manifest" '(tokio|axum|hyper|reqwest|tower|async-std)[A-Za-z0-9_-]*'; then
    report "$manifest depends on an async or I/O crate ($what must stay pure, $adr)"
  fi
  if names_dep "$manifest" 'tt-[A-Za-z0-9_-]+'; then
    # Every tt- name it uses must be tt-contracts.
    local others
    others=$(grep -oE '^\s*(\[(dev-|build-)?dependencies\.)?tt-[A-Za-z0-9_-]+' "$manifest" \
      | grep -oE 'tt-[A-Za-z0-9_-]+' | grep -vxE 'tt-contracts' || true)
    if [ -n "$others" ]; then
      report "$manifest depends on a tt- crate other than tt-contracts"
    fi
  fi
}
check_pure "integrations/asset-pipeline/Cargo.toml" "the pipeline" "ADR 0014"
check_pure "integrations/cauldron-import/Cargo.toml" "the importer" "ADR 0015"

if [ "$fail" -ne 0 ]; then
  echo
  echo "See ARCHITECTURE.md, 'The dependency rule'."
  exit 1
fi
echo "Dependency boundaries OK."
