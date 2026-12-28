#!/bin/sh
# Lists the files in a built app (or any folder) that contain the path of a
# home folder. Prints file names and counts, not the paths themselves.
# Usage: ./scripts/check-paths.sh "target/release/bundle/macos/Exarca Agents.app"
set -eu
[ -e "${1:-}" ] || { echo "Usage: $0 path/to/App.app" >&2; exit 2; }
found="$(find "$1" -type f -exec sh -c '
  for f do
    mine=$(LC_ALL=C grep -aoF -- "$HOME" "$f" | wc -l | tr -d " ")
    any=$(LC_ALL=C grep -aoE "/(Users|home)/[A-Za-z0-9._-]+/" "$f" | wc -l | tr -d " ")
    if [ "$mine" -gt 0 ] || [ "$any" -gt 0 ]; then echo "$f: $mine of this home folder, $any of any home folder"; fi
  done' sh {} +)"
if [ -n "$found" ]; then
  echo "$found"
  exit 1
fi
echo "No home folder paths found."
