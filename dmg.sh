#!/bin/bash
# Packages an already built "dist/3CS Audit.app" (./bundle.sh) into dist/3CS-Audit-macOS.dmg:
# the app, an Applications shortcut, the app icon as the volume icon, and a styled window
# (assets/dmg/background*.png from assets/dmg/make_background.swift, layout in
# assets/dmg/settings.py). Uses dmgbuild (`pip install dmgbuild`), which writes the Finder
# layout itself, so it needs no Finder scripting and works on CI machines.
#
#   ./dmg.sh                                 # dist/3CS Audit.app -> dist/3CS-Audit-macOS.dmg
#   APP=path.app OUT=x.dmg ./dmg.sh          # other paths
#   DMGBUILD=/path/to/dmgbuild ./dmg.sh      # dmgbuild not on PATH
set -euo pipefail
cd "$(dirname "$0")"

APP="${APP:-dist/3CS Audit.app}"
OUT="${OUT:-dist/3CS-Audit-macOS.dmg}"
DMGBUILD="${DMGBUILD:-dmgbuild}"
[ -d "$APP" ] || { echo "error: $APP not found; run ./bundle.sh first" >&2; exit 1; }
command -v "$DMGBUILD" >/dev/null || { echo "error: dmgbuild not found; pip install dmgbuild" >&2; exit 1; }

mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"
"$DMGBUILD" -s assets/dmg/settings.py -D app="$APP" "3CS Audit" "$OUT"
# Not signed on purpose: an ad-hoc signed image makes Gatekeeper assess the DMG and then
# the app, i.e. two "can't check for malicious software" prompts instead of one.
echo "Built $OUT ($(du -h "$OUT" | cut -f1))"
