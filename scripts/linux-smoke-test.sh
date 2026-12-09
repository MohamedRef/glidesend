#!/usr/bin/env bash
# Verify package contents and open each bundled app on a virtual X11 display.
set -euo pipefail

image="${1:?Usage: linux-smoke-test.sh path/to/glidesend-version-linux-arch.AppImage}"
base="${image%.AppImage}"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

(cd "$(dirname "$base")" && sha256sum --check "$(basename "$base").sha256")
dpkg-deb -x "$base.deb" "$stage/deb"
mkdir "$stage/rpm"
rpm_path="$(realpath "$base.rpm")"
(cd "$stage/rpm" && rpm2cpio "$rpm_path" | cpio -idm --quiet)
tar -xzf "$base.tar.gz" -C "$stage"

check_window() {
  local label="$1"
  shift
  echo "Opening $label"
  env XDG_CONFIG_HOME="$stage/config-$label" XDG_DATA_HOME="$stage/data-$label" \
    APPIMAGE_EXTRACT_AND_RUN=1 GDK_BACKEND=x11 xvfb-run -a dbus-run-session -- bash -euc '
      "$@" &
      app_pid=$!
      trap "kill $app_pid 2>/dev/null || true; wait $app_pid 2>/dev/null || true" EXIT
      timeout 30s xdotool search --sync --onlyvisible --name "^GlideSend$"
      kill -0 "$app_pid"
    ' bash "$@"
}
check_window deb "$stage/deb/usr/bin/"*
check_window rpm "$stage/rpm/usr/bin/"*
check_window tar "$stage/$(basename "$base")/bin/"*
check_window appimage "$image"
