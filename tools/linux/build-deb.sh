#!/usr/bin/env bash
set -euo pipefail

# Build a clean Debian/Ubuntu .deb package for Cota PDF (amd64).
# Usage: tools/linux/build-deb.sh <version> <binary> <icon_256> <out_dir>

VERSION="${1:?version required}"
BIN_PATH="${2:?binary path required}"
ICON_PATH="${3:?icon path required}"
OUT_DIR="${4:?output dir required}"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT

mkdir -p \
  "$STAGE/DEBIAN" \
  "$STAGE/usr/bin" \
  "$STAGE/usr/share/applications" \
  "$STAGE/usr/share/icons/hicolor/256x256/apps" \
  "$STAGE/usr/share/doc/cotapdf"

install -m 755 "$BIN_PATH" "$STAGE/usr/bin/cotapdf"
install -m 644 "$ICON_PATH" "$STAGE/usr/share/icons/hicolor/256x256/apps/cotapdf.png"
install -m 644 LICENSE "$STAGE/usr/share/doc/cotapdf/copyright"

cat > "$STAGE/usr/share/applications/cotapdf.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Cota PDF
Comment=Fast PDF reader, editor, and CAD measurement tool in pure Rust
Exec=cotapdf %F
Icon=cotapdf
Terminal=false
Categories=Office;Viewer;
MimeType=application/pdf;
StartupWMClass=visor
EOF
chmod 644 "$STAGE/usr/share/applications/cotapdf.desktop"

INSTALLED_KB="$(du -sk "$STAGE/usr" | awk '{print $1}')"

cat > "$STAGE/DEBIAN/control" <<EOF
Package: cotapdf
Version: ${VERSION}
Section: graphics
Priority: optional
Architecture: amd64
Maintainer: Robexe <254796564+robexe7@users.noreply.github.com>
Homepage: https://github.com/robexe7/cotapdf
Depends: libc6 (>= 2.34), libx11-6, libxcb1, libxkbcommon0, libxkbcommon-x11-0
Recommends: libwayland-client0, fonts-dejavu-core | fonts-liberation, xdg-desktop-portal
Installed-Size: ${INSTALLED_KB}
Description: Fast PDF reader, editor, and CAD measurement tool in pure Rust
 Cota PDF is a lightweight PDF viewer, editor, annotation, form-filling,
 and precision CAD measurement application written from scratch in Rust.
EOF

cat > "$STAGE/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
EOF
chmod 755 "$STAGE/DEBIAN/postinst"
cp "$STAGE/DEBIAN/postinst" "$STAGE/DEBIAN/postrm"
chmod 755 "$STAGE/DEBIAN/postrm"

mkdir -p "$OUT_DIR"
OUT_DEB="${OUT_DIR}/cotapdf_${VERSION}_amd64.deb"
dpkg-deb --build --root-owner-group "$STAGE" "$OUT_DEB"
dpkg-deb --info "$OUT_DEB"
dpkg-deb --contents "$OUT_DEB"
ls -lh "$OUT_DEB"
