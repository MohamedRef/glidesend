#!/usr/bin/env bash
set -euo pipefail

# Signs a release's files with the GlideSend release key (OpenPGP, Ed25519):
#
#   scripts/sign-release.sh DIR
#
# DIR holds every file the release publishes. The script writes there:
# - SHA256SUMS: the SHA-256 of every file, as `sha256sum` writes it;
# - SHA256SUMS.asc: its signature;
# - <file>.asc: a signature beside each Linux package (.deb, .rpm, .AppImage, .tar.gz);
# - glidesend-release-key.asc: the public key, as in the repository (docs/glidesend-release-key.asc).
#
# The key lives in its own keyring. ~/.glidesend/gpg-release.env names it (GLIDESEND_GPG_HOME,
# GLIDESEND_GPG_KEY) with its passphrase (GLIDESEND_GPG_PASS); the passphrase reaches gpg
# through a file descriptor, never the command line. Every signature is checked against the
# repository's public key before the script ends.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DIR="${1:?usage: scripts/sign-release.sh DIR}"
[[ -d "$DIR" ]] || { echo "ERROR: $DIR is not a folder" >&2; exit 1; }
PUBLIC_KEY="$ROOT_DIR/docs/glidesend-release-key.asc"

ENV_FILE="${GLIDESEND_GPG_ENV:-$HOME/.glidesend/gpg-release.env}"
if [[ -z "${GLIDESEND_GPG_PASS:-}" && -f "$ENV_FILE" ]]; then
  set -a
  # shellcheck source=/dev/null
  . "$ENV_FILE"
  set +a
fi
: "${GLIDESEND_GPG_HOME:?set GLIDESEND_GPG_HOME (or write $ENV_FILE)}"
: "${GLIDESEND_GPG_KEY:?set GLIDESEND_GPG_KEY to the signing key's fingerprint}"
: "${GLIDESEND_GPG_PASS:?set GLIDESEND_GPG_PASS to the signing key's passphrase}"

sign() { # FILE: writes FILE.asc
  GNUPGHOME="$GLIDESEND_GPG_HOME" gpg --batch --yes --quiet --pinentry-mode loopback \
    --passphrase-fd 3 --local-user "$GLIDESEND_GPG_KEY" --armor --detach-sign \
    --output "$1.asc" "$1" 3< <(printf '%s' "$GLIDESEND_GPG_PASS")
}

sha256() {
  if command -v sha256sum > /dev/null; then sha256sum "$@"; else shasum -a 256 "$@"; fi
}

cd "$DIR"
rm -f SHA256SUMS SHA256SUMS.asc glidesend-release-key.asc ./*.asc
cp "$PUBLIC_KEY" glidesend-release-key.asc

# Every file but the signatures and the checksum files themselves, in name order.
files=()
while IFS= read -r name; do files+=("$name"); done < <(
  find . -maxdepth 1 -type f ! -name '*.asc' ! -name '*.sha256' ! -name 'SHA256SUMS*' \
    -exec basename {} \; | LC_ALL=C sort
)
(( ${#files[@]} )) || { echo "ERROR: $DIR has no files to sign" >&2; exit 1; }
sha256 "${files[@]}" > SHA256SUMS
sign SHA256SUMS

signed=(SHA256SUMS)
for name in "${files[@]}"; do
  case "$name" in
    *-linux-*.deb | *-linux-*.rpm | *-linux-*.AppImage | *-linux-*.tar.gz)
      sign "$name"
      signed+=("$name") ;;
  esac
done

# Checked as a user would: against the repository's public key alone, in a keyring of its own.
check_home="$(mktemp -d)"
trap 'GNUPGHOME="$check_home" gpgconf --kill gpg-agent 2>/dev/null || true; rm -rf "$check_home"' EXIT
GNUPGHOME="$check_home" gpg --batch --quiet --import "$PUBLIC_KEY" 2> /dev/null
for name in "${signed[@]}"; do
  GNUPGHOME="$check_home" gpg --batch --quiet --verify "$name.asc" "$name" 2> /dev/null \
    || { echo "ERROR: the signature of $name does not check out" >&2; exit 1; }
done
GNUPGHOME="$GLIDESEND_GPG_HOME" gpgconf --kill gpg-agent 2> /dev/null || true

echo "Signed in $DIR: SHA256SUMS (${#files[@]} files) and $(( ${#signed[@]} - 1 )) Linux packages."
