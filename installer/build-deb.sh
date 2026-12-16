#!/usr/bin/env bash
# Empaquète Dawal PDF pour Ubuntu / Debian (.deb amd64).
# Usage : bash installer/build-deb.sh
# Produit : dist/dawal-pdf_<version>_amd64.deb

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(grep -E '^version:' pubspec.yaml | head -n 1 | awk '{print $2}' | cut -d'+' -f1)"
ARCH="amd64"
PKG_NAME="dawal-pdf"
BUNDLE_DIR="$ROOT_DIR/build/linux/x64/release/bundle"

if [ ! -f "$BUNDLE_DIR/dawal_pdf" ]; then
  echo "Compilation de Dawal PDF pour Linux (release)..."
  flutter build linux --release
fi

STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

PKG_ROOT="$STAGE_DIR/${PKG_NAME}_${VERSION}_${ARCH}"
mkdir -p \
  "$PKG_ROOT/DEBIAN" \
  "$PKG_ROOT/opt/dawal-pdf" \
  "$PKG_ROOT/usr/bin" \
  "$PKG_ROOT/usr/share/applications" \
  "$PKG_ROOT/usr/share/icons/hicolor/512x512/apps" \
  "$PKG_ROOT/usr/share/icons/hicolor/256x256/apps" \
  "$PKG_ROOT/usr/share/icons/hicolor/128x128/apps"

# Copie du bundle Flutter + bibliothèque Rust
cp -a "$BUNDLE_DIR/." "$PKG_ROOT/opt/dawal-pdf/"
chmod 755 "$PKG_ROOT/opt/dawal-pdf/dawal_pdf"

# Lanceur dans /usr/bin
cat > "$PKG_ROOT/usr/bin/dawal-pdf" <<'EOF'
#!/usr/bin/env bash
exec /opt/dawal-pdf/dawal_pdf "$@"
EOF
chmod 755 "$PKG_ROOT/usr/bin/dawal-pdf"

# Icônes (utilise assets/branding/logo.png ou docs/branding/logo-1024.png)
ICON_SRC=""
if [ -f "$ROOT_DIR/assets/branding/logo.png" ]; then
  ICON_SRC="$ROOT_DIR/assets/branding/logo.png"
elif [ -f "$ROOT_DIR/docs/branding/logo-1024.png" ]; then
  ICON_SRC="$ROOT_DIR/docs/branding/logo-1024.png"
fi

if [ -n "$ICON_SRC" ]; then
  cp "$ICON_SRC" "$PKG_ROOT/usr/share/icons/hicolor/512x512/apps/dawal-pdf.png"
  cp "$ICON_SRC" "$PKG_ROOT/usr/share/icons/hicolor/256x256/apps/dawal-pdf.png"
  cp "$ICON_SRC" "$PKG_ROOT/usr/share/icons/hicolor/128x128/apps/dawal-pdf.png"
fi

# Entrée bureau Freedesktop (.desktop) + association MIME application/pdf
cat > "$PKG_ROOT/usr/share/applications/dawal-pdf.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Dawal PDF
GenericName=Lecteur et éditeur PDF
Comment=Créer, lire, annoter, signer, fusionner, diviser et modifier vos fichiers PDF
Exec=/opt/dawal-pdf/dawal_pdf %F
Icon=dawal-pdf
Terminal=false
Categories=Office;Viewer;Utility;
MimeType=application/pdf;
StartupWMClass=com.eurekadigital.dawalpdf
Keywords=pdf;document;editor;viewer;sign;table;ocr;
EOF

# Taille installée en Ko pour DEBIAN/control
INSTALLED_SIZE="$(du -sk "$PKG_ROOT/opt" | awk '{print $1}')"

cat > "$PKG_ROOT/DEBIAN/control" <<EOF
Package: ${PKG_NAME}
Version: ${VERSION}
Section: utils
Priority: optional
Architecture: ${ARCH}
Installed-Size: ${INSTALLED_SIZE}
Depends: libgtk-3-0t64 | libgtk-3-0, libglib2.0-0t64 | libglib2.0-0, libgdk-pixbuf-2.0-0, libfontconfig1, liblzma5, xdg-utils
Maintainer: Eureka Digital Business <contact@dawalpdf.local>
Homepage: https://github.com/mouhac/dawal-pdf
Description: Lecteur et éditeur PDF natif pour Ubuntu (cœur Rust, interface Flutter)
 Dawal PDF permet de lire, créer, modifier, annoter, surligner, souligner,
 colorier, signer, insérer des tableaux, fusionner, diviser, organiser,
 compresser, protéger et reconnaître le texte (OCR) de vos documents PDF.
EOF

cat > "$PKG_ROOT/DEBIAN/postinst" <<'EOF'
#!/usr/bin/env bash
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
EOF
chmod 755 "$PKG_ROOT/DEBIAN/postinst"

cat > "$PKG_ROOT/DEBIAN/postrm" <<'EOF'
#!/usr/bin/env bash
set -e
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
fi
EOF
chmod 755 "$PKG_ROOT/DEBIAN/postrm"

mkdir -p "$ROOT_DIR/dist"
OUT_DEB="$ROOT_DIR/dist/${PKG_NAME}_${VERSION}_${ARCH}.deb"
dpkg-deb --build --root-owner-group "$PKG_ROOT" "$OUT_DEB"
echo "Paquet Ubuntu généré : $OUT_DEB"
