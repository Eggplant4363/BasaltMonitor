#!/usr/bin/env bash
# 构建 basalt-hud_<version>_<arch>.deb（不依赖 debhelper，只用 dpkg-deb）
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")"

VERSION="1.0.1"
ARCH="$(dpkg --print-architecture)"
PKG="basalt-hud"
ROOT="build/${PKG}_${VERSION}_${ARCH}"
DEB="${PKG}_${VERSION}_${ARCH}.deb"

if [ "${SKIP_MAKE:-0}" = "1" ]; then
    echo "跳过编译，使用已有的 ./basalt-hud"
    [ -x basalt-hud ] || { echo "error: ./basalt-hud 不存在，先编译" >&2; exit 1; }
else
    make clean >/dev/null 2>&1 || true
    make
fi

rm -rf build
mkdir -p "$ROOT/DEBIAN" \
         "$ROOT/usr/bin" \
         "$ROOT/usr/share/applications" \
         "$ROOT/usr/share/doc/${PKG}" \
         "$ROOT/usr/share/man/man1" \
         "$ROOT/etc/xdg/autostart"

install -m0755 basalt-hud                        "$ROOT/usr/bin/${PKG}"
install -m0644 basalt-hud.desktop                "$ROOT/usr/share/applications/${PKG}.desktop"
install -m0644 basalt-hud.desktop                "$ROOT/etc/xdg/autostart/${PKG}.desktop"
install -m0644 copyright                         "$ROOT/usr/share/doc/${PKG}/copyright"
install -m0644 basalt-hud.1                      "$ROOT/usr/share/man/man1/${PKG}.1"
gzip -9c basalt-hud.1 >                          "$ROOT/usr/share/man/man1/${PKG}.1.gz"
rm -f                                            "$ROOT/usr/share/man/man1/${PKG}.1"
gzip -9c changelog >                             "$ROOT/usr/share/doc/${PKG}/changelog.gz"

SIZE_KB=$(du -sk --exclude=DEBIAN "$ROOT" | cut -f1)

cat > "$ROOT/DEBIAN/control" <<EOF
Package: ${PKG}
Version: ${VERSION}
Architecture: ${ARCH}
Maintainer: orris <orris@localhost>
Installed-Size: ${SIZE_KB}
Depends: libc6 (>= 2.34), libgtk-3-0 (>= 3.24.0), libglib2.0-0 (>= 2.66), libcairo2 (>= 1.16), libpango-1.0-0 (>= 1.44)
Section: utils
Priority: optional
Homepage: https://github.com/jesdga95/basalt
Description: Basalt prefill/decode throughput desktop widget
 A small always-on-top card that reads Basalt's /metrics snapshot once a
 second and shows the live prefill (PP) and decode (TG) throughput, the GPU
 load and temperature, and whether the engine is reading a prompt, generating,
 idle or offline.
 .
 The card can be dragged anywhere, pinned on top, and remembers its position
 across restarts (~/.config/basalt-hud.json). It is started at login from
 /etc/xdg/autostart/basalt-hud.desktop.
EOF

# md5sums：相对包根、不含 DEBIAN
( cd "$ROOT" && find . -type f ! -path './DEBIAN/*' -printf '%P\0' \
    | sort -z | xargs -0 md5sum > DEBIAN/md5sums )

dpkg-deb --root-owner-group --build "$ROOT" "$DEB" >/dev/null
echo "built: $(pwd)/${DEB}"
dpkg-deb --info "$DEB" | sed -n '1,12p'
