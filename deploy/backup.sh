#!/usr/bin/env bash
# Nightly backup of the uploaded assets and the members file. Run by
# tome-and-tile-backup.timer as root. Keeps the newest 14 archives.
set -euo pipefail

data_dir=/var/lib/tome-and-tile
backup_dir=/var/backups/tome-and-tile
keep=14

mkdir -p "$backup_dir"
chmod 0700 "$backup_dir"
stamp="$(date +%Y%m%d-%H%M%S)"
archive="$backup_dir/tome-and-tile-$stamp.tar.gz"

# The archive holds the members file (secret hashes), so it is readable by root only.
umask 077
tar -czf "$archive.tmp" -C "$data_dir" \
  --ignore-failed-read assets members.json
mv "$archive.tmp" "$archive"

# Delete all but the newest $keep archives (names sort by date).
# shellcheck disable=SC2012
ls -1 "$backup_dir"/tome-and-tile-*.tar.gz | sort | head -n "-$keep" | while read -r old; do
  rm -f -- "$old"
done

echo "backup: wrote $archive"
