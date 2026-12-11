#!/usr/bin/env bash
set -euo pipefail

# Puts GlideSend's signing keys into the GitHub repository's Actions secrets, where the release
# job (.github/workflows/release.yml) signs with them:
#
#   scripts/set-release-secrets.sh
#
# It reads the files in ~/.glidesend (the Android keystore, the Mac certificate, the GPG release
# key) and hands each value to `gh secret set` on its standard input: no value is printed or put
# on a command line. Run it again after changing a key.

REPO="${GLIDESEND_REPO:-MohamedRef/glidesend}"
KEYS="$HOME/.glidesend"

command -v gh > /dev/null || { echo "ERROR: install the GitHub CLI (gh) first" >&2; exit 1; }
gh auth status > /dev/null 2>&1 || { echo "ERROR: sign in with: gh auth login" >&2; exit 1; }

put() { # NAME: the value comes on standard input
  gh secret set "$1" --repo "$REPO" > /dev/null
  echo "  set $1"
}
value() { # FILE KEY: the value of KEY=... in FILE, with or without "export "
  sed -n "s/^\(export \)\{0,1\}$2=//p" "$1" | head -n 1 | sed -e 's/^"\(.*\)"$/\1/' -e "s/^'\(.*\)'$/\1/"
}

echo "Android (APK signing):"
android_env="$KEYS/android-release.env"
keystore="$(value "$android_env" ANDROID_KEYSTORE_PATH)"
keystore="${keystore/#\~/$HOME}"
base64 < "$keystore" | tr -d '\n' | put ANDROID_KEYSTORE_BASE64
value "$android_env" ANDROID_KEYSTORE_PASS | tr -d '\n' | put ANDROID_KEYSTORE_PASS
alias_name="$(value "$android_env" ANDROID_KEY_ALIAS)"
printf '%s' "${alias_name:-glidesend}" | put ANDROID_KEY_ALIAS

echo "Mac (app signing certificate):"
mac_env="$KEYS/macos-sign.env"
p12="$(value "$mac_env" GLIDESEND_P12)"
p12="${p12/#\~/$HOME}"
base64 < "$p12" | tr -d '\n' | put MACOS_P12_BASE64
value "$mac_env" GLIDESEND_P12_PASSWORD | tr -d '\n' | put MACOS_P12_PASS

echo "GPG (release key; it stays protected by its passphrase):"
gpg_env="$KEYS/gpg-release.env"
gpg_home="$(value "$gpg_env" GLIDESEND_GPG_HOME)"
gpg_key="$(value "$gpg_env" GLIDESEND_GPG_KEY)"
GNUPGHOME="$gpg_home" gpg --batch --quiet --pinentry-mode loopback --passphrase-fd 3 \
  --armor --export-secret-keys "$gpg_key" 3< <(value "$gpg_env" GLIDESEND_GPG_PASS | tr -d '\n') \
  | put GPG_PRIVATE_KEY
value "$gpg_env" GLIDESEND_GPG_PASS | tr -d '\n' | put GPG_PASSPHRASE
GNUPGHOME="$gpg_home" gpgconf --kill gpg-agent 2> /dev/null || true

echo "Done: the secrets of $REPO now hold every signing key."
gh secret list --repo "$REPO"
