#!/usr/bin/env bash
# Keeps the test .dmg files private although the repository is public: anyone
# can download the files of a GitHub run, so the run encrypts them first.
#
#   packaging/macos/private-dmg.sh new-key      # once: makes the key pair
#   packaging/macos/private-dmg.sh lock <dmg>   # on GitHub: <dmg> -> <dmg>.enc + <dmg>.key
#   packaging/macos/private-dmg.sh unlock <dir> # <dir>/*.dmg.enc -> dist/macos/*.dmg
#   packaging/macos/private-dmg.sh fetch        # downloads the newest run and unlocks it
#
# Each .dmg gets its own random password (AES-256). The password and the
# .dmg's checksum are encrypted with dmg-key.pub (RSA). Only the secret key
# opens them; it stays on the developer's machine, never in the repository.
set -euo pipefail
umask 077
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
pub="$here/dmg-key.pub"
key="${LAVMFX_DMG_KEY:-$HOME/.config/lavmfx-dev/macos-dmg.key}"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

sha() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

unlock() {
  local enc name found=0
  mkdir -p "$root/dist/macos"
  while IFS= read -r enc; do
    found=1
    name="$(basename "$enc" .enc)"
    openssl pkeyutl -decrypt -inkey "$key" -pkeyopt rsa_padding_mode:oaep -in "${enc%.enc}.key" -out "$tmp/secret"
    sed -n 1p "$tmp/secret" > "$tmp/pass"
    openssl enc -d -aes-256-cbc -md sha256 -pbkdf2 -iter 100000 -pass "file:$tmp/pass" -in "$enc" -out "$tmp/$name"
    [ "$(sha "$tmp/$name")" = "$(sed -n 2p "$tmp/secret")" ] || { echo "$name: wrong checksum" >&2; exit 1; }
    chmod 644 "$tmp/$name"
    mv "$tmp/$name" "$root/dist/macos/$name"
    echo "dist/macos/$name"
  done < <(find "$1" -name '*.dmg.enc')
  [ "$found" = 1 ] || { echo "no .dmg.enc in $1" >&2; exit 1; }
}

case "${1:-}" in
  new-key)
    [ ! -e "$key" ] || { echo "$key exists already" >&2; exit 1; }
    mkdir -p "$(dirname "$key")"
    openssl genpkey -quiet -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out "$key"
    openssl pkey -in "$key" -pubout -out "$pub"
    chmod 644 "$pub"
    echo "secret: $key"
    echo "public: $pub (commit this one)" ;;
  lock)
    openssl rand -hex 32 > "$tmp/pass"
    { cat "$tmp/pass"; sha "$2"; } > "$tmp/secret"
    openssl enc -aes-256-cbc -md sha256 -pbkdf2 -iter 100000 -salt -pass "file:$tmp/pass" -in "$2" -out "$2.enc"
    openssl pkeyutl -encrypt -pubin -inkey "$pub" -pkeyopt rsa_padding_mode:oaep -in "$tmp/secret" -out "$2.key" ;;
  unlock) unlock "$2" ;;
  fetch)
    run="$(gh run list --workflow macos-dmg.yml -L 1 --json databaseId -q '.[0].databaseId')"
    gh run download "$run" -p 'lavmfx-macos-*' -D "$tmp/run"
    unlock "$tmp/run" ;;
  *) sed -n '2,13p' "$0"; exit 2 ;;
esac
