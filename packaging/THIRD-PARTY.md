# Third-party software in LAVMFX packages

LAVMFX itself is Copyright (C) 2026 Kage Bunshin (p0sthuman), under the GNU General Public
License v3.0 or later (`LICENSE`). Its source code:
<https://github.com/p0sthuman/lavmfx>.

## Rust crates

Every crate compiled into the program, with its licence and licence texts, is
listed in `licenses/rust-crates.txt`. All of them are under licences
compatible with the GPL-3.0 (mostly MIT / Apache-2.0; Ableton Link through
`rusty_link` is GPL-2.0-or-later).

## libusb (built into the program)

The Helios laser DAC support uses libusb 1.0.27, compiled from the source
that ships with the `libusb1-sys` crate and linked into the program
statically. libusb is under the GNU Lesser General Public License v2.1 or
later; its text is in `licenses/rust-crates.txt` under `libusb1-sys`. Its
source: <https://github.com/libusb/libusb/tree/v1.0.27>. Since LAVMFX's own
source is published under the GPL, you can rebuild the program with a changed
libusb.

## FFmpeg (bundled in the Windows `.zip`, the portable Linux `.tar.gz` and the `.AppImage`)

The FFmpeg libraries (`avcodec`, `avformat`, `avutil`, `avfilter`,
`avdevice`, `swscale`, `swresample`) are a GPL build of FFmpeg, licensed under
the GNU GPL v3 or later (`licenses/FFmpeg-LICENSE.txt`). They are the shared
"gpl" build from BtbN's FFmpeg-Builds, unmodified:

- Build: <https://github.com/BtbN/FFmpeg-Builds/releases/tag/autobuild-2026-10-31-12-59>
  (`ffmpeg-n9.0.2-39-g7adfbe40dc-…-gpl-shared-9.0`)
- FFmpeg source, the exact commit: <https://github.com/FFmpeg/FFmpeg/tree/7adfbe40dc>
- Build scripts, which pin the version of every library built into FFmpeg:
  <https://github.com/BtbN/FFmpeg-Builds/tree/autobuild-2026-10-31-12-59>

If any of these links stops working, open an issue at
<https://github.com/p0sthuman/lavmfx/issues> and you'll get the complete
corresponding source, free of charge. This offer is valid for at least three
years after the release that included the build.

The Arch / CachyOS package doesn't bundle FFmpeg; it uses the system's.

## FFmpeg and x264 (bundled in the macOS `.dmg`)

The macOS app carries its own GPL build of FFmpeg 9.0.3 with x264 linked in,
both unmodified and under the GNU GPL v2 or later (`licenses/FFmpeg-LICENSE.txt`,
`licenses/x264-LICENSE.txt`):

- FFmpeg source: <https://ffmpeg.org/releases/ffmpeg-9.0.3.tar.xz>
- x264 source, the exact commit:
  <https://code.videolan.org/videolan/x264/-/tree/b35605ace3ddf7c1a5d67a2eb553f034aef41d55>
- Build script with all options:
  <https://github.com/p0sthuman/lavmfx/blob/main/packaging/build-macos.sh>

The source offer above covers these too.

## Microsoft Visual C++ runtime (Windows packages built on Windows)

`msvcp140.dll`, `vcruntime140.dll` and `vcruntime140_1.dll` are Microsoft's
redistributable Visual C++ runtime, unmodified, under the Visual Studio licence
terms: <https://learn.microsoft.com/cpp/windows/redistributing-visual-cpp-files>.

## LLVM runtime (Windows `.zip` cross-built on Linux only)

`libc++.dll` and `libunwind.dll` come from the LLVM project (via llvm-mingw),
under the Apache License v2.0 with LLVM Exceptions:
<https://github.com/llvm/llvm-project>.
