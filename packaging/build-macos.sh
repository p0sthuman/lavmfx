#!/usr/bin/env bash
# macOS disk image for THIS Mac's kind of chip (run on macOS):
#
#   packaging/build-macos.sh            # dist/lavmfx-<v>-macos-<arm64|x86_64>.dmg
#   packaging/build-macos.sh --tests    # cargo test with the same FFmpeg, no .dmg
#
# .github/workflows/macos-dmg.yml runs it on GitHub's Macs for both chips.
# Needs Apple's Command Line Tools; Rust and everything else is fetched when
# missing (packaging/README.md, "Building on macOS"). No Homebrew: its
# libraries only run on the macOS version they were made for, and it has no
# Intel packages any more. Works with macOS's own bash 3.2.
#
# The app is signed "ad hoc" (no Apple developer account): it runs from a USB
# drive, but macOS asks for a confirmation when it was downloaded by a browser.
set -euo pipefail
[[ $(uname -s) == Darwin ]] || { echo "run this on a Mac" >&2; exit 1; }
if ! xcode-select -p >/dev/null 2>&1; then
    xcode-select --install || true
    echo "Install Apple's Command Line Tools in the window that opened, then run this again." >&2
    exit 1
fi
source "$(dirname "$0")/common.sh"

ffmpeg_version=9.0.3
ffmpeg_sha=ca9648b3add91f598ae8fecdddc18d8e58adc210efff22fd14a3ed39664aa7da
x264_commit=b35605ace3ddf7c1a5d67a2eb553f034aef41d55 # the "stable" branch
cmake_version=4.5.2
cmake_sha=55d0cc30ab949dfa074a84cce5b90b45554ed035e032cd6470bc8dae09e86778
nasm_version=3.02
nasm_sha=4c1bbb09853f5f5ffc9b7832cbc9366c4761bc79ce7ffb148b0e427e5f3fa114
rust_version=1.100.0

export MACOSX_DEPLOYMENT_TARGET=11.0 # the oldest macOS the app is built for
arch=$(uname -m)
jobs=$(sysctl -n hw.ncpu)
deps="${LAVMFX_BUILD_DEPS:-$HOME/.local/opt/lavmfx-build}/macos-$arch"
ff="$deps/ffmpeg"
x264="$deps/x264"
# FFmpeg keeps its configure line in the library: a made-up prefix instead of
# a home folder. relink_ffmpeg then points the libraries at where they are.
prefix=/lavmfx-ffmpeg
libs="avcodec avdevice avfilter avformat avutil swresample swscale"
mkdir -p "$deps/bin"

fetch() { # fetch <url> <sha256>: into $deps, checked
    local file="$deps/${1##*/}"
    [[ -f $file ]] || curl -fL --retry 3 -o "$file.part" "$1"
    [[ -f $file ]] || mv "$file.part" "$file"
    echo "$2  $file" | shasum -a 256 -c - || { rm -f "$file"; exit 1; }
}

tools() {
    [[ -f $HOME/.cargo/env ]] && source "$HOME/.cargo/env"
    if ! command -v cargo >/dev/null; then
        echo "== Rust $rust_version"
        curl --proto '=https' --tlsv1.2 -fsS https://sh.rustup.rs |
            sh -s -- -y --profile minimal --default-toolchain "$rust_version"
        source "$HOME/.cargo/env"
    fi
    if ! command -v cmake >/dev/null; then
        echo "== CMake $cmake_version"
        local c="cmake-$cmake_version-macos-universal"
        fetch "https://github.com/Kitware/CMake/releases/download/v$cmake_version/$c.tar.gz" $cmake_sha
        [[ -d $deps/$c ]] || tar -xzf "$deps/$c.tar.gz" -C "$deps"
        export PATH="$deps/$c/CMake.app/Contents/bin:$PATH"
    fi
    if [[ $arch == x86_64 ]] && ! command -v nasm >/dev/null; then
        echo "== nasm $nasm_version"
        fetch "https://nasm.us/pub/nasm/releasebuilds/$nasm_version/macosx/nasm-$nasm_version-macosx.zip" $nasm_sha
        unzip -qo "$deps/nasm-$nasm_version-macosx.zip" -d "$deps"
        chmod +x "$deps/nasm-$nasm_version/nasm"
        export PATH="$deps/nasm-$nasm_version:$PATH"
    fi
}

build_x264() {
    [[ -f $x264/.done-$x264_commit ]] && return
    echo "== x264"
    rm -rf "$deps/x264-src" "$x264"
    git init -q "$deps/x264-src"
    git -C "$deps/x264-src" fetch -q --depth 1 https://code.videolan.org/videolan/x264.git "$x264_commit"
    git -C "$deps/x264-src" checkout -q FETCH_HEAD
    (cd "$deps/x264-src" && ./configure --prefix="$x264" --enable-static --enable-pic --disable-cli --disable-opencl &&
        make -j"$jobs" && make install)
    cp "$deps/x264-src/COPYING" "$x264/COPYING"
    touch "$x264/.done-$x264_commit"
}

build_ffmpeg() {
    local done="$ff/.done-$ffmpeg_version-$x264_commit"
    [[ -f $done ]] && return
    echo "== FFmpeg $ffmpeg_version"
    fetch "https://ffmpeg.org/releases/ffmpeg-$ffmpeg_version.tar.xz" $ffmpeg_sha
    rm -rf "$deps/ffmpeg-$ffmpeg_version" "$deps/stage" "$ff"
    tar -xJf "$deps/ffmpeg-$ffmpeg_version.tar.xz" -C "$deps"
    # FFmpeg only finds x264 through pkg-config, which macOS doesn't have:
    # answer the questions it asks.
    cat >"$deps/bin/pkg-config" <<SHIM
#!/bin/sh
case "\$*" in
    --version) echo 0.29 ;;
    *--exists*x264) exit 0 ;;
    *--cflags*x264) echo "-I$x264/include" ;;
    *--libs*x264) echo "-L$x264/lib -lx264 -lpthread -lm" ;;
    *--variable=includedir*x264) echo "$x264/include" ;;
    *) exit 1 ;;
esac
SHIM
    chmod +x "$deps/bin/pkg-config"
    # No autodetection: nothing from Homebrew may slip in.
    # iconv (subtitle text only) is off: with these options configure turns it on
    # without linking it.
    (cd "$deps/ffmpeg-$ffmpeg_version" && PATH="$deps/bin:$PATH" ./configure --prefix=$prefix --cc=clang \
        --enable-gpl --enable-libx264 --enable-shared --disable-static --disable-doc --disable-ffplay \
        --disable-autodetect --disable-iconv --enable-zlib --enable-bzlib \
        --enable-videotoolbox --enable-audiotoolbox --enable-avfoundation \
        --extra-ldflags=-Wl,-headerpad_max_install_names &&
        make -j"$jobs" && make install DESTDIR="$deps/stage") || {
        tail -n 40 "$deps/ffmpeg-$ffmpeg_version/ffbuild/config.log" >&2
        exit 1
    }
    mv "$deps/stage$prefix" "$ff"
    relink "$prefix/lib" "$ff/lib" "$ff"/bin/ff* "$ff"/lib/*.dylib
    touch "$done"
}

# relink <old folder> <new folder> <file…>: change where the files look for
# the FFmpeg libraries, and sign them again (the change breaks the signature).
relink() {
    local old=$1 new=$2 f n base
    shift 2
    for f in "$@"; do
        [[ -L $f ]] && continue
        for n in $libs; do
            base=$(lib_name "$n")
            install_name_tool -change "$old/$base" "$new/$base" "$f"
            case "${f##*/}" in lib$n.*) install_name_tool -id "$new/$base" "$f" ;; esac
        done
        codesign --force --sign - "$f"
    done
}
lib_name() { basename "$(otool -D "$ff/lib/lib$1.dylib" | tail -n 1)"; } # libavcodec.63.dylib

# What cargo needs to find FFmpeg, libclang and Apple's headers.
build_env() {
    export FFMPEG_DIR="$ff" PATH="$ff/bin:$PATH"
    local dev d
    dev=$(xcode-select -p)
    for d in "$dev/usr/lib" "$dev/Toolchains/XcodeDefault.xctoolchain/usr/lib"; do
        [[ -f $d/libclang.dylib ]] && export LIBCLANG_PATH="$d"
    done
    BINDGEN_EXTRA_CLANG_ARGS="--sysroot=$(xcrun --show-sdk-path)"
    export BINDGEN_EXTRA_CLANG_ARGS CARGO_INCREMENTAL=0
}

tools
build_x264
build_ffmpeg
build_env

if [[ ${1:-} == --tests ]]; then
    cd "$app"
    exec cargo test --workspace --locked --no-fail-fast -- --nocapture
fi

echo "== LAVMFX $version"
export CFLAGS="-ffile-prefix-map=$HOME=~" CXXFLAGS="-ffile-prefix-map=$HOME=~"
(cd "$app" && RUSTFLAGS="${RUSTFLAGS:-} $remap -C link-arg=-Wl,-headerpad_max_install_names" \
    cargo build --release --locked -p lavmfx -p lavmfx-mcp)

name="lavmfx-$version-macos-$arch"
out="$dist/$name"
bundle="$out/LAVMFX.app"
c="$bundle/Contents"
rm -rf "$out"
mkdir -p "$c/MacOS" "$c/Frameworks" "$c/Resources"
bin="${CARGO_TARGET_DIR:-$app/target}/release"
cp "$bin/lavmfx" "$bin/lavmfx-mcp" "$c/MacOS/"
strip -Sx "$c/MacOS/lavmfx" "$c/MacOS/lavmfx-mcp"
for n in $libs; do cp -L "$ff/lib/$(lib_name "$n")" "$c/Frameworks/"; done
cp "$app/lavmfx/assets/lavmfx.icns" "$c/Resources/"
sed -e "s/@VERSION@/$version/g" -e "s/@MINIMUM@/$MACOSX_DEPLOYMENT_TARGET/" "$root/packaging/macos/Info.plist" >"$c/Info.plist"
plutil -lint "$c/Info.plist"
copy_licenses "$c/Resources" "$(rustc -vV | sed -n 's/^host: //p')"
cp "$deps/ffmpeg-$ffmpeg_version/COPYING.GPLv2" "$c/Resources/licenses/FFmpeg-LICENSE.txt"
cp "$x264/COPYING" "$c/Resources/licenses/x264-LICENSE.txt"
cp "$c/Resources/LICENSE" "$out/LICENSE"

# lavmfx last: signing the app's main program needs everything else signed.
relink "$ff/lib" "@executable_path/../Frameworks" "$c"/Frameworks/*.dylib "$c/MacOS/lavmfx-mcp" "$c/MacOS/lavmfx"
codesign --force --sign - "$bundle"
codesign --verify --deep --strict "$bundle"

echo "== Checks"
for f in "$c"/MacOS/* "$c"/Frameworks/*; do
    # Only macOS's own libraries and the ones in the app.
    if otool -L "$f" | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/|@executable_path/)'; then
        echo "${f##*/} needs a library that other Macs don't have (above)" >&2
        exit 1
    fi
    if strings -a "$f" | grep -F "$HOME/"; then
        echo "${f##*/} holds a path of this computer (above)" >&2
        exit 1
    fi
done
"$c/MacOS/lavmfx-mcp" --version

ln -s /Applications "$out/Applications"
dmg="$dist/$name.dmg"
rm -f "$dmg"
for try in 1 2 3; do # "Resource busy" happens while macOS indexes the folder
    hdiutil create -quiet -volname "LAVMFX $version" -srcfolder "$out" -format UDZO "$dmg" && break
    [[ $try == 3 ]] && exit 1
    sleep 5
done
hdiutil verify -quiet "$dmg"
rm -rf "$out"
echo "$dmg"
