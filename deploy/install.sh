#!/usr/bin/env bash
# Install or update Tome & Tile on the home server. Run as root, from the repository:
#   sudo bash deploy/install.sh target/release/tt-server
# Safe to run again: it never overwrites server.env or the data directory's contents.
# It enables the units but does not start the game server while server.env is missing.
set -euo pipefail

[ "$(id -u)" -eq 0 ] || { echo "install: run as root (sudo)" >&2; exit 1; }
[ $# -eq 1 ] && [ -f "$1" ] || { echo "usage: sudo bash deploy/install.sh <path to tt-server binary>" >&2; exit 2; }
binary=$1
here="$(cd "$(dirname "$0")" && pwd)"

app_user=tometile
bin_dir=/opt/tome-and-tile/bin
conf_dir=/etc/tome-and-tile
data_dir=/var/lib/tome-and-tile

# A system user with no login and no home directory.
if ! id "$app_user" >/dev/null 2>&1; then
  useradd --system --no-create-home --shell /usr/sbin/nologin "$app_user"
  echo "install: created user $app_user"
fi

# Directories: binaries root-owned, data owned by the service user,
# settings root-only (the service reads them through systemd as root).
install -d -m 0755 -o root -g root /opt/tome-and-tile "$bin_dir"
install -d -m 0750 -o root -g root "$conf_dir"
install -d -m 0750 -o "$app_user" -g "$app_user" "$data_dir" "$data_dir/assets"

install -m 0755 -o root -g root "$binary" "$bin_dir/tt-server"
install -m 0755 -o root -g root "$here/backup.sh" "$bin_dir/backup.sh"
# mint-invites is built next to tt-server; install it too when it is there.
mint="$(dirname "$binary")/mint-invites"
[ -f "$mint" ] && install -m 0755 -o root -g root "$mint" "$bin_dir/mint-invites"

# Settings file: created once from the example; never overwritten. Root-only.
if [ ! -f "$conf_dir/server.env" ]; then
  install -m 0600 -o root -g root "$here/server.env.example" "$conf_dir/server.env"
  echo "install: wrote $conf_dir/server.env from the example; edit it before starting"
fi
chmod 0600 "$conf_dir/server.env"
chown root:root "$conf_dir/server.env"

install -m 0644 "$here/tome-and-tile.service" /etc/systemd/system/
install -m 0644 "$here/tome-and-tile-backup.service" /etc/systemd/system/
install -m 0644 "$here/tome-and-tile-backup.timer" /etc/systemd/system/
systemctl daemon-reload
systemctl enable tome-and-tile.service tome-and-tile-backup.timer >/dev/null
systemctl start tome-and-tile-backup.timer

if [ -f "$data_dir/members.json" ]; then
  echo "install: done. Start or restart with: sudo systemctl restart tome-and-tile"
else
  echo "install: done. Next: mint invites (docs/DEPLOYMENT.md), edit $conf_dir/server.env,"
  echo "         then: sudo systemctl start tome-and-tile"
fi
