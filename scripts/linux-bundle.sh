#!/usr/bin/env bash
# Build native Linux packages and derive the portable tarball from the Debian package.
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
