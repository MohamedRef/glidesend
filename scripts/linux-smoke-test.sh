#!/usr/bin/env bash
# Verify package contents and open each bundled app on a virtual X11 display.
set -euo pipefail

image="${1:?Usage: linux-smoke-test.sh path/to/glidesend-version-linux-arch.AppImage}"
base="${image%.AppImage}"
stage="$(mktemp -d)"
# The app's WebKit helpers can still be writing their caches into the stage for a moment after
# the app itself is gone ("Directory not empty"): try again before giving up.
clean_stage() {
  for _ in 1 2 3 4 5; do
    rm -rf "$stage" 2>/dev/null && return 0
    sleep 1
  done
  rm -rf "$stage"
}
trap clean_stage EXIT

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
      # A window that goes away while xdotool looks at it (BadWindow) ends that search: look again.
      found=0
      for _ in $(seq 1 60); do
        if xdotool search --onlyvisible --name "^GlideSend$" > /dev/null 2>&1; then
          found=1
          break
        fi
        sleep 0.5
      done
      [ "$found" = 1 ] || { echo "No GlideSend window appeared" >&2; exit 1; }
      kill -0 "$app_pid"
    ' bash "$@"
}
check_window deb "$stage/deb/usr/bin/"*
check_window rpm "$stage/rpm/usr/bin/"*
check_window tar "$stage/$(basename "$base")/bin/"*
check_window appimage "$image"
