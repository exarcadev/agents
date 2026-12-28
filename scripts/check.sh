#!/bin/bash
# Runs the repo's tests and checks. Exits 0 when everything passes, 1 when
# something fails. Safe to run by hand: ./scripts/check.sh
#
# - Rust tests: the whole workspace on macOS. Elsewhere the desktop shell
#   (src-tauri) needs GTK/WebKit, so it's tested only when those libraries
#   are installed; the core crates are always tested.
# - Rust lints: clippy, which fails on errors only (warnings are shown).
# - Shortcuts: the Keyboard Shortcuts list matches the app's keys.
# - Licences: the list in src-tauri/THIRD-PARTY-LICENSES.txt is up to date.
# - Look: the files in ui/src/exarca-kit are unchanged.
# - UI: a TypeScript type check and the page's own tests, when ui/node_modules exists (npm run setup).
set -uo pipefail
cd "$(dirname "$0")/.." || exit 1

failed=()
step() {
  local name="$1"; shift
  echo "==> $name" >&2
  local log
  log="$(mktemp)"
  if ! "$@" > "$log" 2>&1; then
    failed+=("$name")
    # Keep the feedback readable: the end of the output has the failures.
    tail -n 200 "$log" >&2
  fi
  rm -f "$log"
}

if [ "$(uname)" = "Darwin" ] || pkg-config --exists gdk-3.0 webkit2gtk-4.1 2>/dev/null; then
  crates=(--workspace)
else
  echo "(no GTK/WebKit here, so src-tauri is skipped)" >&2
  crates=(-p hub-core -p hub-bus)
fi

step "cargo test" cargo test "${crates[@]}" --quiet
if cargo clippy --version >/dev/null 2>&1; then
  step "cargo clippy" cargo clippy "${crates[@]}" --all-targets --quiet
else
  echo "(clippy not installed, skipped)" >&2
fi

if [ -d ui/node_modules ]; then
  step "ui type check" npx --prefix ui tsc -p ui --noEmit
  step "ui tests" npm --prefix ui test
else
  echo "(ui/node_modules missing, UI checks skipped; run npm run setup)" >&2
fi

# The look's files are generated, never edited here.
step "look unchanged" bash -c 'cd ui/src/exarca-kit && shasum -a 256 -c SHA256SUMS'

# Every shortcut in the list works, and none is missing.
step "shortcuts list" node scripts/check-shortcuts.mjs

# The app's licence list has to match its dependencies.
step "licence list" node scripts/licenses.mjs --check

if [ ${#failed[@]} -gt 0 ]; then
  echo "FAILED: ${failed[*]}" >&2
  exit 1
fi
echo "All checks passed." >&2
