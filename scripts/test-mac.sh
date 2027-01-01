#!/bin/zsh
# Every check there is, plus a release build, on a Mac. Run it in a clone of
# its own: ./scripts/test-mac.sh. Results go to target/test-mac/result.txt.
# Starts no AI: the tests use stand-ins, and the real CLIs are replaced by
# stubs that only fail. Low priority, 2 build jobs. Doesn't install the app.
set -u
cd "$(dirname "$0")/.." || exit 1
W="$PWD/target/test-mac"
mkdir -p "$W/stubs"
for c in claude codex agy gemini grok opencode; do
  printf '#!/bin/sh\necho "stub" >&2\nexit 1\n' > "$W/stubs/$c"
  chmod +x "$W/stubs/$c"
done
export PATH="$W/stubs:$HOME/.cargo/bin:$HOME/.local/bin:/opt/homebrew/bin:$PATH"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
renice -n 15 $$ >/dev/null
R="$W/result.txt"
echo "commit $(git rev-parse --short HEAD), macOS $(sw_vers -productVersion), $(date)" > "$R"
step() {
  local n="$1" t=$SECONDS
  shift
  if "$@" > "$W/$n.log" 2>&1; then
    echo "ok    $n ($((SECONDS - t)) s)" >> "$R"
  else
    echo "FAIL  $n ($((SECONDS - t)) s)" >> "$R"
    tail -40 "$W/$n.log" >> "$R"
  fi
}
step setup npm run setup
step cmake ./scripts/ensure-cmake.sh
step ui-types ui/node_modules/.bin/tsc -p ui --noEmit
step ui-tests npm --prefix ui test
step ui-build npm --prefix ui run build
step tests cargo test --workspace --no-fail-fast
step chaos env CHAOS_FIRST=50000 CHAOS_SEEDS=60 cargo test -p hub-core --test run_flow chaos
if cargo clippy --version >/dev/null 2>&1; then step clippy cargo clippy --workspace --all-targets; else echo "skip  clippy (not installed)" >> "$R"; fi
step licences node scripts/licenses.mjs --check
step app zsh -c '. ./scripts/release-env.sh && npx --no-install tauri build --bundles app'
step paths ./scripts/check-paths.sh "target/release/bundle/macos/Exarca Agents.app"
step licences-in-app cmp src-tauri/THIRD-PARTY-LICENSES.txt "target/release/bundle/macos/Exarca Agents.app/Contents/Resources/THIRD-PARTY-LICENSES.txt"
step licence-in-app cmp LICENSE "target/release/bundle/macos/Exarca Agents.app/Contents/Resources/LICENSE"
step notice-in-app cmp NOTICE "target/release/bundle/macos/Exarca Agents.app/Contents/Resources/NOTICE"
grep -h "^test result" "$W/tests.log" >> "$R"
echo done >> "$R"; cat "$R"
