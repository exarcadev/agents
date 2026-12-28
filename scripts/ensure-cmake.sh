#!/bin/sh
# Voice input builds whisper.cpp, which needs CMake. If CMake isn't installed,
# fetch the official free build from Kitware's GitHub releases into ~/.local
# (no Homebrew, no admin rights). Does nothing when cmake is already there.
set -eu
command -v cmake >/dev/null 2>&1 && exit 0
[ -x "$HOME/.local/bin/cmake" ] && exit 0
[ "$(uname)" = "Darwin" ] || { echo "Please install CMake (needed for voice input)." >&2; exit 1; }
echo "Getting CMake (needed once, for voice input)…"
TAG=$(curl -fsSL https://api.github.com/repos/Kitware/CMake/releases/latest | sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p' | head -1)
[ -n "$TAG" ] || TAG=3.31.6
DIR="$HOME/.local/cmake"
rm -rf "$DIR" && mkdir -p "$DIR" "$HOME/.local/bin"
curl -fsSL "https://github.com/Kitware/CMake/releases/download/v$TAG/cmake-$TAG-macos-universal.tar.gz" | tar -xz -C "$DIR" --strip-components 1
for b in cmake ctest cpack; do ln -sf "$DIR/CMake.app/Contents/bin/$b" "$HOME/.local/bin/$b"; done
"$HOME/.local/bin/cmake" --version | head -1
