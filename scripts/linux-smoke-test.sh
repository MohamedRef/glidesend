#!/usr/bin/env bash
# Verify package contents, open each bundled app on a virtual X11 display and check that its page
# drew. The AppImage is opened without the system's WebKitGTK programs, which it must not need: their
# folder is moved aside for that moment (as root or through sudo) and always put back.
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
# The web programs of the system's WebKitGTK, and where they wait while the AppImage is open.
webkit="$(pkg-config --variable=libdir webkit2gtk-4.1)/webkit2gtk-4.1"
aside="$webkit.glidesend-smoke-test"
as_root() { if [[ "$(id -u)" == 0 ]]; then "$@"; else sudo "$@"; fi; }
show_webkit() { if [[ -d "$aside" ]]; then as_root mv -T "$aside" "$webkit"; fi; }
# Also what a killed run left aside.
show_webkit
trap 'show_webkit; clean_stage' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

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
  local log="$stage/config-$label/glidesend/diagnostic-log.txt"
  env XDG_CONFIG_HOME="$stage/config-$label" XDG_DATA_HOME="$stage/data-$label" LOG="$log" \
    SHOT="${GLIDESEND_SHOTS:-$stage}/$label.png" \
    APPIMAGE_EXTRACT_AND_RUN=1 GDK_BACKEND=x11 xvfb-run -a -s "-screen 0 1280x900x24" \
    dbus-run-session -- bash -euc '
      "$@" &
      app_pid=$!
      trap "kill $app_pid 2>/dev/null || true; wait $app_pid 2>/dev/null || true" EXIT
      # GlideSend starts its work, and notes in its log whether it is in front, only once its page
      # runs. Then the page itself: an empty one has one or two colors.
      # A window that goes away while it is looked at (BadWindow) ends that look: look again.
      window="" started=0 colors=0
      for _ in $(seq 1 120); do
        kill -0 "$app_pid" 2>/dev/null || { echo "GlideSend ended by itself" >&2; exit 1; }
        window="$(xdotool search --onlyvisible --name "^GlideSend$" 2>/dev/null | head -n 1)" || true
        grep -qE "app (on|off) screen" "$LOG" 2>/dev/null && started=1
        if [ -n "$window" ] && [ "$started" = 1 ] && import -window "$window" "$SHOT" 2>/dev/null; then
          colors="$(convert "$SHOT" -gravity south -crop 100%x85%+0+0 +repage -format %k info:)"
          [ "$colors" -lt 50 ] || break
        fi
        sleep 0.5
      done
      [ -n "$window" ] || { echo "No GlideSend window appeared" >&2; exit 1; }
      [ "$started" = 1 ] || { echo "The page in the window never started" >&2; exit 1; }
      [ "$colors" -ge 50 ] || { echo "The window stayed empty ($colors colors)" >&2; exit 1; }
      echo "The page drew ($colors colors)"
    ' bash "$@"
}
check_window deb "$stage/deb/usr/bin/"*
check_window rpm "$stage/rpm/usr/bin/"*
check_window tar "$stage/$(basename "$base")/bin/"*
as_root mv -T "$webkit" "$aside"
check_window appimage "$image"
show_webkit
