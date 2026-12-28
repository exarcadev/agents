#!/bin/bash
# Makes the Mac download: Exarca Agents signed with an Apple "Developer ID
# Application" certificate, then checked ("notarized") by Apple.
#
#   ./scripts/release-mac.sh            build and sign. The app stays on this Mac;
#                                       signing asks Apple only for a timestamp.
#   ./scripts/release-mac.sh --notarize UPLOADS the signed app to Apple's notary
#                                       service, then makes the .dmg to share.
#
# The certificate's private key and the notary login stay in this Mac's
# keychain; neither is read, printed or stored by this script. Set up once:
#   1. A "Developer ID Application" certificate in the login keychain.
#   2. xcrun notarytool store-credentials exarca-agents
#      (asks for the Apple Account, an app-specific password and the team ID)
#
# Optional: SIGN_IDENTITY (the certificate's SHA-1 hash, when there are
# several) and NOTARY_PROFILE (default exarca-agents).
#
# For your own Mac use `npm run build` instead; it works without an Apple account.
set -euo pipefail
cd "$(dirname "$0")/.."

NAME="Exarca Agents"
# Outside the repo: in a folder that syncs (Documents, Desktop), macOS puts
# tags on the app that make its signature fail the strict check.
OUT="$HOME/Library/Caches/exarca-agents-release"
APP="$OUT/$NAME.app"
PROFILE="${NOTARY_PROFILE:-exarca-agents}"

die() { echo "$*" >&2; exit 1; }

case "${1:-}" in
  "") MODE=build ;;
  --notarize) MODE=notarize ;;
  *) die "Usage: $0 [--notarize]" ;;
esac
[ "$(uname)" = "Darwin" ] || die "This runs on a Mac only."

# With these set, the Tauri build would sign or upload the app by itself.
unset APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH
unset APPLE_SIGNING_IDENTITY APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD

. ./scripts/developer-id.sh

# Uploads one file, waits for Apple's answer and saves its log. notarytool can
# exit 0 when Apple says no, so the status is what counts.
submit() {
  local file="$1" log="$2" answer id status
  answer="$(xcrun notarytool submit "$file" --keychain-profile "$PROFILE" --wait --output-format json)" ||
    die "The upload to Apple didn't work: $answer"
  id="$(printf '%s' "$answer" | plutil -extract id raw -o - -)"
  status="$(printf '%s' "$answer" | plutil -extract status raw -o - -)"
  xcrun notarytool log "$id" --keychain-profile "$PROFILE" "$log" >/dev/null ||
    log="(not saved; try: xcrun notarytool log $id --keychain-profile $PROFILE)"
  [ "$status" = "Accepted" ] || die "Apple's answer: $status. Its log has the reasons: $log"
  echo "Apple accepted $(basename "$file"). Log (can hold warnings): $log"
}

find_identity
[ -n "$HASH" ] || die "No valid Developer ID Application certificate in this Mac's keychain."

if [ "$MODE" = build ]; then
  [ -z "$(git status --porcelain)" ] || die "There are uncommitted changes. Commit them first, so the download matches a commit."
  COMMIT="$(git rev-parse HEAD)"
  ./scripts/ensure-cmake.sh
  export PATH="$HOME/.local/bin:$PATH"
  . ./scripts/release-env.sh
  rm -rf "$OUT"
  mkdir -p "$OUT"
  npx --no-install tauri build --bundles app
  # A copy, so a later build can't replace what was signed for release.
  ditto "target/release/bundle/macos/$NAME.app" "$APP"
  ./scripts/check-paths.sh "$APP" || die "The app contains home folder paths (see above), so it isn't fit to share."
  ./scripts/check-private.sh "$APP" || die "The app uses private Apple features (see above), which Apple's agreement doesn't allow."
  xattr -cr "$APP"
  # Apple requires the hardened runtime and a secure timestamp. What's inside
  # the app is signed first.
  codesign --force --options runtime --timestamp --sign "$HASH" "$APP/Contents/PlugIns/DockIcon.docktileplugin"
  codesign --force --options runtime --timestamp --entitlements src-tauri/Entitlements.plist --sign "$HASH" "$APP"
  codesign --verify --deep --strict --verbose=2 "$APP"
  echo "$COMMIT" > "$OUT/commit.txt"
  echo "Signed: $APP (commit $COMMIT)"
  echo "The app wasn't uploaded. Try the app, then run: $0 --notarize"
  exit 0
fi

[ -d "$APP" ] || die "Nothing to upload yet. Run $0 first."
codesign --verify --deep --strict "$APP" || die "The signed app was changed since it was signed. Run $0 again."
VERSION="$(plutil -extract CFBundleShortVersionString raw -o - "$APP/Contents/Info.plist")"
DMG="$OUT/Exarca-Agents-$VERSION-$(uname -m).dmg"
# Gets its real name only once Apple has accepted it.
DRAFT="$OUT/not-ready.dmg"
rm -f "$DMG" "$DMG.sha256"

# The app first, so its ticket travels inside the disk image and it opens on
# a Mac that is offline.
ditto -c -k --keepParent "$APP" "$OUT/app.zip"
submit "$OUT/app.zip" "$OUT/notary-app.json"
rm -f "$OUT/app.zip"
xcrun stapler staple "$APP"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
ditto "$APP" "$STAGE/$NAME.app"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "$NAME" -srcfolder "$STAGE" -format UDZO -ov "$DRAFT" >/dev/null
codesign --timestamp --sign "$HASH" "$DRAFT"
submit "$DRAFT" "$OUT/notary-dmg.json"
xcrun stapler staple "$DRAFT"

# What a Mac that downloads it will decide.
spctl --assess --type execute --verbose=2 "$APP"
spctl --assess --type open --context context:primary-signature --verbose=2 "$DRAFT"
mv "$DRAFT" "$DMG"
(cd "$OUT" && shasum -a 256 "$(basename "$DMG")" | tee "$(basename "$DMG").sha256")
echo "Ready to share (commit $(cat "$OUT/commit.txt")): $DMG"
