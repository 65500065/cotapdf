#!/usr/bin/env bash
set -euo pipefail

# Build a cross-distro .rpm package for Fedora and openSUSE Tumbleweed (x86_64).
# Uses ELF soname Requires so one RPM resolves cleanly under both dnf and zypper.
# Usage: tools/linux/build-rpm.sh <version> <binary> <icon_256> <out_dir>

VERSION="${1:?version required}"
BIN_PATH="$(readlink -f "${2:?binary path required}")"
ICON_PATH="$(readlink -f "${3:?icon path required}")"
OUT_DIR="${4:?output dir required}"
LICENSE_PATH="$(readlink -f LICENSE)"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

mkdir -p "$WORK"/{BUILD,RPMS,SOURCES,SPECS,SRPMS}

cat > "$WORK/SOURCES/cotapdf.desktop" <<'EOF'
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

cat > "$WORK/SPECS/cotapdf.spec" <<EOF
%global debug_package %{nil}
%define _build_id_links none
%define _binary_payload w6.gzdio

Name:           cotapdf
Version:        ${VERSION}
Release:        1
Summary:        Fast PDF reader, editor, and CAD measurement tool in pure Rust
License:        MIT
URL:            https://github.com/robexe7/cotapdf
AutoReqProv:    no
Requires:       libc.so.6(GLIBC_2.34)(64bit)
Requires:       libX11.so.6()(64bit)
Requires:       libxcb.so.1()(64bit)
Requires:       libxkbcommon.so.0()(64bit)
Requires:       libxkbcommon-x11.so.0()(64bit)

%description
Cota PDF is a lightweight PDF viewer, editor, annotation, form-filling,
and precision CAD measurement application written from scratch in Rust.

%install
install -Dm755 "${BIN_PATH}" %{buildroot}%{_bindir}/cotapdf
install -Dm644 "${WORK}/SOURCES/cotapdf.desktop" %{buildroot}%{_datadir}/applications/cotapdf.desktop
install -Dm644 "${ICON_PATH}" %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/cotapdf.png
install -Dm644 "${LICENSE_PATH}" %{buildroot}%{_datadir}/licenses/cotapdf/LICENSE

%post
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q %{_datadir}/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f %{_datadir}/icons/hicolor || true
fi

%postun
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q %{_datadir}/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f %{_datadir}/icons/hicolor || true
fi

%files
%{_bindir}/cotapdf
%{_datadir}/applications/cotapdf.desktop
%{_datadir}/icons/hicolor/256x256/apps/cotapdf.png
%license %{_datadir}/licenses/cotapdf/LICENSE
EOF

rpmbuild --define "_topdir $WORK" --target x86_64 -bb "$WORK/SPECS/cotapdf.spec"

mkdir -p "$OUT_DIR"
OUT_RPM="${OUT_DIR}/cotapdf-${VERSION}-1.x86_64.rpm"
cp "$WORK/RPMS/x86_64/cotapdf-${VERSION}-1.x86_64.rpm" "$OUT_RPM"
rpm -qip "$OUT_RPM"
rpm -qpR "$OUT_RPM"
rpm -qlp "$OUT_RPM"
ls -lh "$OUT_RPM"
