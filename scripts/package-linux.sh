#!/usr/bin/env bash
# Builds the Linux release of noxx into dist/:
#   noxx_<version>_amd64.AppImage      self-contained, replaces itself on update ($APPIMAGE)
#   noxx_<version>_amd64.AppImage.sig  updater signature, when TAURI_SIGNING_PRIVATE_KEY is set
#   noxx_<version>_amd64.deb           same package name and paths as the Tauri .deb, so it upgrades it
# Usage (from the repo root, on Ubuntu 22.04 or older for a low glibc floor):
#   scripts/package-linux.sh [--no-build]
# Needs: cargo, jq, curl, dpkg-dev; npx for signing. linuxdeploy is downloaded unless
# $LINUXDEPLOY points at it.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

meta="$(cargo metadata --no-deps --format-version 1)"
ver="$(jq -r '.packages[] | select(.name == "noxx") | .version' <<<"$meta")"
target_dir="${CARGO_TARGET_DIR:-$(jq -r .target_directory <<<"$meta")}"

if [ "${1:-}" != "--no-build" ]; then
  cargo build --release --locked --bin noxx
fi
bin="$target_dir/release/noxx"
[ -x "$bin" ] || { echo "$bin not found" >&2; exit 1; }

dist="$root/dist"
work="$target_dir/linux-pkg"
rm -rf "$work"
mkdir -p "$dist" "$work"

# ------------------------------------------------------------------ .deb
deb="$work/deb"
install -Dm755 "$bin" "$deb/usr/bin/noxx"
install -Dm644 scripts/linux/noxx.desktop "$deb/usr/share/applications/noxx.desktop"
install -Dm644 assets/brand/noxx-512.png "$deb/usr/share/icons/hicolor/512x512/apps/noxx.png"
install -Dm644 assets/brand/noxx-128.png "$deb/usr/share/icons/hicolor/128x128/apps/noxx.png"
install -Dm644 LICENSE "$deb/usr/share/doc/noxx/copyright"

# Libraries the binary links (alsa, fontconfig, freetype, xcb, xkbcommon, glibc...) as found by
# dpkg-shlibdeps, plus the ones GPUI opens at run time: the Vulkan loader (wgpu) and libwayland.
mkdir -p "$work/shlibs/debian"
printf 'Source: noxx\n\nPackage: noxx\nArchitecture: amd64\n' >"$work/shlibs/debian/control"
linked="$(cd "$work/shlibs" && dpkg-shlibdeps -O "$deb/usr/bin/noxx" | sed -n 's/^shlibs:Depends=//p')"
[ -n "$linked" ] || { echo "dpkg-shlibdeps found no dependencies" >&2; exit 1; }
depends="$linked, libvulkan1, libwayland-client0, libwayland-cursor0"

mkdir -p "$deb/DEBIAN"
cat >"$deb/DEBIAN/control" <<EOF
Package: noxx
Version: $ver
Architecture: amd64
Maintainer: noxx
Installed-Size: $(du -sk --exclude=DEBIAN "$deb" | cut -f1)
Depends: $depends
Section: sound
Priority: optional
Homepage: https://github.com/T4lk/noxx
Description: Fast music player for SoundCloud, YouTube and YouTube Music
 noxx plays SoundCloud, YouTube and YouTube Music with a native GPU-drawn interface.
EOF
echo "--- control"; cat "$deb/DEBIAN/control"
# xz, not Ubuntu's default zstd, so older Debian dpkg can read it too.
dpkg-deb -Zxz --root-owner-group --build "$deb" "$dist/noxx_${ver}_amd64.deb"

# ------------------------------------------------------------------ AppImage
app="$work/AppDir"
mkdir -p "$work/icon" "$work/out" "$work/tools"
cp assets/brand/noxx-512.png "$work/icon/noxx.png"
install -Dm644 assets/brand/noxx-128.png "$app/usr/share/icons/hicolor/128x128/apps/noxx.png"

ld="${LINUXDEPLOY:-$work/tools/linuxdeploy-x86_64.AppImage}"
if [ ! -x "$ld" ]; then
  curl -fsSL --retry 3 -o "$ld" https://github.com/linuxdeploy/linuxdeploy/releases/download/continuous/linuxdeploy-x86_64.AppImage
  chmod +x "$ld"
fi
# No FUSE on CI runners: run the tool from its extracted self.
(
  cd "$work/out"
  APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$ld" \
    --appdir "$app" \
    --executable "$bin" \
    --desktop-file "$root/scripts/linux/noxx.desktop" \
    --icon-file "$work/icon/noxx.png" \
    --output appimage
)
built="$(find "$work/out" -maxdepth 1 -name '*.AppImage' | head -1)"
[ -n "$built" ] || { echo "linuxdeploy wrote no AppImage" >&2; exit 1; }
appimage="$dist/noxx_${ver}_amd64.AppImage"
mv -f "$built" "$appimage"
chmod +x "$appimage"
echo "--- bundled libraries"; ls "$app/usr/lib" 2>/dev/null || true

# Updater signature (minisign, the format tauri-plugin-updater and noxx-core's updater check).
if [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  npx --yes @tauri-apps/cli@^2 signer sign --app-version "$ver" "$appimage"
  [ -f "$appimage.sig" ] || { echo "no signature written for $appimage" >&2; exit 1; }
fi

ls -l "$dist"
