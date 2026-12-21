#!/bin/bash
# Builds target/Ferma.app: the window, fermad, fermactl, ferma-update and ferma-text in one signed bundle.
# Notifications (FR-AG-5) need the bundle identifier; the Dock badge works either way.
#
#   scripts/bundle.sh            release build, ad-hoc signature
#   SIGN_ID="Developer ID Application: ..." scripts/bundle.sh
#                                signed with a secure timestamp, as notarization wants
#   SIGN_ID=... NOTARY_PROFILE=ferma scripts/bundle.sh
#                                also notarized and stapled: target/Ferma-<version>.zip opens on
#                                any Mac without a Gatekeeper warning. The profile comes from
#                                xcrun notarytool store-credentials (docs/testing.md, section 1.4).
set -euo pipefail
cd "$(dirname "$0")/.."
# A build for others carries no local paths: the home folder (sources of crates under
# ~/.cargo) becomes "~", and the debug map, which names every object file of the build, goes.
# Only then: other RUSTFLAGS would rebuild everything each time.
if [ "${SIGN_ID:--}" != - ]; then
  export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=~ -C strip=debuginfo"
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# CFBundleVersion is a number (the count of commits), as Apple wants; About Ferma shows
# the commit from FermaCommit, with + when the tree has changes or new files.
build=$(git rev-list --count HEAD 2>/dev/null || echo 1)
# The same number goes into the programs: a window hands sessions only to a newer
# fermad (FR-SES-10).
export FERMA_BUILD=$build
commit=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
if [ -n "$(git status --porcelain 2>/dev/null)" ]; then
  commit="$commit+"
  # What others get is what a commit holds. ALLOW_DIRTY=1 for a trial of the update itself.
  if [ "${SIGN_ID:--}" != - ] && [ -z "${ALLOW_DIRTY:-}" ]; then
    echo "the tree has changes: commit them before a build for others" >&2
    git status --short >&2
    exit 1
  fi
fi
cargo build --locked --release -p ferma-app -p ferma-daemon -p fermactl -p ferma-update -p ferma-text
app=target/Ferma.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Helpers" "$app/Contents/Resources"
cp target/release/ferma target/release/fermad target/release/fermactl target/release/ferma-update "$app/Contents/MacOS/"
# A program with windows beside `ferma` is a second Ferma to macOS: the same bundle identifier.
cp target/release/ferma-text "$app/Contents/Helpers/"
# `strings` does not look everywhere in a program; grep -a does.
if [ "${SIGN_ID:--}" != - ]; then
  for program in "$app"/Contents/MacOS/* "$app"/Contents/Helpers/*; do
    for path in "$HOME" "$PWD"; do
      if LC_ALL=C grep -aqF "$path" "$program"; then
        echo "$program carries the local path $path" >&2
        exit 1
      fi
    done
  done
fi
# The app icon, drawn by scripts/icon.py: the layered Icon Composer icon when Xcode's
# actool is there (the system draws the glass, clear and tinted looks), else the flat icns.
icon_name=''
if xcrun -f actool >/dev/null 2>&1 \
  && xcrun actool assets/icon/Ferma.icon --compile "$app/Contents/Resources" --platform macosx \
    --minimum-deployment-target 14.0 --app-icon Ferma --output-partial-info-plist target/icon-partial.plist >/dev/null; then
  icon_name='<key>CFBundleIconName</key><string>Ferma</string>'
else
  if xcrun -f actool >/dev/null 2>&1; then
    # actool is there but failed: say why instead of quietly shipping the flat icon.
    echo "warning: actool could not compile assets/icon/Ferma.icon; the flat Ferma.icns goes in" >&2
    xcrun actool assets/icon/Ferma.icon --compile "$(mktemp -d)" --platform macosx --minimum-deployment-target 14.0 \
      --app-icon Ferma --output-partial-info-plist /dev/null >&2 || true
  fi
  cp assets/icon/Ferma.icns "$app/Contents/Resources/"
fi
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>dev.ferma.Ferma</string>
  <key>CFBundleName</key><string>Ferma</string>
  <key>CFBundleDisplayName</key><string>Ferma</string>
  <key>CFBundleExecutable</key><string>ferma</string>
  <key>CFBundleIconFile</key><string>Ferma</string>
  $icon_name
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$build</string>
  <key>FermaCommit</key><string>$commit</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <!-- macOS asks for these in the name of Ferma when a program in a tab wants them. -->
  <key>NSAppleEventsUsageDescription</key><string>A program in a tab of Ferma wants to control another app.</string>
  <key>NSMicrophoneUsageDescription</key><string>A program in a tab of Ferma wants to use the microphone.</string>
  <key>NSCameraUsageDescription</key><string>A program in a tab of Ferma wants to use the camera.</string>
  <key>NSContactsUsageDescription</key><string>A program in a tab of Ferma wants to read your contacts.</string>
  <key>NSCalendarsFullAccessUsageDescription</key><string>A program in a tab of Ferma wants to use your calendars.</string>
  <key>NSRemindersFullAccessUsageDescription</key><string>A program in a tab of Ferma wants to use your reminders.</string>
  <key>NSPhotoLibraryUsageDescription</key><string>A program in a tab of Ferma wants to use your photos.</string>
  <key>NSLocationUsageDescription</key><string>A program in a tab of Ferma wants to know where you are.</string>
  <!-- FR-WIN-8: a folder dropped on the Dock icon or opened with Open With; Alternate: Finder
       keeps opening folders itself. -->
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Folder</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>public.folder</string></array>
    </dict>
  </array>
  <!-- FR-WIN-8: the services of Finder's context menu, for a folder or a file (its folder). -->
  <key>NSServices</key>
  <array>
    <dict>
      <key>NSMenuItem</key><dict><key>default</key><string>New Ferma Tab Here</string></dict>
      <key>NSMessage</key><string>newTabHere</string>
      <key>NSRequiredContext</key><dict/>
      <key>NSSendFileTypes</key><array><string>public.item</string></array>
    </dict>
    <dict>
      <key>NSMenuItem</key><dict><key>default</key><string>New Ferma Window Here</string></dict>
      <key>NSMessage</key><string>newWindowHere</string>
      <key>NSRequiredContext</key><dict/>
      <key>NSSendFileTypes</key><array><string>public.item</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST
# An ad-hoc signature has no timestamp; a Developer ID one needs Apple's (notarization checks it).
sign_id="${SIGN_ID:--}"
timestamp=--timestamp=none
[ "$sign_id" = - ] || timestamp=--timestamp
codesign --force --sign "$sign_id" --options runtime "$timestamp" "$app/Contents/MacOS/fermactl" \
  "$app/Contents/MacOS/ferma-update" "$app/Contents/Helpers/ferma-text"
# For macOS Ferma answers for the programs in its tabs. With the hardened runtime it refuses them,
# without asking, what Ferma has no entitlement for; with it, macOS asks the user (scripts/tabs.entitlements).
codesign --force --sign "$sign_id" --options runtime "$timestamp" --entitlements scripts/tabs.entitlements \
  "$app/Contents/MacOS/fermad"
codesign --force --sign "$sign_id" --options runtime "$timestamp" --entitlements scripts/tabs.entitlements "$app"
codesign --verify --deep --strict "$app"
if [ -n "${NOTARY_PROFILE:-}" ]; then
  [ "$sign_id" != - ] || { echo "NOTARY_PROFILE needs SIGN_ID: Apple does not notarize ad-hoc signatures" >&2; exit 1; }
  zip=target/Ferma-$version.zip
  rm -f "$zip"
  ditto -c -k --keepParent "$app" "$zip"
  xcrun notarytool submit "$zip" --keychain-profile "$NOTARY_PROFILE" --wait --output-format json >target/notary.json
  status=$(sed -n 's/.*"status" *: *"\([^"]*\)".*/\1/p' target/notary.json)
  if [ "$status" != Accepted ]; then
    id=$(sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p' target/notary.json)
    echo "notarization: $status; the log: xcrun notarytool log $id --keychain-profile $NOTARY_PROFILE" >&2
    exit 1
  fi
  # The ticket goes into the app, so it opens offline too; the zip is made again with it inside.
  xcrun stapler staple "$app"
  rm -f "$zip"
  ditto -c -k --keepParent "$app" "$zip"
  # ferma-update of the installed Ferma takes a release only with this file (FR-UPD-1).
  (cd target && shasum -a 256 "$(basename "$zip")" >"$(basename "$zip").sha256")
  spctl --assess --type execute "$app"
  echo "$zip and $zip.sha256: notarized"
fi
echo "$app ($version, build $build, $commit)"
