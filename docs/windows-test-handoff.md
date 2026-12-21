# Windows test of the modular work (handoff)

Branch `windows-tests` holds everything since 0.3.6 (signals, Media Bin, control
panels, mixers, clock and timecode, and fixes: "Unreleased" in
[CHANGELOG.md](../CHANGELOG.md)). It was built, tested and used on Linux. For
Windows it has only been compile-checked. This file is the work list for the
Windows machine. Fill in [Results](#results) as you go.

Prompt to start it, in the Windows checkout:

> Read AGENTS.md and docs/windows-test-handoff.md on branch `windows-tests` and
> do "Do on Windows, before merging", in order.

## Rules for this session

- Commit only to `windows-tests`. Push it only if the human said you may. Never
  touch `main` or `modular`, and don't sign, tag or release anything.
- This repository is **public**. The report texts and `app.log` have the user
  name, computer name and home folder taken out, but the pictures of the app's
  window can show device names. So **don't commit the report folders**: write
  the results into this file and copy the folders to where the human wants them.
- Never close or change a LAVMFX the human has open, or their settings
  (`%APPDATA%\lavmfx`). `tools/mcp-check.py` uses its own settings folder.
- Tell the human before step 4: windows open and close by themselves for a few
  minutes, on every display. All test sound is silence.
- Don't run the `-setup.exe`: this branch still says 0.3.6, and installing it
  would replace the released 0.3.6.
- A failure is a result. Write it down with its output first. Then fix it if
  the cause is clear: one commit per fix, with a test where one is possible,
  and the failed step run again. If it isn't clear after an honest try, leave
  it, describe what you found, and go on with the next step.

## Do on Windows, before merging

Run everything in Git Bash, from the top of the checkout.

1. **Get the branch.**

   ```sh
   git status --short              # must be empty; if not, stop and ask
   git fetch origin
   git switch windows-tests && git pull --ff-only
   git log --oneline -3
   git ls-files --eol app/crates/update/testdata   # every line: w/lf
   ```

   If `w/crlf` shows up there, the files are from an older checkout: delete
   those two files and `git checkout -- app/crates/update/testdata`.

2. **Set up the build** (this shell only). What must be installed is listed in
   [packaging/README.md](../packaging/README.md) › "Building on Windows".

   ```sh
   deps=${LAVMFX_BUILD_DEPS:-$HOME/.local/opt/lavmfx-build}
   export FFMPEG_DIR=$(cygpath -w "$deps/ffmpeg-win")
   export LIBCLANG_PATH=$(cygpath -w "$(cygpath -u -F 38)/LLVM/bin")
   export PATH="$deps/ffmpeg-win/bin:$PATH"
   command -v cargo cmake python   # all three; Visual Studio has a cmake
   mkdir -p ../lavmfx-windows-report && export REPORT=$(cd ../lavmfx-windows-report && pwd)
   ```

3. **Code checks and build.** Start with the checks; the build uses other
   files, but both together are heavy, so one after the other.

   ```sh
   LAVMFX_CHECK_LOGS=$REPORT/check tools/check.sh | tee "$REPORT/check.txt"
   (cd app && cargo build --release --locked -p lavmfx -p lavmfx-mcp)
   ```

   Copy the summary into Results as it is, with every NOT CHECKED line. This
   machine has a real GPU, so the render tests must run here (CI skips them).

4. **The app through its MCP server**, with the app's own choice of graphics
   API and then with each one by name (about 2 minutes each):

   ```sh
   python tools/mcp-check.py --outputs --claude --out "$REPORT/mcp-default"
   python tools/mcp-check.py --outputs --backend vulkan --out "$REPORT/mcp-vulkan"
   python tools/mcp-check.py --outputs --backend dx12 --out "$REPORT/mcp-dx12"
   ```

   Leave the machine alone meanwhile: a minimised window stops drawing, and
   then the answers stop too. `--claude` lets a second Claude Code (Sonnet) do
   a small task through the server; it uses the signed-in account.

   For each run read `report.md`, and look at `snapshot.png` and the
   `window-*.png` files: text cut off or missing, wrong colours, empty panels?
   Write down the decoders named in the "Plays" lines and the seconds of
   "Every video effect draws".

5. **Try it as an assistant would.** Do things the script doesn't:

   ```sh
   python tools/mcp-check.py serve --minutes 30 > "$REPORT/serve.txt" 2>&1 &
   sleep 15; cat "$REPORT/serve.txt"      # where its test media are
   python tools/mcp-check.py call get_overview
   python tools/mcp-check.py call snapshot --png "$REPORT/look.png"
   ```

   Worth trying: a control panel with a multi select that selects layers, a
   sequencer colour track, a Media Bin with autopilot, `.avc` import if the
   human names a file, wrong arguments (is the error clear?). Note what was
   confusing in a tool's description or answer. For arguments that hold a
   control address, `export MSYS_NO_PATHCONV=1` first, or Git Bash may turn
   `/composition/…` into a Windows path. End it with
   `python tools/mcp-check.py stop`.

6. **The packages.** First move what is in `dist/` for this version aside:

   ```sh
   mkdir -p dist/keep-0.3.6 && mv dist/lavmfx-0.3.6-* dist/keep-0.3.6/ 2>/dev/null
   bash packaging/build-windows-native.sh 2>&1 | tee "$REPORT/package.txt"
   python tools/mcp-check.py --bin dist/lavmfx-0.3.6-windows-x86_64 --out "$REPORT/mcp-package"
   ```

   This run can only use the DLLs in the package. Then keep the new packages as
   test builds and put the released ones back:

   ```sh
   mkdir -p "$REPORT/packages" && mv dist/lavmfx-0.3.6-windows-x86_64* "$REPORT/packages/"
   mv dist/keep-0.3.6/* dist/ 2>/dev/null; rmdir dist/keep-0.3.6
   ```

7. **After fixes:** run `tools/check.sh` and the default run of step 4 once
   more on the final commit.

8. **Hand back.** Fill in Results, commit this file, and give the human the
   path of the report folder. If you may push: push `windows-tests`, wait for
   CI (`gh run watch`), and add its result.

## For the human at the machine

Things only a person can judge. The test build is in the report folder,
`packages/lavmfx-0.3.6-windows-x86_64/lavmfx.exe`. To keep your own settings
out of it, make an empty folder `lavmfx-data` next to it (portable mode).

1. Open your largest composition and play it for 10 minutes on the second
   display: smooth picture, sound in sync, no freeze when clips change fast.
2. Close the window while clips play: the program is gone from Task Manager
   within a few seconds.
3. Drag files from Explorer into the grid, the Media Bin and the timeline.
   Right-click a bin clip › Show in file manager.
4. Your audio interface: Preferences › Audio lists its inputs and channels, and
   the External FFT panel moves with the music. Play a plain `.wav`.
5. A MIDI controller: learn a fader and a pad; MIDI clock in and out.
6. Spout in and out with another program.
7. A control panel's web page on a phone (Windows asks about the firewall).

## Results

2026-12-21, Windows 11 Pro 10.0.26300, NVIDIA GeForce RTX 3070 Laptop GPU
(616.56) next to Intel UHD Graphics (32.0.101.6913), two 2560×1440 displays at
125 % and 150 %. Rust 1.100.1, FFmpeg 9. Done by Claude Code (Opus 5.5).

Steps 3, 4 (default) and 6 ran on `38271fc`, the last code commit. Step 3 and the
default run were also done on `65be74c`, before the fixes, with the same results
(`check-first`, `mcp-default-first` in the report folder). The Vulkan run was on
`65be74c`, the DirectX 12 run on `3d6c77b`.

| Step | Result | Notes |
|---|---|---|
| 3 `tools/check.sh` | PASS | Render tests ran on the RTX 3070 (Vulkan), none skipped |
| 3 release build | PASS | |
| 4 default | PASS: 40 of 40 | The app picks Vulkan. Claude (Sonnet) did its task in 11 turns, 13 s |
| 4 Vulkan | PASS: 39, 1 not checked | Not checked: the `--claude` task, not asked for in this run |
| 4 DirectX 12 | PASS: 39, 1 not checked | First try FAILED: starting took longer than the 60 s the script waited. Passes since `51519ca`; starts took 107 s and 78 s |
| 5 by hand | PASS, with remarks | See below |
| 6 packages | PASS: 38, 2 not checked | Only the package's own DLLs. Not checked: output windows and `--claude`, not asked for in this run. The setup `.exe` was built, not run. The released 0.3.6 files are back in `dist/`, checksums unchanged |
| 8 CI | Linux PASS, Windows PASS, **macOS NOT CHECKED** | Run 50884567780 on `38271fc`. It shows red because the macOS job never got a machine from GitHub ("not acquired by Runner"), as in the run before it on `65be74c`. Run that job again before merging |

`tools/check.sh` summary (`38271fc`):

```
PASS         rustfmt
PASS         clippy (windows)
PASS         tests (windows)
NOT CHECKED  test skipped 1×: skipping: NDI Runtime not found (install NDI Tools / NDI Runtime from ndi.video, or set its folder in Preferences › Video): LoadLibraryExW failed
NOT CHECKED  test skipped 1×: skipping: no reference/lavmfx-audio-effects.json (kept outside the repo)
NOT CHECKED  test skipped 1×: skipping: set LAVMFX_FFGL_TEST to a folder of FFGL plugins (tools/ffgl-test-plugins.sh builds some)
NOT CHECKED  Linux: can't be compiled here; see CI
NOT CHECKED  macOS: can't be compiled here; see CI
```

Decoders per format, the same in every run: H.264, HEVC and VP9 d3d11va; ProRes,
MJPEG and GIF software; HAP native BC; the rendered show (DXV) software.

"Every video effect draws" (113 effects), default / Vulkan / DX12: 10.3 s / 10.2 s /
10.4 s. Black at its defaults: UVMap. Sources black at their defaults: Blank,
Feedback, Slice Outline, Video Router, ISF/Audio Bars.

Pictures: nothing cut off, missing or in a wrong colour, and the backends look the
same. Only the timeline's track header is a little too low for its second row: the
layer list and M button reach a few pixels below it.

Failures and what was done (commit or open):

- **DirectX 12 starts slowly: worked around, the cause is open.** Windows' shader
  compiler (`d3dcompiler_47.dll`) keeps one core busy for 78 to 107 s, at every start
  and not only the first. `mcp-check.py` now waits 240 s (`51519ca`), and README and
  KNOWN-ISSUES say "at every start (a minute or two)" (`3d6c77b`). Not tried: wgpu's
  other compiler (DXC, one more DLL in the package), or splitting `effects.wgsl`.
- **Microphones were listed as capture devices:** fixed in `662278d`, with a test. This
  machine listed three sound inputs next to its two cameras.
- **A colour that isn't hex became white** (`"red"` for a colour track or control):
  fixed in `38271fc`, with a test; tried again in the app.
- **`check.sh` missed a skipped test**, because its message said "skipped": fixed in
  `2630875`.
- **`mcp-check.py`:** `window-timeline.png` showed the clip grid, and the audio device's
  name was cut off. Fixed in `51519ca`. So the Vulkan run, made before that, has no
  picture of the timeline panel; the default, DX12 and package runs do.

Tried by hand (step 5), and worked: a multi select that selects layers, in both
directions; a colour track on a Solid Color clip; a bin with Autopilot Next through
two stills, H.264 and HAP. Most wrong arguments got a clear answer. `.avc` import was
not tried (no file named).

Things that were unclear or could be better (all open):

- `set_parameter` answers only `ignored` for a value it can't use (text for a number,
  an unknown blend mode), not as an error and without the valid choices.
- Unknown keys are dropped silently: `{"type": "value", "nme": "typo"}` adds "Value 1".
- `toggles: 99` is accepted, although the description says 2..32.
- `cue` with `jump` to a cue point that isn't set answers `action`, as if it had worked.
- `edit_mixers` accepts the same layer for both sides.
- `get_signals` shows a layer multi select's labels as "Layer 1"…, not the given
  `labels`; `export` has the given ones.
- Bin Autopilot changes on the next bar, so a clip of just over 4 s stays 6 s at
  120 BPM. The tool's description doesn't say so.
- For this file: Visual Studio's `cmake` isn't on `PATH` in Git Bash, and `claude` may
  only exist inside the VS Code extension; both had to be added to `PATH` by hand.

## Then on Linux

Read Results and the reports, run `tools/check.sh` on the branch, move what was
confirmed into `docs/mcp-status.md` and `docs/NEEDS-TESTING.md`, delete this
file and its link in `AGENTS.md`, and merge `windows-tests` into `modular`.
