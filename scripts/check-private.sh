#!/bin/bash
# Looks for private Apple features in a finished Mac app. Apple's developer
# agreement (3.3.1 A) doesn't allow them. Run it on a Mac:
#   ./scripts/check-private.sh "target/release/bundle/macos/Exarca Agents.app"
#
# Exits 1 when it finds one. It checks three things:
#   1. libraries and functions the app links to (private frameworks and the
#      window server's CGS/SLS functions);
#   2. the private names that Tauri's crates are known to use;
#   3. message names starting with "_", which is how Apple marks its own.
# It also lists message names that aren't in Apple's public headers or docs
# found on this Mac. Those need a look by eye: most are the app's own.
set -euo pipefail
[ -d "${1:-}" ] || { echo "Usage: $0 path/to/App.app" >&2; exit 2; }
[ "$(uname)" = "Darwin" ] || { echo "This runs on a Mac only." >&2; exit 2; }
W="$(mktemp -d)"
trap 'rm -rf "$W"' EXIT
bad=0
report() { if [ -s "$2" ]; then bad=1; echo "FOUND $1:"; sed 's/^/  /' "$2"; else echo "none  $1"; fi; }

: > "$W/libs"; : > "$W/funcs"; : > "$W/text"
while IFS= read -r -d '' f; do
  file -b "$f" | grep -q 'Mach-O' || continue
  otool -L "$f" >> "$W/libs"
  nm -u "$f" 2>/dev/null >> "$W/funcs" || true
  strings -a -n 4 "$f" >> "$W/text"
done < <(find "$1" -type f -print0)
[ -s "$W/text" ] || { echo "No program found in $1" >&2; exit 2; }

grep 'PrivateFrameworks' "$W/libs" > "$W/1" || true
report "private frameworks" "$W/1"
grep -E '^ *_(CGS|SLS|_AX)[A-Z][A-Za-z]+' "$W/funcs" | sort -u > "$W/2" || true
report "private functions" "$W/2"

# Names join up in the program's text, so these match anywhere in a line.
for n in drawsBackground allowsPictureInPictureMediaPlayback fullScreenEnabled developerExtrasEnabled \
  _helpCursor _zoomInCursor _zoomOutCursor _windowResize _moveCursor _waitCursor busyButClickableCursor \
  HIServices.framework/Versions/A/Resources/cursors _setDrawsBackground _inspector _wantsKeyDownForEvent; do
  if LC_ALL=C grep -qF -- "$n" "$W/text"; then echo "$n"; fi
done > "$W/3"
report "private names Tauri is known to use" "$W/3"

LC_ALL=C grep -xE '_[a-z][A-Za-z0-9]*(:[A-Za-z0-9]*)*:' "$W/text" | sort -u > "$W/4" || true
report "message names starting with _" "$W/4"

SDK="$(xcrun --show-sdk-path)"
LC_ALL=C grep -xE '[a-z][A-Za-z0-9]*(:[A-Za-z][A-Za-z0-9]*)*:' "$W/text" | sort -u > "$W/names" || true
# The first part of each name, looked up in the public headers.
find -L "$SDK/System/Library/Frameworks" "$SDK/usr/include/objc" -name '*.h' -print0 | xargs -0 cat |
  LC_ALL=C grep -oE '[A-Za-z][A-Za-z0-9]*' | sort -u > "$W/public"
while IFS= read -r n; do
  first="${n%%:*}"
  # A property's setter isn't written out in the headers.
  prop="$(printf '%s' "$first" | sed -nE 's/^set([A-Z])(.*)/\1 \2/p' | awk '{print tolower($1) $2}')"
  echo "$first ${prop:--} $n"
done < "$W/names" | awk -v pub="$W/public" 'BEGIN { while ((getline l < pub) > 0) p[l] = 1 } !($1 in p) && !($2 in p) { print $3 }' > "$W/5"
echo "Not in the public headers, check by eye ($(wc -l < "$W/5" | tr -d ' ') of $(wc -l < "$W/names" | tr -d ' ')):"
sed 's/^/  /' "$W/5"

[ "$bad" = 0 ] || { echo "Private features found (see above)." >&2; exit 1; }
echo "No private features found."
