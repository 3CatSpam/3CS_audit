#!/bin/zsh
# Builds "3CS Audit.app" (release by default; pass --debug for a quick unoptimized bundle).
set -euo pipefail
cd "${0:A:h}"

profile=release
[[ "${1:-}" == "--debug" ]] && profile=debug
# SKIP_BUILD=1: package an already-built binary (CI builds a universal one with lipo).
if [[ -z "${SKIP_BUILD:-}" ]]; then
  if [[ $profile == release ]]; then cargo build --release; else cargo build; fi
fi

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app="dist/3CS Audit.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "target/$profile/threecs-audit" "$app/Contents/MacOS/3CS Audit"
cp assets/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>3CS Audit</string>
  <key>CFBundleDisplayName</key><string>3CS Audit</string>
  <key>CFBundleIdentifier</key><string>app.threecs.audit</string>
  <key>CFBundleExecutable</key><string>3CS Audit</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <!-- Audited pages may be plain http (local dev servers, old sites): let web content load them. -->
  <key>NSAppTransportSecurity</key>
  <dict>
    <key>NSAllowsArbitraryLoadsInWebContent</key><true/>
    <key>NSAllowsLocalNetworking</key><true/>
  </dict>
  <!-- Saved audits open by double-click. -->
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>3CS Audit</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSItemContentTypes</key><array><string>app.threecs.audit.file</string></array>
      <key>LSHandlerRank</key><string>Owner</string>
    </dict>
  </array>
  <key>UTExportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key><string>app.threecs.audit.file</string>
      <key>UTTypeDescription</key><string>3CS Audit</string>
      <key>UTTypeConformsTo</key><array><string>public.json</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>3csaudit</string></array></dict>
    </dict>
  </array>
</dict>
</plist>
PLIST

# Ad-hoc signature so Gatekeeper lets a locally built copy run.
codesign --force --deep --sign - "$app" >/dev/null
echo "Built $app ($profile)"
