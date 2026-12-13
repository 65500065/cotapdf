#!/usr/bin/env bash
set -euo pipefail

# Build and GPG-sign APT (Debian/Ubuntu) and RPM (Fedora/openSUSE) repositories
# inside a target directory ready to publish on GitHub Pages (gh-pages branch).
#
# Required env vars:
#   GPG_PRIVATE_KEY  ASCII-armored private GPG key (base64 or raw armored block)
# Optional env vars:
#   GPG_PASSPHRASE   Passphrase for the GPG key (empty if keyless)
#   REPO_BASE_URL    Public GitHub Pages URL (default: https://robexe7.github.io/cotapdf)
#
# Usage: tools/linux/publish-repos.sh <deb_file> <rpm_file> <pages_dir>

DEB_FILE="$(readlink -f "${1:?deb file required}")"
RPM_FILE="$(readlink -f "${2:?rpm file required}")"
PAGES_DIR="$(readlink -f "${3:?pages dir required}")"
REPO_BASE_URL="${REPO_BASE_URL:-https://robexe7.github.io/cotapdf}"

if [ -z "${GPG_PRIVATE_KEY:-}" ]; then
  echo "ERROR: GPG_PRIVATE_KEY secret is not configured." >&2
  exit 1
fi

export GNUPGHOME="$(mktemp -d)"
chmod 700 "$GNUPGHOME"
trap 'rm -rf "$GNUPGHOME"' EXIT

if printf '%s' "$GPG_PRIVATE_KEY" | grep -q "BEGIN PGP PRIVATE KEY BLOCK"; then
  printf '%s\n' "$GPG_PRIVATE_KEY" | gpg --batch --import
else
  printf '%s' "$GPG_PRIVATE_KEY" | base64 -d | gpg --batch --import
fi

KEY_FPR="$(gpg --list-secret-keys --with-colons | awk -F: '$1 == "fpr" { print $10; exit }')"
if [ -z "$KEY_FPR" ]; then
  echo "ERROR: No secret GPG key found after import." >&2
  exit 1
fi
echo "Signing Linux repositories with GPG key: $KEY_FPR"

GPG_COMMON=(--batch --yes --pinentry-mode loopback --local-user "$KEY_FPR")
if [ -n "${GPG_PASSPHRASE:-}" ]; then
  GPG_COMMON+=(--passphrase-fd 0)
fi

gpg_run() {
  if [ -n "${GPG_PASSPHRASE:-}" ]; then
    printf '%s' "$GPG_PASSPHRASE" | gpg "${GPG_COMMON[@]}" "$@"
  else
    gpg "${GPG_COMMON[@]}" "$@"
  fi
}

mkdir -p "$PAGES_DIR/apt/pool/main" "$PAGES_DIR/apt/dists/stable/main/binary-amd64" "$PAGES_DIR/rpm/Packages"

# Export ASCII-armored public signing key.
gpg --batch --yes --armor --export "$KEY_FPR" > "$PAGES_DIR/gpg.key"

# ----------------------------------------------------------------------
# 1. APT repository (Debian / Ubuntu)
# ----------------------------------------------------------------------
cp -f "$DEB_FILE" "$PAGES_DIR/apt/pool/main/"

# Keep the 5 most recent .deb releases so gh-pages stays compact.
ls -1t "$PAGES_DIR/apt/pool/main/"cotapdf_*_amd64.deb 2>/dev/null | tail -n +6 | xargs -r rm -f

(
  cd "$PAGES_DIR/apt"
  dpkg-scanpackages --multiversion pool/main > dists/stable/main/binary-amd64/Packages
  gzip -9c dists/stable/main/binary-amd64/Packages > dists/stable/main/binary-amd64/Packages.gz

  apt-ftparchive \
    -o APT::FTPArchive::Release::Origin="Cota PDF" \
    -o APT::FTPArchive::Release::Label="Cota PDF" \
    -o APT::FTPArchive::Release::Suite="stable" \
    -o APT::FTPArchive::Release::Codename="stable" \
    -o APT::FTPArchive::Release::Architectures="amd64" \
    -o APT::FTPArchive::Release::Components="main" \
    -o APT::FTPArchive::Release::Description="Official Cota PDF APT repository" \
    release dists/stable > dists/stable/Release

  rm -f dists/stable/Release.gpg dists/stable/InRelease
  gpg_run --armor --detach-sign --output dists/stable/Release.gpg dists/stable/Release
  gpg_run --clearsign --output dists/stable/InRelease dists/stable/Release
)

# ----------------------------------------------------------------------
# 2. RPM repository (Fedora / openSUSE Tumbleweed)
# ----------------------------------------------------------------------
RPM_DEST="$PAGES_DIR/rpm/Packages/$(basename "$RPM_FILE")"
cp -f "$RPM_FILE" "$RPM_DEST"

# Sign the RPM package itself so both dnf and zypper verify package signatures.
# Do not override %__gpg_sign_cmd: RPM 4.x and RPM 6.0+ use different macro signatures,
# so we let rpmsign use its native macro while routing gpg through our batch wrapper.
if [ -n "${GPG_PASSPHRASE:-}" ]; then
  cat > "$GNUPGHOME/gpg-sign-wrapper.sh" <<EOF
#!/usr/bin/env bash
exec gpg --batch --pinentry-mode loopback --passphrase "${GPG_PASSPHRASE}" "\$@"
EOF
else
  cat > "$GNUPGHOME/gpg-sign-wrapper.sh" <<'EOF'
#!/usr/bin/env bash
exec gpg --batch --pinentry-mode loopback "$@"
EOF
fi
chmod 700 "$GNUPGHOME/gpg-sign-wrapper.sh"

rpmsign --define "_signature gpg" \
    --define "_gpg_name $KEY_FPR" \
    --define "_openpgp_sign_id $KEY_FPR" \
    --define "_gpg_digest_algo sha256" \
    --define "__gpg $GNUPGHOME/gpg-sign-wrapper.sh" \
    --addsign "$RPM_DEST"

# Keep the 5 most recent .rpm releases.
ls -1t "$PAGES_DIR/rpm/Packages/"cotapdf-*.x86_64.rpm 2>/dev/null | tail -n +6 | xargs -r rm -f

createrepo_c --update "$PAGES_DIR/rpm"
rm -f "$PAGES_DIR/rpm/repodata/repomd.xml.asc"
gpg_run --armor --detach-sign --output "$PAGES_DIR/rpm/repodata/repomd.xml.asc" "$PAGES_DIR/rpm/repodata/repomd.xml"

cat > "$PAGES_DIR/rpm/cotapdf.repo" <<EOF
[cotapdf]
name=Cota PDF
baseurl=${REPO_BASE_URL}/rpm
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=${REPO_BASE_URL}/gpg.key
EOF

# ----------------------------------------------------------------------
# 3. Landing page with copy-paste setup instructions
# ----------------------------------------------------------------------
cat > "$PAGES_DIR/index.html" <<EOF
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <title>Cota PDF Linux Repositories</title>
  <style>
    body { font-family: system-ui, -apple-system, sans-serif; max-width: 780px; margin: 48px auto; padding: 0 20px; background: #14171d; color: #e6ebf2; line-height: 1.6; }
    h1, h2 { color: #ffffff; }
    a { color: #7bb0ff; }
    pre { background: #1c2029; border: 1px solid #2e3442; border-radius: 8px; padding: 14px 16px; overflow-x: auto; }
    code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 0.92em; }
  </style>
</head>
<body>
  <h1>Cota PDF: Official Linux Repositories</h1>
  <p>Signed APT and RPM repositories for <a href="https://github.com/robexe7/cotapdf">Cota PDF</a> (x86_64). Public signing key: <a href="${REPO_BASE_URL}/gpg.key">gpg.key</a>.</p>

  <h2>Debian / Ubuntu (APT)</h2>
  <pre><code>curl -fsSL ${REPO_BASE_URL}/gpg.key | sudo gpg --dearmor -o /usr/share/keyrings/cotapdf.gpg
echo "deb [arch=amd64 signed-by=/usr/share/keyrings/cotapdf.gpg] ${REPO_BASE_URL}/apt stable main" | sudo tee /etc/apt/sources.list.d/cotapdf.list
sudo apt update &amp;&amp; sudo apt install cotapdf</code></pre>

  <h2>Fedora (DNF)</h2>
  <pre><code>sudo curl -fsSL ${REPO_BASE_URL}/rpm/cotapdf.repo -o /etc/yum.repos.d/cotapdf.repo
sudo dnf install cotapdf</code></pre>

  <h2>openSUSE Tumbleweed (Zypper)</h2>
  <pre><code>sudo zypper addrepo --refresh ${REPO_BASE_URL}/rpm/cotapdf.repo
sudo zypper --gpg-auto-import-keys refresh &amp;&amp; sudo zypper install cotapdf</code></pre>
</body>
</html>
EOF

touch "$PAGES_DIR/.nojekyll"

# Keep Vercel from attempting preview builds on gh-pages (project Root Directory is web/).
mkdir -p "$PAGES_DIR/web"
cat > "$PAGES_DIR/web/vercel.json" <<'EOF'
{
  "git": {
    "deploymentEnabled": {
      "gh-pages": false
    }
  }
}
EOF
cp -f "$PAGES_DIR/web/vercel.json" "$PAGES_DIR/vercel.json"

echo "Linux APT and RPM repositories built successfully in $PAGES_DIR"
