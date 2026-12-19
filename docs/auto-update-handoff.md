# Auto-update handoff

Branch `feat/auto-update`. Linux code is built and unit-tested; the Windows path
and a real end-to-end update have not been run. Delete this file and its link
when the branch is merged.

## Before releasing (maintainer)

- [ ] Generate the signing key and commit `app/crates/update/update-key.pub`
      (packaging/README.md › Update signing). Until then Install is disabled.
- [ ] After building packages: `tools/sign-release.sh <v>`; upload
      `SHA256SUMS-<v>.txt` and `.minisig` with the packages.
- [ ] Updates can only be offered from the release *after* the one that contains
      this code, so the first test needs two published versions.

## Do on Linux

- [ ] Build an AppImage of the new version, publish a newer signed test release,
      run the old AppImage: chip appears, Install downloads, Restart later keeps
      running, Restart now starts the new version.
- [ ] Tamper with the AppImage on the release: update is refused, old file intact.
- [ ] Preferences › General › Updates: toggle off, restart: no request is made.

## Do on Windows, before merging

- [ ] `cargo clippy` / tests via `tools/check.sh` (CI also runs it).
- [ ] Build the installer (`packaging/build-windows-native.sh`) for two versions;
      install the older, then Install from the chip. Check: setup runs silently,
      settings in `%APPDATA%\lavmfx` are kept, the shortcut still works.
- [ ] "Restart now" relaunches the new version (`/RELAUNCH=1` in
      `windows-installer.iss`); "Restart later" runs the setup only when you quit.
- [ ] A zip install shows "Open release page", not Install.
