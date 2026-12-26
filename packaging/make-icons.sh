#!/usr/bin/env bash
# Render the app icon (app/lavmfx/assets/lavmfx.svg) to the files the build
# uses: the window icon (128×128 raw RGBA, compiled in) and, given an output
# folder, PNGs for desktop entries / AppImage plus the Windows .ico and the
# macOS .icns (both also kept in assets/ for the packages).
# Needs rsvg-convert (librsvg) and ImageMagick (magick).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
svg="$here/../app/lavmfx/assets/lavmfx.svg"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
rsvg-convert -w 128 -h 128 "$svg" -o "$tmp/128.png"
magick "$tmp/128.png" -depth 8 "rgba:$here/../app/lavmfx/assets/icon-128.rgba"
if [[ $# -ge 1 ]]; then
    out=$1; mkdir -p "$out"
    for s in 16 32 48 64 128 256 512 1024; do rsvg-convert -w $s -h $s "$svg" -o "$out/lavmfx-$s.png"; done
    magick "$out"/lavmfx-{16,32,48,64,128,256}.png "$out/lavmfx.ico"
    cp "$out/lavmfx.ico" "$here/../app/lavmfx/assets/lavmfx.ico"
    # .icns = a header and PNGs, each behind a four-letter type and its length.
    python3 - "$out" <<'PY'
import struct, sys
from pathlib import Path
out = Path(sys.argv[1])
kinds = [(b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024), (b"ic11", 32), (b"ic12", 64)]
body = b""
for kind, size in kinds:
    png = (out / f"lavmfx-{size}.png").read_bytes()
    body += kind + struct.pack(">I", 8 + len(png)) + png
(out / "lavmfx.icns").write_bytes(b"icns" + struct.pack(">I", 8 + len(body)) + body)
PY
    cp "$out/lavmfx.icns" "$here/../app/lavmfx/assets/lavmfx.icns"
fi
