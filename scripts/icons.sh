#!/usr/bin/env bash
# CI only. Needs `librsvg2-bin` (apt-get install -y librsvg2-bin) and Node for npx.
# @tauri-apps/cli 2.13.0: Cargo.lock pins tauri 2.13.0; npm registry
# https://registry.npmjs.org/@tauri-apps/cli lists dist-tags.latest = 2.13.0.
set -euo pipefail
cd "$(dirname "$0")/.."
B=assets/brand/salted
mkdir -p build/icons "$B/png" site/public site/app
rsvg-convert -w 1024 -h 1024 "$B/icon.svg" -o build/icons/icon-1024.png
npx --yes @tauri-apps/cli@2.13.0 icon build/icons/icon-1024.png -o app/icons
for s in 16 32 64 128 256 512 1024; do
  rsvg-convert -w "$s" -h "$s" "$B/mark.svg" -o "$B/png/mark-$s.png"
done
rsvg-convert -w 1280 -h 640 "$B/social-preview.svg" -o "$B/png/social-preview.png"
cp "$B/mark.svg" site/public/icon.svg
rsvg-convert -w 180 -h 180 "$B/icon.svg" -o site/app/apple-icon.png
