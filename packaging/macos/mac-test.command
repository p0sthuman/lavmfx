#!/bin/bash
# Try LAVMFX on somebody's Mac from a USB drive, and take the results home.
# Copy this file and both .dmg files into one folder on the drive (exFAT),
# then double-click it on the Mac. Nothing is installed: the app runs from the
# .dmg with settings in a temporary folder that is deleted at the end.
#
# 1. starts the app by itself, takes a picture of its window and closes it;
# 2. starts it again for you to try things, until you quit it.
# Results: results/<date>-<chip>-macos<version>/ next to this file.
#
#   mac-test.command --auto     # only part 1; fails when the app didn't start
set -u
here=$(cd "$(dirname "$0")" && pwd)
arch=x86_64
[ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ] && arch=arm64
os=$(sw_vers -productVersion)
dmg=$(ls -t "$here"/lavmfx-*-macos-$arch.dmg 2>/dev/null | head -n 1)
if [ -z "$dmg" ]; then
    echo "No lavmfx-…-macos-$arch.dmg next to this file."
    exit 1
fi
out="$here/results/$(date +%Y-%m-%d-%H%M%S)-$arch-macos$os"
mkdir -p "$out" || exit 1
tmp=$(mktemp -d)
pid=
cleanup() {
    [ -n "$pid" ] && kill "$pid" 2>/dev/null
    hdiutil detach -quiet "$tmp/dmg" 2>/dev/null || hdiutil detach -quiet -force "$tmp/dmg" 2>/dev/null
    [ -d "$tmp/dmg/LAVMFX.app" ] || rm -rf "$tmp"
}
trap cleanup EXIT
say() { echo "$*" | tee -a "$out/report.txt"; }

mkdir "$tmp/dmg"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$tmp/dmg" "$dmg" || {
    say "FAIL: can't open ${dmg##*/}"
    exit 1
}
app="$tmp/dmg/LAVMFX.app/Contents/MacOS/lavmfx"
export LAVMFX_HOME="$tmp/home" RUST_LOG=info RUST_BACKTRACE=1

say "${dmg##*/}"
say "macOS $os, $(sysctl -n machdep.cpu.brand_string), $(($(sysctl -n hw.memsize) / 1073741824)) GB"
system_profiler SPDisplaysDataType 2>/dev/null | grep -E 'Chipset|Metal|VRAM|Resolution|Refresh' | sed 's/^ */  /' | tee -a "$out/report.txt"

echo
echo "Part 1: the app starts and closes by itself. Please wait (up to 2 minutes)."
LAVMFX_SCREENSHOT="$tmp/window.ppm" "$app" >"$out/log-1.txt" 2>&1 &
pid=$!
began=$SECONDS
started=0
while [ $((SECONDS - began)) -lt 120 ] && kill -0 $pid 2>/dev/null; do
    if [ -s "$tmp/window.ppm" ]; then
        started=1
        sleep 3 # finish writing, and see that it stays alive
        break
    fi
    sleep 1
done
if [ $started = 1 ] && kill -0 $pid 2>/dev/null; then
    say "PASS: started, window picture after $((SECONDS - began)) s"
else
    started=0
    say "FAIL: no window picture after $((SECONDS - began)) s (see log-1.txt)"
fi
cp "$tmp/window.ppm" "$out/" 2>/dev/null
kill $pid 2>/dev/null
wait $pid 2>/dev/null
pid=
grep -m1 'GPU:' "$out/log-1.txt" | tee -a "$out/report.txt"

if [ "${1:-}" != --auto ]; then
    echo
    echo "Part 2: the app opens again. Try things, then quit it with Cmd+Q."
    "$app" >"$out/log-2.txt" 2>&1
    say "Tried by hand; exit status $? (0 = closed normally)"
    echo
    echo "What worked, what didn't? One line each, an empty line to finish:"
    while IFS= read -r line && [ -n "$line" ]; do say "- $line"; done
fi
echo >>"$out/report.txt"
grep -hE 'ERROR|WARN|panicked|watchdog' "$out"/log-*.txt | sort | uniq -c | sort -rn | head -n 40 >>"$out/report.txt"
sync
echo
echo "Saved in $out"
[ $started = 1 ]
