# Release 0.5.3: Windows installer handoff

The 0.5.3 release is prepared but not published: branch `release/0.5.3`
(pushed by the maintainer) has the commit `95098b5` "Release 0.5.3" and this
handoff on top, no code changes. `95098b5` is merged into `main` and tagged
`v0.5.3` (pushed by the maintainer with the branch). The Linux packages and
the cross-built Windows `.zip` are already built on the Linux machine. Only
the Windows installer (`-setup.exe`) is missing: it needs Inno Setup and the
MSVC build, which only run on Windows.

0.5.1 and 0.5.2 were built but not published; 0.5.3 replaces them.
The toolchain is the one that built 0.5.2, with the same FFmpeg (BtbN's
2026-10-31 build, already in place on Windows). The build script hasn't
changed.

Signing and publishing happen afterwards on Linux, by the maintainer. **Don't
sign, don't create a GitHub release, don't push, and don't commit** from the
Windows session.

## Do on Windows, before publishing

This file comes after the release commit: after step 1 it is gone from the
checkout, so keep reading the copy at `D:\release-0.5.3-windows-handoff.md`.

Run in Git Bash, in the Windows checkout. The toolchain is the one that built
0.5.1 (Visual Studio Build Tools, LLVM, Inno Setup 6, Python 3,
`~/.local/opt/lavmfx-build/ffmpeg-win/`); `packaging/README.md` › "Building on
Windows" lists it if something is missing.

1. Get the tag and build exactly it (a detached checkout is fine):

   ```sh
   git fetch --all --tags
   git status --short             # must be empty; if not, stop and ask
   git switch --detach v0.5.3     # = 95098b5
   git log --oneline -1           # 95098b5 Release 0.5.3
   grep -m1 '^version' app/Cargo.toml   # version = "0.5.3"
   ```

2. Move older packages in `dist/` aside, and check that the FFmpeg from the
   0.5.1 build is in place:

   ```sh
   mkdir -p dist/old && mv dist/lavmfx-0.5.0-* dist/lavmfx-0.5.1-* dist/lavmfx-0.5.2-* dist/old/ 2>/dev/null || true
   ls ~/.local/opt/lavmfx-build/ffmpeg-win/bin     # avcodec-63.dll and others
   grep -aom1 'FFmpeg version n9[-.0-9a-g]*' ~/.local/opt/lavmfx-build/ffmpeg-win/bin/avutil-*.dll   # …n9.0.2-39-g7adfbe40dc-20261031
   ```

   If it is another version, stop and write it under "Results".

3. Build:

   ```sh
   bash packaging/build-windows-native.sh
   ```

   It ends by printing `dist/lavmfx-0.5.3-windows-x86_64.zip` and
   `dist/lavmfx-0.5.3-windows-x86_64-setup.exe`. Its own checks (DLL imports,
   no build-machine paths) must pass; a failure stops the script. If the
   build-path check fails, write its whole output under "Results" and stop:
   don't change the script to make it pass.

4. Check that the program really is 0.5.3 (the build stamp):

   ```sh
   python -c "import sys; d=open(sys.argv[1],'rb').read(); print(b'LAVMFX 0.5.3 (' in d)" \
       dist/lavmfx-0.5.3-windows-x86_64/lavmfx.exe        # True
   ```

5. Copy both packages to the root of drive `D:` (the Linux machine reads it
   as `/mnt/local`), as before:

   ```sh
   cp dist/lavmfx-0.5.3-windows-x86_64-setup.exe dist/lavmfx-0.5.3-windows-x86_64.zip /d/
   ls -l /d/lavmfx-0.5.3-*
   ```

6. Write the results under "Results" below in the copy on `D:`
   (`D:\release-0.5.3-windows-handoff.md`): the two file names and sizes,
   the `sha256sum` of each, and any warning or failure, with its output.

Do **not** run the setup `.exe`: the maintainer tests the in-app update from
0.5.0 to 0.5.3 on Windows, which needs 0.5.0 still installed.

## Then on Linux

The Windows `.zip` from step 5 replaces the cross-built one (it is the same
MSVC build as the installer), so the checksums match what is uploaded.
`main` and the tag `v0.5.3` (on `95098b5`, the commit all packages were built
from) are already in place.

First check the native exes for user-folder paths (the same test as the
script's; it must print nothing):

```sh
d=$(mktemp -d) && unzip -q /mnt/local/lavmfx-0.5.3-windows-x86_64.zip -d "$d" &&
  { strings -a "$d"/*/lavmfx*.exe; strings -a -e l "$d"/*/lavmfx*.exe; } | grep -i 'users[\\/]'
```

```sh
cp /mnt/local/lavmfx-0.5.3-windows-x86_64-setup.exe /mnt/local/lavmfx-0.5.3-windows-x86_64.zip dist/
tools/sign-release.sh 0.5.3
cd dist && gh release create v0.5.3 --prerelease --title "LAVMFX 0.5.3" \
  --notes-file release-notes-0.5.3.md \
  lavmfx-0.5.3-linux-x86_64-arch.tar.gz lavmfx-0.5.3-linux-x86_64.AppImage \
  lavmfx-0.5.3-linux-x86_64.tar.gz lavmfx-0.5.3-windows-x86_64-setup.exe \
  lavmfx-0.5.3-windows-x86_64.zip SHA256SUMS-0.5.3.txt SHA256SUMS-0.5.3.txt.minisig
```

Delete this file and its link in `AGENTS.md` once the release is published.

## Results

(Windows session: fill in here.)
