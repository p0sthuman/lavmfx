# Release 0.3.5: Windows installer handoff

The 0.3.5 release is committed, tagged and pushed (`main`, `release/0.3.5`,
tag `v0.3.5` at commit `0bf0252`, "Release 0.3.5"; `main` has one merge
commit and this handoff on top, no code changes). The Linux packages and the
cross-built Windows `.zip` are already built on the Linux machine. Only the
Windows installer (`-setup.exe`) is missing: it needs Inno Setup and the MSVC
build, which only run on Windows.

Signing and publishing happen afterwards on Linux, by the maintainer. **Don't
sign, don't create a GitHub release, don't push, and don't commit** from the
Windows session.

## Do on Windows, before publishing

This file is on `main`, not in the `v0.3.5` tag: after step 1 it is gone from
the checkout, so keep reading the copy at `D:\release-0.3.5-windows-handoff.md`.

Run in Git Bash, in the Windows checkout. The toolchain is the one that built
0.3.4 (Visual Studio Build Tools, LLVM, Inno Setup 6, Python 3,
`~/.local/opt/lavmfx-build/ffmpeg-win/`); `packaging/README.md` › "Building on
Windows" lists it if something is missing.

1. Get the tag and build exactly it (a detached checkout is fine):

   ```sh
   git fetch --all --tags
   git status --short             # must be empty; if not, stop and ask
   git switch --detach v0.3.5
   git log --oneline -1           # 0bf0252 Release 0.3.5
   grep -m1 '^version' app/Cargo.toml   # version = "0.3.5"
   ```

2. Move older packages in `dist/` aside, so nothing gets mixed up:

   ```sh
   mkdir -p dist/old && mv dist/lavmfx-0.3.[0-4]* dist/old/ 2>/dev/null || true
   ```

3. Build:

   ```sh
   bash packaging/build-windows-native.sh
   ```

   It ends by printing `dist/lavmfx-0.3.5-windows-x86_64.zip` and
   `dist/lavmfx-0.3.5-windows-x86_64-setup.exe`. Its own checks (DLL imports,
   no build-machine paths) must pass; a failure stops the script.

4. Check that the program really is 0.3.5 (the build stamp):

   ```sh
   python -c "import sys; d=open(sys.argv[1],'rb').read(); print(b'LAVMFX 0.3.5 (' in d)" \
       dist/lavmfx-0.3.5-windows-x86_64/lavmfx.exe        # True
   ```

5. Copy both packages to the root of drive `D:` (the Linux machine reads it
   as `/mnt/local`), as with 0.3.3:

   ```sh
   cp dist/lavmfx-0.3.5-windows-x86_64-setup.exe dist/lavmfx-0.3.5-windows-x86_64.zip /d/
   ls -l /d/lavmfx-0.3.5-*
   ```

6. Write the results under "Results" below in the copy on `D:`
   (`D:\release-0.3.5-windows-handoff.md`): the two file names and sizes,
   the `sha256sum` of each, and any warning or failure, with its output.

Optional, only if the maintainer asks: run the setup `.exe` to install over
0.3.4, start the app, and check that About LAVMFX… says 0.3.5. (0.3.3 and 0.3.4
cannot update themselves from the app; that is what 0.3.5 fixes.)

## Then on Linux

The Windows `.zip` from step 5 replaces the cross-built one (it is the same
MSVC build as the installer), so the checksums match what is uploaded:

```sh
cp /mnt/local/lavmfx-0.3.5-windows-x86_64-setup.exe /mnt/local/lavmfx-0.3.5-windows-x86_64.zip dist/
tools/sign-release.sh 0.3.5
cd dist && gh release create v0.3.5 --prerelease --title "LAVMFX 0.3.5" \
  --notes-file release-notes-0.3.5.md \
  lavmfx-0.3.5-linux-x86_64-arch.tar.gz lavmfx-0.3.5-linux-x86_64.AppImage \
  lavmfx-0.3.5-linux-x86_64.tar.gz lavmfx-0.3.5-windows-x86_64-setup.exe \
  lavmfx-0.3.5-windows-x86_64.zip SHA256SUMS-0.3.5.txt SHA256SUMS-0.3.5.txt.minisig
```

Delete this file and its link in `AGENTS.md` once the release is published.

## Results

(Windows session: fill in here.)
