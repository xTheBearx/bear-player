#!/bin/sh
# Rebuild the desktop and installer images from the registered Bear mark.
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export SOURCE_DATE_EPOCH=0
inkscape icon.svg --export-filename="$work/mark.png" --export-width=512
magick "$work/mark.png" -strip -depth 8 "PNG32:$work/icon-512.png"
magick "$work/mark.png" -resize 256x256 -strip -depth 8 "PNG32:$work/icon.png"
sizes=256,128,64,48,40,32,24,20,16
magick "$work/icon.png" -strip -define "icon:auto-resize=$sizes" \
    "$work/icon.ico"
for f in icon.png icon-512.png icon.ico; do
    if [ "${1:-}" = --check ]; then
        cmp "$work/$f" "$f"
    else
        cp "$work/$f" "$f"
    fi
done
