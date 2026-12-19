#!/usr/bin/env bash
# Signs a release's checksum list so the in-app updater accepts it.
#
#   tools/sign-release.sh 0.3.3 [path/to/minisign.key]
#
# Writes dist/SHA256SUMS-<v>.txt (every package of that version in dist/) and
# dist/SHA256SUMS-<v>.txt.minisig. Upload both with the packages.
# The secret key never goes into the repo or CI; the matching public key is
# app/crates/update/update-key.pub (see packaging/README.md, "Update signing").
set -euo pipefail
v=${1:?usage: tools/sign-release.sh <version> [secret-key]}
key=${2:-${LAVMFX_UPDATE_KEY:-$HOME/.minisign/lavmfx.key}}
cd "$(dirname "${BASH_SOURCE[0]}")/../dist"
command -v minisign >/dev/null || { echo "minisign not found (https://jedisct1.github.io/minisign/)" >&2; exit 1; }
[ -f "$key" ] || { echo "secret key not found: $key" >&2; exit 1; }
shopt -s nullglob
files=(lavmfx-"$v"-*.tar.gz lavmfx-"$v"-*.AppImage lavmfx-"$v"-*.zip lavmfx-"$v"-*-setup.exe)
[ ${#files[@]} -gt 0 ] || { echo "no packages for $v in dist/" >&2; exit 1; }
sha256sum "${files[@]}" > "SHA256SUMS-$v.txt"
minisign -S -s "$key" -m "SHA256SUMS-$v.txt" -x "SHA256SUMS-$v.txt.minisig"
echo "signed ${#files[@]} files:"; cat "SHA256SUMS-$v.txt"
