#!/bin/bash
# Looks for the details of whoever built the app in the finished app, and in
# the built page (it's compressed inside the app, so it's searched on its own).
# Reads only. Prints the kind of match, a count and the file, never the detail.
# Run it on the Mac that built the app:
#   ./scripts/check-personal.sh "path/to/Exarca Agents.app" ui/dist
# Exits 1 when something needs a look. Two things are expected and left out:
# the signature, which always shows the name on the Apple certificate, and the
# other people named in the licence list. Lines starting with "note" can be
# chance: one name alone is often an ordinary word.
set -u
[ -d "${1:-}" ] && [ -d "${2:-}" ] || { echo "Usage: $0 path/to/App.app ui/dist" >&2; exit 2; }
[ "$(uname)" = "Darwin" ] || { echo "This runs on a Mac only." >&2; exit 2; }
W="$(mktemp -d)"
trap 'rm -rf "$W"' EXIT
: > "$W/terms"
# Short words such as a first name are also ordinary words, so they can't be
# told apart; the home folder check below still finds a short user name.
add() {
  if [ "${#2}" -ge 5 ]; then printf '%s\t%s\n' "$1" "$2" >> "$W/terms"; else echo "skipped: $1 (empty or too short)"; fi
}
full="$(id -F)"
add "user name" "$(id -un)"
add "full name" "$full"
for w in $full; do add "note, part of the full name" "$w"; done
add "computer name" "$(scutil --get ComputerName 2>/dev/null)"
add "local host name" "$(scutil --get LocalHostName 2>/dev/null)"
add "git name" "$(git config user.name 2>/dev/null)"
add "git email" "$(git config user.email 2>/dev/null)"
add "repository owner" "$(git remote get-url origin 2>/dev/null | sed -E 's#.*[:/]([^/]+)/[^/]+$#\1#')"
add "personal email address" "@gmail.com"
add "personal email address" "@icloud.com"
KEYS='sk-(ant|or|proj)-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{35}|xai-[A-Za-z0-9]{30,}'
stop() { echo "$*" >&2; exit 2; }
# The signature is taken off a copy; the app itself isn't touched.
APP="$W/$(basename "$1")"
ditto "$(cd "$1" && pwd -P)" "$APP" || stop "Couldn't copy the app."
while IFS= read -r -d '' f; do
  file -b "$f" | grep -q 'Mach-O' || continue
  codesign --remove-signature "$f" || stop "Couldn't take the signature off a copy of $(basename "$f")."
done < <(find "$APP" -type f -print0)
find "$APP" -name _CodeSignature -type d -prune -exec rm -rf {} +

# count GREP-OPTIONS PATTERN: matches in $W/text. A search that fails stops the check.
count() {
  LC_ALL=C grep "$1" -- "$2" "$W/text" > "$W/hits"
  [ $? -le 1 ] || stop "A search failed, so nothing is certain."
  n="$(wc -l < "$W/hits" | tr -d ' ')"
}
# search WHERE: looks for everything in $W/text.
search() {
  while IFS=$'\t' read -r kind term; do
    case "$1:$kind" in *THIRD-PARTY-LICENSES.txt:note,*|*THIRD-PARTY-LICENSES.txt:personal*) continue ;; esac
    count -aoiF "$term"
    [ "$n" -eq 0 ] || echo "$kind: $n in $1" >> "$W/found"
  done < "$W/terms"
  count -aoE '/(Users|home)/[A-Za-z0-9._-]+'
  [ "$n" -eq 0 ] || echo "home folder paths: $n in $1" >> "$W/found"
  count -aoE "$KEYS"
  [ "$n" -eq 0 ] || echo "keys or tokens: $n in $1" >> "$W/found"
}
: > "$W/found"
for root in "$APP" "$(cd "$2" && pwd -P)"; do
  cd "$root" || stop "Couldn't open a folder."
  what="$(basename "$root")"
  # File names and what links point to. A name with something in it is found
  # here, and then no names are printed below.
  { find . -print; find . -type l -exec readlink {} \; ; } > "$W/text" || stop "Couldn't list the files."
  before="$(wc -l < "$W/found")"
  search "the file names of $what"
  names=yes; [ "$(wc -l < "$W/found")" -eq "$before" ] || names=no
  files=0
  while IFS= read -r -d '' f; do
    files=$((files + 1))
    # Without the zero bytes, plain letters stored as UTF-16 are found too.
    LC_ALL=C tr -d '\000' < "$f" > "$W/text" || stop "Couldn't read a file."
    if [ "$names" = yes ]; then search "$f"; else search "file $files of $what"; fi
  done < <(find . -type f -print0)
  [ "$files" -gt 0 ] || stop "No files in $what, so nothing was searched."
  echo "Searched $files files in $what"
  n="$(find . \( -name '*.db*' -o -name '.env*' -o -name '.DS_Store' -o -name '*.log' -o -name '*.map' -o -name '*.p12' -o -name '.git*' \) | wc -l | tr -d ' ')"
  [ "$n" -eq 0 ] || echo "files that don't belong (databases, logs, .env and such): $n in $what" >> "$W/found"
done
cat "$W/found"
if grep -qv '^note, ' "$W/found"; then echo "Look at each line above."; exit 1; fi
echo "Nothing personal found, apart from any notes and skipped words above."
