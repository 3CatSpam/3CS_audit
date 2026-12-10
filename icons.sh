#!/bin/zsh
# Regenerates every icon size from logo.png (macOS: uses sips + iconutil). Run after changing the logo.
set -euo pipefail
cd "${0:A:h}"
for s in 16 32 48 128 256; do sips -z $s $s logo.png --out assets/icon-$s.png >/dev/null; done
set=$(mktemp -d)/AppIcon.iconset; mkdir -p "$set"
for s in 16 32 128 256 512; do
  sips -z $s $s logo.png --out "$set/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) logo.png --out "$set/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$set" -o assets/AppIcon.icns
echo "Icons regenerated from logo.png"
