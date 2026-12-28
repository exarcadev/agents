#!/bin/sh
# Source this before a release build. The compilers write the full path of
# each source file into the app (for error messages), which would give away
# the builder's home folder and user name; these flags shorten the paths.
# Check a finished app with scripts/check-paths.sh.
_repo="$(pwd -P)"
_us="$(printf '\037')"
_rust=""
_c=""
# The last match wins, so the wider folder comes first.
for _pair in "$HOME=/src" "${RUSTUP_HOME:-$HOME/.rustup}=/rustup" "${CARGO_HOME:-$HOME/.cargo}=/cargo" "$_repo=/exarca-agents"; do
  _rust="$_rust${_rust:+$_us}--remap-path-prefix=$_pair"
  # C and C++ flags are split at spaces, so a folder with one can't go here.
  case "$_pair" in *" "*) ;; *) _c="$_c -ffile-prefix-map=$_pair" ;; esac
done
CARGO_ENCODED_RUSTFLAGS="$_rust"
CFLAGS="${CFLAGS:-}$_c"
CXXFLAGS="${CXXFLAGS:-}$_c"
export CARGO_ENCODED_RUSTFLAGS CFLAGS CXXFLAGS
unset _repo _us _rust _c _pair
