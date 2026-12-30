#!/usr/bin/env bash
# Build native Linux packages and derive the portable tarball from the Debian package.
# They run on systems with the build machine's glibc or a newer one, so releases are built on
# Ubuntu 22.04 (glibc 2.35), see docs/LINUX.md.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"
case "$(uname -s):$(uname -m)" in
  Linux:x86_64) arch=x86_64; deb_arch=amd64; machine='Advanced Micro Devices X86-64' ;;
  Linux:aarch64) arch=aarch64; deb_arch=arm64; machine='AArch64' ;;
  *) printf '%s\n' 'Build on x86-64 or ARM64 Linux.' >&2; exit 1 ;;
esac
version="$(sed -n '/^\[workspace.package\]/,/^\[/ s/^version = "\(.*\)"$/\1/p' Cargo.toml)"
base="glidesend-$version-linux-$arch"
dist="$ROOT_DIR/dist/linux"
mkdir -p "$dist"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/bundles"
(cd crates/glidesend-app && dx bundle --platform linux --release --locked \
  --package-types deb --package-types appimage --out-dir "$stage/bundles")
shopt -s nullglob
debs=("$stage/bundles/"*.deb)
images=("$stage/bundles/"*.AppImage)
[[ ${#debs[@]} == 1 && ${#images[@]} == 1 ]]
[[ "$(dpkg-deb -f "${debs[0]}" Architecture)" == "$deb_arch" ]]

dpkg-deb -x "${debs[0]}" "$stage/deb"
executables=("$stage/deb/usr/bin/"*)
desktops=("$stage/deb/usr/share/applications/"*.desktop)
[[ ${#executables[@]} == 1 && -x "${executables[0]}" && ${#desktops[@]} == 1 ]]
readelf -h "${executables[0]}" | grep -F "$machine"
dependencies="$(ldd "${executables[0]}")"
if grep -q 'not found' <<< "$dependencies"; then
  printf '%s\n' "$dependencies" >&2
  exit 1
fi

# The AppImage from dx holds WebKitGTK without the programs it starts, and that library looks for
# them in /usr/lib of the system: the app aborted where they are missing and showed an empty window
# where they are of another version. They go into the image, and the library looks for them below
# the working folder, which GlideSend sets to the image's usr folder (crates/glidesend-app/src/appdir.rs).
finish_appimage() {
  local image="$1" triplet helpers app="$stage/squashfs-root" file lib added offset compression
  chmod +x "$image"
  (cd "$stage" && "$image" --appimage-extract > /dev/null)
  local libs="$app/usr/lib"
  triplet="$(pkg-config --variable=libdir webkit2gtk-4.1)"
  triplet="${triplet##*/}"
  helpers="lib/$triplet/webkit2gtk-4.1"

  mkdir -p "$app/usr/$helpers/injected-bundle"
  for file in WebKitWebProcess WebKitNetworkProcess injected-bundle/libwebkit2gtkinjectedbundle.so; do
    install -m 755 "/usr/$helpers/$file" "$app/usr/$helpers/$file"
  done
  # Not every version of WebKitGTK has a GPU process.
  if [[ -e "/usr/$helpers/WebKitGPUProcess" ]]; then
    install -m 755 "/usr/$helpers/WebKitGPUProcess" "$app/usr/$helpers/"
  fi
  for file in "$app/usr/$helpers/"WebKit*Process; do
    patchelf --set-rpath '$ORIGIN/../..' "$file"
  done
  patchelf --set-rpath '$ORIGIN/../../..' "$app/usr/$helpers/injected-bundle/libwebkit2gtkinjectedbundle.so"

  # From here on the system's own library is used: Mesa, which is always the system's, needs a
  # libwayland-client at least as new as itself and otherwise gets no display under Wayland.
  rm -f "$libs"/libwayland-client.so.0*

  # The libraries the programs need and the image lacks. Those the app also takes from the system
  # were left out by linuxdeploy on purpose (its exclude list: glibc, the graphics driver, ...).
  from_system() { ldd "$@" | awk '$2 == "=>" && $3 ~ /^\// {print $1, $3}' | grep -vF "$app/" | sort -u; }
  from_system "$app/usr/bin/glidesend-app" > "$stage/left-out"
  added=1
  while [[ "$added" == 1 ]]; do
    added=0
    while read -r lib file; do
      # Already there, though a library of the system's own (freetype) also asks for it.
      [[ ! -e "$libs/$lib" ]] || continue
      install -m 644 "$(realpath "$file")" "$libs/$lib"
      patchelf --set-rpath '$ORIGIN' "$libs/$lib"
      added=1
    done < <(from_system "$app/usr/$helpers/"WebKit*Process \
      "$app/usr/$helpers/injected-bundle/libwebkit2gtkinjectedbundle.so" | grep -vxFf "$stage/left-out")
  done

  python3 - "$libs" "/usr/$helpers" "././/$helpers" <<'PY'
import pathlib, sys
folder, old, new = pathlib.Path(sys.argv[1]), sys.argv[2].encode(), sys.argv[3].encode()
assert len(old) == len(new)
replaced = {}
for file in folder.glob("*.so*"):
    data = file.read_bytes()
    if old in data:
        replaced[file.name] = data.count(old)
        file.write_bytes(data.replace(old, new))
print("Paths to the web programs replaced:", replaced)
if not any(name.startswith("libwebkit2gtk-4.1") for name in replaced):
    sys.exit(f"{old.decode()} is not in the image's libwebkit2gtk: it would look for its programs elsewhere")
PY

  # The same runtime in front, and the same compression, which that runtime is known to read.
  offset="$("$image" --appimage-offset)"
  compression="$(unsquashfs -s -o "$offset" "$image" | awk '$1 == "Compression" {print $2}')"
  [[ -n "$compression" ]]
  head -c "$offset" "$image" > "$stage/runtime"
  mksquashfs "$app" "$stage/files.squashfs" -root-owned -noappend -no-progress -comp "$compression" > /dev/null
  cat "$stage/runtime" "$stage/files.squashfs" > "$image"
}
finish_appimage "${images[0]}"

mkdir -p "$stage/$base"
cp -a "$stage/deb/usr/." "$stage/$base/"
install -Dm644 LICENSE-MIT "$stage/$base/share/doc/glidesend/LICENSE-MIT"
install -Dm644 LICENSE-APACHE "$stage/$base/share/doc/glidesend/LICENSE-APACHE"
install -Dm644 THIRD_PARTY_NOTICES.md "$stage/$base/share/doc/glidesend/THIRD_PARTY_NOTICES.md"
tar -czf "$stage/$base.tar.gz" -C "$stage" "$base"

mkdir -p "$stage/rpm"
rpmbuild --define "_topdir $stage/rpm" --define "glidesend_version $version" \
  --define "glidesend_files $stage/$base" -bb packaging/linux/glidesend.spec
rpms=("$stage/rpm/RPMS/$arch/"*.rpm)
[[ ${#rpms[@]} == 1 && "$(rpm -qp --qf '%{ARCH}' "${rpms[0]}")" == "$arch" ]]

install -m 644 "${debs[0]}" "$dist/$base.deb"
install -m 644 "${rpms[0]}" "$dist/$base.rpm"
install -m 755 "${images[0]}" "$dist/$base.AppImage"
install -m 644 "$stage/$base.tar.gz" "$dist/$base.tar.gz"
(cd "$dist" && sha256sum "$base.deb" "$base.rpm" "$base.AppImage" "$base.tar.gz" > "$base.sha256")
printf 'Linux packages written to %s\n' "$dist"
