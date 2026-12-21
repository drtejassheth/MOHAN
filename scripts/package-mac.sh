#!/bin/sh
# Build MOHAN.app and its installer for macOS.
#   sh scripts/package-mac.sh [--universal] [OUT_DIR]        (OUT_DIR defaults to dist/)
# Writes:
#   OUT_DIR/MOHAN.app                    the app: the screens (MOHAN) and its own server (mohan-server)
#   OUT_DIR/MOHAN-<version>-mac.dmg      the installer people download: open it, drag MOHAN to Applications
#   OUT_DIR/MOHAN-<version>-mac.zip      the same app, for the built-in updater
# --universal builds for Apple Silicon and Intel Macs together
#   (needs once: rustup target add aarch64-apple-darwin x86_64-apple-darwin).
# The app is not signed with an Apple Developer ID, so the first time it is opened macOS asks the person to
# confirm (System Settings > Privacy & Security > Open Anyway). Updates made by the app itself do not ask again.
set -eu
UNIVERSAL=0
OUT=dist
for a in "$@"; do
  case "$a" in
    --universal) UNIVERSAL=1 ;;
    *) OUT="$a" ;;
  esac
done
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
VERSION="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)"
[ -n "$VERSION" ] || { echo "could not read the version from Cargo.toml" >&2; exit 1; }

if [ "$UNIVERSAL" = 1 ]; then
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release -p mohan-api -p mohan-desktop --target "$t"
  done
  bin() { lipo -create -output "$2" "target/aarch64-apple-darwin/release/$1" "target/x86_64-apple-darwin/release/$1"; }
else
  cargo build --release -p mohan-api -p mohan-desktop
  bin() { cp "target/release/$1" "$2"; }
fi

mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
APP="$OUT/MOHAN.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
bin mohan-desktop "$APP/Contents/MacOS/MOHAN"
bin mohan-api "$APP/Contents/MacOS/mohan-server"
cp packaging/mac/MOHAN.icns "$APP/Contents/Resources/MOHAN.icns"
sed "s/@VERSION@/$VERSION/g" packaging/mac/Info.plist > "$APP/Contents/Info.plist"
# Ad-hoc signature: required for the app to run on Apple Silicon, and seals the bundle.
codesign --force --deep --sign - "$APP"

DMG="$OUT/MOHAN-$VERSION-mac.dmg"
ZIP="$OUT/MOHAN-$VERSION-mac.zip"
rm -f "$DMG" "$ZIP"
ditto -c -k --keepParent "$APP" "$ZIP"
STAGE="$(mktemp -d)"
ditto "$APP" "$STAGE/MOHAN.app"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "MOHAN $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG" >/dev/null
rm -rf "$STAGE"
echo "MOHAN $VERSION for macOS:"
ls -lh "$DMG" "$ZIP" | awk '{print "  " $5 "  " $9}'
