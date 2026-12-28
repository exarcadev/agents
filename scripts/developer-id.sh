# Sourced by release-mac.sh, in zsh and bash.
#
# find_identity sets HASH to the Developer ID Application certificate to sign
# with, or to nothing when this Mac has none. With several, SIGN_IDENTITY (the
# certificate's SHA-1 hash) picks one; not knowing which is an error.
find_identity() {
  local found
  found="$(security find-identity -v -p codesigning | grep '"Developer ID Application: ' || true)"
  if [ -n "${SIGN_IDENTITY:-}" ]; then
    found="$(printf '%s\n' "$found" | grep -F -- "$SIGN_IDENTITY" || true)"
    if [ -z "$found" ]; then
      echo "No valid Developer ID Application certificate matching $SIGN_IDENTITY in this Mac's keychain." >&2
      exit 1
    fi
  fi
  # The same certificate can be listed twice (once for each keychain).
  HASH="$(printf '%s\n' "$found" | awk '{print $2}' | sort -u)"
  if [ "$(printf '%s\n' "$HASH" | wc -l | tr -d ' ')" != 1 ]; then
    printf 'Several Developer ID Application certificates found. Set SIGN_IDENTITY to the hash of one:\n%s\n' "$found" >&2
    exit 1
  fi
}
