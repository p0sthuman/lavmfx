# macOS: build the .dmg and test it on real Macs

LAVMFX has never been started on a Mac. Everything that can be automated is:

| What | Where |
|---|---|
| Build both `.dmg` files (Apple silicon, Intel), start the app from each, run `mcp-check.py` and the tests | GitHub, on every push to the branch `macos` (`.github/workflows/macos-dmg.yml`) |
| The same build on your own Mac | `packaging/build-macos.sh` |
| Try it on somebody's Mac and take the logs home | `packaging/macos/mac-test.command`, on a USB drive |

Not in scope: signing with an Apple developer account, Syphon.

For an AI agent: read `AGENTS.md` first. Work on the branch `macos`. Fixes go
in macOS-only code (`cfg(target_os = "macos")`) where possible; shared code
has to pass on Linux and Windows too. Don't commit or push until the human
says so. This file is public: no user names or home folders in the results.

## 1. Build on GitHub

```sh
git push origin macos
gh run watch "$(gh run list --workflow macos-dmg.yml -L 1 --json databaseId -q '.[0].databaseId')"
```

The run's page shows a summary per chip: did the app start, which GPU, the app
check and the tests. Those steps don't fail the run, so read the summary: a
green run only means that the `.dmg` files were built.

**The `.dmg` files stay private.** The repository is public and so are the
files of its runs, so the run encrypts each `.dmg` before uploading it
(`packaging/macos/private-dmg.sh`). Only the secret key opens them. It's on the
development machine, in `~/.config/lavmfx-dev/macos-dmg.key`. Don't put a `.dmg`
in a release or an artifact until the human says that macOS is public. The logs,
window pictures and test results of a run are readable by everyone.

## 2. Fill the USB drive

Format it as exFAT: Macs, Windows and Linux can all write to it. Then, with
the drive's folder instead of `<usb>`:

```sh
packaging/macos/private-dmg.sh fetch      # downloads and decrypts into dist/macos/
cp dist/macos/*.dmg packaging/macos/mac-test.command <usb>/
```

A few of your own clips and a composition on the drive help too.

## 3. On each Mac

It should be on macOS 11 or newer. Nothing gets installed.

1. Open the drive in Finder and double-click `mac-test.command`. macOS may ask
   whether Terminal may use the drive: allow it.
2. The app starts and closes once by itself. Then it opens for you: go through
   the list below, and quit it with Cmd+Q.
3. Type what worked and what didn't into the Terminal window. The logs and
   your notes are saved in `results/` on the drive.
4. Once per Mac, also try it like a normal user: open the `.dmg`, drag LAVMFX
   to Applications, start it from there. Delete it afterwards. (Settings of
   this start stay in `~/Library/Application Support/lavmfx`: delete that too.)

If macOS refuses to open something ("can't be verified"), use System Settings
› Privacy & Security › Open Anyway. Files copied from Linux by USB normally
don't get this; downloaded or AirDropped ones do.

**Try, most important first:**

1. **Clips:** drag a video from Finder onto a grid cell. Does it land in the
   cell under the pointer? (macOS doesn't tell the app where the drop was, so
   it may be off.) Play it; drag its timeline.
2. **Output:** fullscreen, and on a second display if there is one. Does it
   keep running smoothly while another app is in front?
3. **Look and mouse:** sharp text; two-finger scrolling on sliders and lists.
4. **Shortcuts** use Cmd: Cmd+S, Cmd+Z, Cmd+Shift+Z, Cmd+O, Cmd+comma.
5. **Files:** save, quit, open again.
6. **Sound:** a clip with sound; the microphone as audio input; the camera as
   a clip. macOS asks for permission: allow it.
7. **Recording:** 10 s as H.264, played in QuickTime.
8. **Load:** two or three layers with effects for some minutes: note the fps.

**Known gaps, no need to report:** no recording to HAP (the FFmpeg made by
`build-macos.sh` lacks snappy, so the test `every_preset_records` fails), no Syphon, no FFGL plugins, no CPU / RAM
meters, no in-app update.

## 4. Afterwards

Copy `results/` from the drive to the development machine and fill in the
table. The logs can hold names of folders: keep them out of the repo. When
CI is green on `macos`, merge it into `modular` and delete this file and its
link in `AGENTS.md`.

## Building on your own Mac (optional)

Have about 10 GB free. Everything that's missing is fetched, except Apple's
Command Line Tools: `git` offers to install those the first time.

```sh
git clone -b macos https://github.com/p0sthuman/lavmfx.git
cd lavmfx && caffeinate -i packaging/build-macos.sh
```

It makes the `.dmg` for that Mac's own chip in `dist/`. `--tests` runs the
tests instead, and needs about 5 GB more.

## Results

| Mac, chip, macOS | Started | What didn't work |
|---|---|---|
| GitHub, arm64, macOS 15 | | |
| GitHub, Intel, macOS 15 | | |
