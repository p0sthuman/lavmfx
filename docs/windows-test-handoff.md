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

Date, Windows version, GPU and driver:

| Step | Result | Notes |
|---|---|---|
| 3 `tools/check.sh` | | |
| 3 release build | | |
| 4 default | | |
| 4 Vulkan | | |
| 4 DirectX 12 | | |
| 5 by hand | | |
| 6 packages | | |
| 8 CI | | |

`tools/check.sh` summary:

```
```

Decoders per format, effects time (default / Vulkan / DX12):

Failures and what was done (commit or open):

Things that were unclear or could be better:

## Then on Linux

Read Results and the reports, run `tools/check.sh` on the branch, move what was
confirmed into `docs/mcp-status.md` and `docs/NEEDS-TESTING.md`, delete this
file and its link in `AGENTS.md`, and merge `windows-tests` into `modular`.
