#!/bin/bash
# Makes and restores backups. Runs in the "backup" service of compose.yaml:
#   docker compose run --rm backup once              one backup now
#   docker compose run --rm backup list              what there is
#   docker compose run --rm backup restore NAME      puts one back (stop slipway first)
# Started without a word, it makes one every day and keeps the last KEEP of them.
set -euo pipefail

folder=/backups
data=/repositories
uri=${MONGO_URI:-mongodb://mongo:27017/?replicaSet=rs0}
keep=${KEEP:-14}

backup() {
  local name part
  name=$(date -u +%Y-%m-%d-%H%M%S)
  part="$folder/.$name"
  mkdir -p "$part"
  # The database first: files that are newer than it do no harm, but the other way round it
  # would name commits that are missing. The oplog makes it one moment in time.
  mongodump --quiet --uri="$uri" --oplog --gzip --archive="$part/database.gz"
  tar --create --gzip --file="$part/data.tar.gz" --directory="$data" \
    --exclude='./before-restore-*' .
  (cd "$part" && sha256sum database.gz data.tar.gz > checksums)
  # Gets its name only when it is whole.
  mv "$part" "$folder/$name"
  echo "Made $name ($(du -sh "$folder/$name" | cut -f1))"
  find "$folder" -mindepth 1 -maxdepth 1 -type d -name '2*' | sort | head -n "-$keep" | while read -r old; do
    rm -r "$old"
    echo "Deleted $(basename "$old")"
  done
}

restore() {
  local from="$folder/${1:?Say which one. See: list}"
  [[ "$1" =~ ^[0-9-]+$ && -d "$from" ]] || { echo "There is no backup $1." >&2; exit 1; }
  (cd "$from" && sha256sum --check --quiet checksums)
  mongorestore --quiet --uri="$uri" --drop --oplogReplay --gzip --archive="$from/database.gz"
  # What is there now is put aside, not deleted.
  local aside
  aside="$data/before-restore-$(date -u +%Y-%m-%d-%H%M%S)"
  mkdir "$aside"
  find "$data" -mindepth 1 -maxdepth 1 ! -name 'before-restore-*' -exec mv -t "$aside" {} +
  tar --extract --gzip --same-owner --file="$from/data.tar.gz" --directory="$data" --exclude='./before-restore-*'
  echo "Restored $1. What was there before is in $aside."
}

case "${1:-daily}" in
  once) backup ;;
  list) ls "$folder" ;;
  restore) restore "${2:-}" ;;
  daily)
    while true; do
      backup || echo "The backup failed. Trying again tomorrow." >&2
      sleep 86400 &
      wait $!
    done
    ;;
  *) echo "Say once, list or restore NAME." >&2; exit 1 ;;
esac
