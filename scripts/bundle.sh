#!/bin/bash
# Builds target/Ferma.app: the window, fermad and fermactl in one signed bundle.
# Notifications (FR-AG-5) need the bundle identifier; the Dock badge works either way.
#
#   scripts/bundle.sh            release build, ad-hoc signature
#   SIGN_ID="Developer ID Application: ..." scripts/bundle.sh
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release -p ferma-app -p ferma-daemon -p fermactl
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# CFBundleVersion is a number (the count of commits), as Apple wants; About Ferma shows
# the commit from FermaCommit, with + when the tree has changes or new files.
build=$(git rev-list --count HEAD 2>/dev/null || echo 1)
commit=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
[ -z "$(git status --porcelain 2>/dev/null)" ] || commit="$commit+"
app=target/Ferma.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/ferma target/release/fermad target/release/fermactl "$app/Contents/MacOS/"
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
</dict>
</plist>
PLIST
codesign --force --sign "${SIGN_ID:--}" --options runtime --timestamp=none "$app/Contents/MacOS/fermactl" "$app/Contents/MacOS/fermad"
codesign --force --sign "${SIGN_ID:--}" --options runtime --timestamp=none "$app"
codesign --verify --deep --strict "$app"
echo "$app ($version, build $build, $commit)"
