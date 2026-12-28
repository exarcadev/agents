#!/bin/bash
# Compares the two ways to show the page on a Mac: Apple's SwiftUI web view
# (macOS 26 and later) and the older faded page. Builds a separate app, "Exarca
# Agents Clear Test", with its own data. It installs nothing and doesn't touch
# the real app.
#
#   ./scripts/proof-mac.sh build    build and sign it (for this Mac only)
#                                   (compile, then place: compile alone leaves
#                                   an open test app alone)
#   ./scripts/proof-mac.sh run      run the checks both ways; results in $OUT
#   ./scripts/proof-mac.sh show 100 open it with see-through at 100%
#   ./scripts/proof-mac.sh clear    the same without blur, in the background: a
#                                   picture of the window then has see-through
#                                   pixels where the desktop shows
#   ./scripts/proof-mac.sh picture <image> <name>
#                                   puts that image behind the window, takes
#                                   $OUT/<name>-30.png and <name>-100.png, closes
#   ./scripts/proof-mac.sh check    run the checks the new way only; leaves the app
#                                   open with its own look
#   ./scripts/proof-mac.sh slider   drag the Transparency slider in Settings and
#                                   check that Settings stays open; leaves the
#                                   app open with its own look
#   ./scripts/proof-mac.sh stop     close it (only this test app)
set -euo pipefail
cd "$(dirname "$0")/.."
NAME="Exarca Agents Clear Test"
OUT="$HOME/Library/Caches/exarca-agents-cleartest"
APP="$OUT/$NAME.app"
mkdir -p "$OUT" /tmp/exarca-clear-proof-folder

pid() { pgrep -f "^$APP/Contents/MacOS/" | head -1 || true; }
stop() {
  local p; p="$(pid)"
  [ -z "$p" ] || kill "$p"
  for _ in $(seq 20); do [ -n "$(pid)" ] || return 0; sleep 0.5; done
  echo "The test app is still open." >&2; exit 1
}
# start <result file> <see-through 0-100, or keep> [extra open flags]
start() {
  local file="$1" level="$2"; shift 2
  rm -f "$file"
  WEB_BEFORE=" $({ pgrep -f 'com.apple.WebKit.(WebContent|GPU|Networking)' || true; } | tr '\n' ' ')"
  open -n "$@" --env "EXARCA_PROOF=$file" --env "EXARCA_PROOF_LEVEL=$level" "$APP"
  for _ in $(seq 120); do [ -s "$file" ] && return 0; sleep 0.5; done
  echo "No results after a minute: $file" >&2; return 1
}
memory() {
  # The app, then the web processes that started since it did.
  local p; p="$(pid)"
  echo "app: $(footprint -p "$p" 2>/dev/null | grep -m1 -E 'Footprint' || ps -o rss= -p "$p")"
  for w in $(pgrep -f 'com.apple.WebKit.(WebContent|GPU|Networking)'); do
    case "$WEB_BEFORE" in *" $w "*) continue ;; esac
    echo "$(ps -o comm= -p "$w" | sed 's|.*/||'): $(footprint -p "$w" 2>/dev/null | grep -m1 Footprint)"
  done
  echo "cpu at rest: $(top -l 2 -s 3 -pid "$p" -stats cpu | tail -1)%"
}

case "${1:-}" in
  compile|build)
    ./scripts/ensure-cmake.sh
    export PATH="$HOME/.local/bin:$PATH" CARGO_TARGET_DIR="$OUT/target"
    [ -d node_modules ] || npm ci
    [ -d ui/node_modules ] || npm --prefix ui ci
    npx tauri build --bundles app --features proof \
      --config "{\"productName\":\"$NAME\",\"identifier\":\"dev.exarca.agents.cleartest\"}"
    [ "$1" = build ] || exit 0
    exec ./scripts/proof-mac.sh place
    ;;
  place)
    stop
    rm -rf "$APP"
    cp -R "$OUT/target/release/bundle/macos/$NAME.app" "$OUT/"
    codesign --force --deep --options runtime --entitlements src-tauri/Entitlements.plist --sign - "$APP"
    otool -L "$APP"/Contents/MacOS/* | grep -iE 'swiftui|_WebKit' || true
    ./scripts/check-private.sh "$APP" || true
    ;;
  run)
    for way in new old; do
      flags=(); [ "$way" = new ] || flags=(--env EXARCA_PAGE_FADE=1)
      stop
      start "$OUT/$way.json" 60 ${flags[@]+"${flags[@]}"} || continue
      sleep 8
      memory > "$OUT/$way-memory.txt" 2>&1
      echo "== $way"; cat "$OUT/$way.json" "$OUT/$way-memory.txt"
    done
    stop
    ;;
  show) stop; start "$OUT/show.json" "${2:-100}"; echo "Open, see-through at ${2:-100}%." ;;
  clear) stop; start "$OUT/clear.json" 100 -g --env EXARCA_PROOF_NO_BLUR=1; echo "Open in the background, see-through at 100%, no blur." ;;
  picture)
    for level in 30 100; do
      stop
      start "$OUT/$3.json" "$level" --env "EXARCA_PROOF_BACKDROP=$2"
      sleep 4
      screencapture -x -R "$(cat "$OUT/$3.json.rect")" "$OUT/$3-$level.png"
    done
    stop ;;
  check) stop; start "$OUT/check.json" keep; sleep 8; memory > "$OUT/check-memory.txt" 2>&1; cat "$OUT/check.json" "$OUT/check-memory.txt" ;;
  slider) stop; start "$OUT/slider.json" keep --env EXARCA_PROOF_SLIDER=1; cat "$OUT/slider.json" ;;
  stop) stop ;;
  *) echo "Usage: $0 build|run|show [0-100]|clear|picture <image> <name>|check|slider|stop" >&2; exit 2 ;;
esac
