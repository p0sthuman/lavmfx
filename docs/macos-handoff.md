# macOS: first build and test

LAVMFX has never been started on a Mac. CI compile-checks it: the last pass
was on 2026-12-24 with the 0.5.2 code. The job for 0.5.3 was cancelled before
it got a machine, so the timeline-drag change in `crates/media/src/player.rs`
and `ffmpeg.rs` hasn't been compiled on macOS yet.

Goal of this session: build from source, start the app, and write down what
works and what doesn't. **Not in scope:** a `.app`, a `.dmg`, signing, Syphon.

The commands are for Terminal and work with or without an AI agent. For an
agent:

- Read `AGENTS.md` first. Work on a branch named `macos`, not on `modular`.
- Don't commit or push until the human says so.
- Tell the human before a window opens. Play no sound: use silent media, or
  ask them to turn the volume down.
- A fix goes in macOS-only code (`cfg(target_os = "macos")`) where possible.
  Shared code also has to pass on Linux and Windows, which only CI can check
  from a Mac.
- This file is public: no user names, home folders or computer names in the
  results.

## Do on macOS, before merging

### 1. Look at the Mac

The first line lets the Mac's shell accept the `#` comments in these commands;
step 5 makes that permanent for this work.

```sh
setopt interactivecomments
sw_vers; uname -m; sysctl -n machdep.cpu.brand_string hw.memsize
df -h ~
```

`x86_64` is an Intel Mac, `arm64` is Apple silicon. Have about 20 GB free. On
Linux a release build takes 2 GB and the test build about 5 GB more; the rest
is for Apple's tools, Rust, Homebrew and FFmpeg. With less, do steps 2 to 6
and skip step 8, which makes the test build.

### 2. Tools

```sh
xcode-select --install      # a dialog opens; wait until it has finished
```

Homebrew, if `brew --version` finds nothing (it prints one or two commands at
the end that put `brew` on the PATH: run them):

```sh
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)"
```

Rust, the version CI uses:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.100.0 -c clippy,rustfmt
. "$HOME/.cargo/env"
```

If Rust was already installed:
`rustup toolchain install 1.100.0 --profile minimal -c clippy,rustfmt && rustup default 1.100.0`.

### 3. The code

```sh
git clone https://github.com/p0sthuman/lavmfx.git
cd lavmfx
git switch modular && git switch -c macos
ls docs/macos-handoff.md    # missing: modular hasn't been pushed from Linux yet
```

Run everything below from this `lavmfx` folder.

### 4. FFmpeg and CMake

**Apple silicon:**

```sh
brew install ffmpeg cmake
```

**Intel:** don't run `brew install ffmpeg`, `cmake` or `llvm`. Homebrew no
longer has ready-made Intel packages of them and would compile them, with
everything they need, on this Mac. Instead, take CMake from its makers and
build only the FFmpeg parts the app needs:

```sh
brew install nasm x264 pkgconf      # small, even when compiled here
mkdir -p ~/lavmfx-mac && (
  set -e
  cd ~/lavmfx-mac
  curl -fLO https://github.com/Kitware/CMake/releases/download/v4.5.2/cmake-4.5.2-macos-universal.tar.gz
  curl -fLO https://ffmpeg.org/releases/ffmpeg-9.0.3.tar.xz
  shasum -a 256 -c <<'SUMS'
55d0cc30ab949dfa074a84cce5b90b45554ed035e032cd6470bc8dae09e86778  cmake-4.5.2-macos-universal.tar.gz
ca9648b3add91f598ae8fecdddc18d8e58adc210efff22fd14a3ed39664aa7da  ffmpeg-9.0.3.tar.xz
SUMS
  tar -xzf cmake-4.5.2-macos-universal.tar.gz
  tar -xJf ffmpeg-9.0.3.tar.xz
  cd ffmpeg-9.0.3
  ./configure --prefix="$HOME/lavmfx-mac/ffmpeg" --enable-gpl --enable-libx264 \
    --enable-shared --disable-static --disable-doc --disable-ffplay --disable-sdl2
  make -j"$(sysctl -n hw.ncpu)"
  make install
)
```

This FFmpeg has no HAP, HEVC, VP9 or MP3 *encoder*. The app still plays those
formats; only the test files for them can't be made, so those checks are
reported as skipped or NOT CHECKED.

### 5. Settings for every new Terminal window

Make the file once:

```sh
mkdir -p ~/lavmfx-mac && cat > ~/lavmfx-mac/env.sh <<'ENV'
[ -n "$ZSH_VERSION" ] && setopt interactivecomments
. "$HOME/.cargo/env"
if [ -d "$HOME/lavmfx-mac/ffmpeg" ]; then       # Intel: built in step 4
  export FFMPEG_DIR="$HOME/lavmfx-mac/ffmpeg"
  export PATH="$FFMPEG_DIR/bin:$HOME/lavmfx-mac/cmake-4.5.2-macos-universal/CMake.app/Contents/bin:$PATH"
else                                            # Apple silicon: Homebrew's
  export FFMPEG_DIR="$(brew --prefix ffmpeg)"
fi
# libclang from Apple's tools (Command Line Tools, or full Xcode).
dev="$(xcode-select -p)"
for d in "$dev/usr/lib" "$dev/Toolchains/XcodeDefault.xctoolchain/usr/lib"; do
  [ -f "$d/libclang.dylib" ] && export LIBCLANG_PATH="$d"
done
export BINDGEN_EXTRA_CLANG_ARGS="--sysroot=$(xcrun --show-sdk-path)"
export CARGO_INCREMENTAL=0                      # saves several GB
ENV
```

Load it now, and again in each new window, then check:

```sh
. ~/lavmfx-mac/env.sh
cmake --version | head -1; ffmpeg -version | head -1; echo "$FFMPEG_DIR | $LIBCLANG_PATH"
ffmpeg -hide_banner -hwaccels       # should list videotoolbox
```

### 6. Build and start

```sh
(cd app && caffeinate -i cargo build --release --locked -p lavmfx -p lavmfx-mcp)
```

If it stops, keep the first `error` and the 20 lines after it. Then start it
with its own settings folder:

```sh
LAVMFX_HOME="$HOME/lavmfx-mac/home" RUST_LOG=info RUST_BACKTRACE=1 \
  ./app/target/release/lavmfx 2>&1 | tee ~/lavmfx-mac/first-run.log
```

Note how long it takes until the window shows, which GPU the log names, and
every line with `ERROR`, `WARN`, `panicked` or `watchdog`.

### 7. The automatic app check

It opens a window for a few minutes. The test media are silent.

```sh
python3 tools/mcp-check.py --out ~/lavmfx-mac/mcp-report
```

Don't pass `--backend`: its choices are for Linux and Windows, and without it
the app uses Metal. The check that closes the window is only built for
Windows, so NOT CHECKED is expected there.

### 8. The code checks (needs the extra 5 GB)

```sh
caffeinate -i tools/check.sh
```

Copy the whole summary into the results, with every FAIL and NOT CHECKED line.

### 9. By hand

Start the app as in step 6. Write OK, or what happened instead.

1. **Clips:** drag a video from Finder onto a grid cell. Does it land in the
   cell under the pointer? (macOS doesn't tell the app where the drop was, so
   it may be off.) Play it, then drag its timeline: the picture should follow.
2. **Text and mouse:** text is sharp on a Retina display; the wheel and
   two-finger scrolling on sliders and lists move at a usable speed.
3. **Shortcuts:** they use Cmd where Linux uses Ctrl. Try Cmd+S, Cmd+Z,
   Cmd+Shift+Z, Cmd+O, Cmd+comma.
4. **Files:** save, quit with Cmd+Q, open the composition again. Does quitting
   with unsaved changes ask first?
5. **Sound** (volume low): a clip with sound plays, and the output device can
   be changed in Preferences.
6. **Audio input:** choose the microphone for the audio analysis. macOS asks
   for permission, for Terminal; allow it. Do the levels move?
7. **Camera:** the built-in camera shows under the capture devices and gives a
   picture. This code has never run on a Mac.
8. **Output:** windowed, then fullscreen, then fullscreen on a second display
   if there is one. Close it again. Unplug and replug the display while the
   app runs.
9. **Recording:** record 10 s as H.264, and play the file in QuickTime.
10. **MIDI and phone control**, if at hand: a MIDI controller; the control
    panel's web page from a phone (macOS may ask to allow connections).
11. **Load:** two or three layers with effects for 10 minutes. Note the fps,
    and the app's memory in Activity Monitor at the start and at the end.

**Known gaps, no need to report:** Syphon and FFGL plugins aren't built for
macOS, the CPU and RAM meters are missing, and in-app updates can't install.

## Send back

Fill in "Results" below. Then, when the human agrees, commit this file and any
fixes to `macos`; the human pushes the branch. No commits from the Mac?
Copy the results and `~/lavmfx-mac/first-run.log` to the Linux machine
instead. The log can hold home-folder paths, so keep it out of the repo.

To free the space afterwards: delete `app/target` and `~/lavmfx-mac` (which
also holds the test settings and the log).

On Linux: read the results, let CI pass on `macos`, merge it into `modular`,
and delete this file and its link in `AGENTS.md`.

## Results

- Mac, macOS version, chip, GPU, memory:
- Build (time, errors, changes needed):
- First start (seconds, GPU in the log, warnings):
- `mcp-check.py` (summary):
- `check.sh` (summary):
- By hand, 1 to 11:
