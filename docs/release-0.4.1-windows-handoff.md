# Release 0.4.1: Windows installer handoff

The 0.4.1 release is prepared but not published: branch `release/0.4.1`
(pushed by the maintainer) has the commit `dd01de8` "Release 0.4.1" and this
handoff on top, no code changes. `dd01de8` is merged into `main` and tagged
`v0.4.1` (pushed by the maintainer with the branch). 0.4.0 was never published:
0.4.1 carries its changes. The Linux packages and the
cross-built Windows `.zip` are already built on the Linux machine. Only the
Windows installer (`-setup.exe`) is missing: it needs Inno Setup and the MSVC
build, which only run on Windows.

Signing and publishing happen afterwards on Linux, by the maintainer. **Don't
sign, don't create a GitHub release, don't push, and don't commit** from the
Windows session.

## Do on Windows, before publishing

This file comes after the release commit: after step 1 it is gone from the
checkout, so keep reading the copy at `D:\release-0.4.1-windows-handoff.md`.

Run in Git Bash, in the Windows checkout. The toolchain is the one that built
0.3.6 and ran the Windows test (Visual Studio Build Tools, LLVM, Inno Setup 6, Python 3,
`~/.local/opt/lavmfx-build/ffmpeg-win/`); `packaging/README.md` › "Building on
Windows" lists it if something is missing.

1. Get the tag and build exactly it (a detached checkout is fine):

   ```sh
   git fetch --all --tags
   git status --short             # must be empty; if not, stop and ask
   git switch --detach v0.4.1     # = dd01de8
   git log --oneline -1           # dd01de8 Release 0.4.1
   grep -m1 '^version' app/Cargo.toml   # version = "0.4.1"
   ```

2. Move older packages in `dist/` aside, so nothing gets mixed up:

   ```sh
   mkdir -p dist/old && mv dist/lavmfx-0.3.* dist/lavmfx-0.4.0-* dist/old/ 2>/dev/null || true
   ```

3. Build:

   ```sh
   bash packaging/build-windows-native.sh
   ```

   It ends by printing `dist/lavmfx-0.4.1-windows-x86_64.zip` and
   `dist/lavmfx-0.4.1-windows-x86_64-setup.exe`. Its own checks (DLL imports,
   no build-machine paths) must pass; a failure stops the script.

4. Check that the program really is 0.4.1 (the build stamp):

   ```sh
   python -c "import sys; d=open(sys.argv[1],'rb').read(); print(b'LAVMFX 0.4.1 (' in d)" \
       dist/lavmfx-0.4.1-windows-x86_64/lavmfx.exe        # True
   ```

5. Copy both packages to the root of drive `D:` (the Linux machine reads it
   as `/mnt/local`), as before:

   ```sh
   cp dist/lavmfx-0.4.1-windows-x86_64-setup.exe dist/lavmfx-0.4.1-windows-x86_64.zip /d/
   ls -l /d/lavmfx-0.4.1-*
   ```

6. Write the results under "Results" below in the copy on `D:`
   (`D:\release-0.4.1-windows-handoff.md`): the two file names and sizes,
   the `sha256sum` of each, and any warning or failure, with its output.

Do **not** run the setup `.exe`: the maintainer tests the in-app update from
0.3.6 to 0.4.1 on Windows, which needs 0.3.6 still installed.

## Then on Linux

The Windows `.zip` from step 5 replaces the cross-built one (it is the same
MSVC build as the installer), so the checksums match what is uploaded:

`main` and the tag `v0.4.1` (on `dd01de8`, the commit all packages were built
from) are already in place.

```sh
cp /mnt/local/lavmfx-0.4.1-windows-x86_64-setup.exe /mnt/local/lavmfx-0.4.1-windows-x86_64.zip dist/
tools/sign-release.sh 0.4.1
cd dist && gh release create v0.4.1 --prerelease --title "LAVMFX 0.4.1" \
  --notes-file release-notes-0.4.1.md \
  lavmfx-0.4.1-linux-x86_64-arch.tar.gz lavmfx-0.4.1-linux-x86_64.AppImage \
  lavmfx-0.4.1-linux-x86_64.tar.gz lavmfx-0.4.1-windows-x86_64-setup.exe \
  lavmfx-0.4.1-windows-x86_64.zip SHA256SUMS-0.4.1.txt SHA256SUMS-0.4.1.txt.minisig
```

Delete this file and its link in `AGENTS.md` once the release is published.

## Results

(Windows session: fill in here.)
