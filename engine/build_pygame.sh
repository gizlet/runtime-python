#!/bin/sh
# Compiles pygame-ce 2.5.8 for our compiled CPython 3.11.18 (ARM64, NEON enabled)
# inside the Debian forky (20261208T000000Z) sysroot, linking Runtime 1's SDL2
# 2.32.10 ABI plus forky's SDL2_image, SDL2_mixer, SDL2_ttf, and FreeType 2.
set -eu

out=$1
version=2.5.8

mkdir -p /tmp/pygame-ce /tmp/sdl2 /tmp/py311 /tmp/pg-install /tmp/stage/doc
tar -xzf /in/pygame-ce.tar.gz -C /tmp/pygame-ce --strip-components=1
patch -d /tmp/pygame-ce -p1 < /in/pygame-ce-gizlet.patch
tar -xzf /in/sdl2-dev.tar.gz -C /tmp/sdl2
tar -xzf /in/cpython.tar.gz -C /tmp/py311

py311=/tmp/py311/bin/python3.11
[ -x "$py311" ] || { echo "staged python3.11 missing at $py311" >&2; exit 1; }
py_ver=$("$py311" --version)
echo "Building pygame-ce ${version} against: $py_ver"
printf '%s\n' "$py_ver" | grep -q '^Python 3\.11\.'

# Stage SDL2_image / SDL2_mixer / SDL2_ttf headers & import symlinks alongside
# Runtime 1's SDL2 2.32.10 headers so #include "SDL.h" inside SDL_image.h etc.
# NEVER resolves to Debian's /usr/include/SDL2 (sdl2-compat).
for hdr in SDL_image.h SDL_mixer.h SDL_ttf.h; do
    [ -f "/usr/include/SDL2/$hdr" ] || { echo "missing /usr/include/SDL2/$hdr" >&2; exit 1; }
    cp "/usr/include/SDL2/$hdr" "/tmp/sdl2/include/SDL2/$hdr"
done

for mod in SDL2_image SDL2_mixer SDL2_ttf; do
    src_pc="/usr/lib/aarch64-linux-gnu/pkgconfig/${mod}.pc"
    [ -f "$src_pc" ] || { echo "missing $src_pc" >&2; exit 1; }
    mod_ver=$(sed -n 's/^Version:[[:space:]]*//p' "$src_pc" | head -n 1)
    [ -n "$mod_ver" ] || { echo "could not parse Version from $src_pc" >&2; exit 1; }
    ln -sf "/usr/lib/aarch64-linux-gnu/lib${mod}.so" "/tmp/sdl2/lib/lib${mod}.so"
    cat > "/tmp/sdl2/lib/pkgconfig/${mod}.pc" <<EOF
prefix=/tmp/sdl2
includedir=\${prefix}/include
libdir=\${prefix}/lib

Name: ${mod}
Description: ${mod} compiled against Runtime 1 SDL2 2.32.10
Version: ${mod_ver}
Requires: sdl2
Libs: -L\${libdir} -l${mod}
Cflags: -I\${includedir} -I\${includedir}/SDL2
EOF
done

cat > /tmp/py311-native.ini <<EOF
[binaries]
python = '${py311}'
python3 = '${py311}'
EOF

export PKG_CONFIG_PATH=/tmp/py311/lib/pkgconfig:/tmp/sdl2/lib/pkgconfig
export PKG_CONFIG_LIBDIR=/tmp/py311/lib/pkgconfig:/tmp/sdl2/lib/pkgconfig:/usr/lib/aarch64-linux-gnu/pkgconfig:/usr/share/pkgconfig
export CFLAGS="-O2 -ffile-prefix-map=/tmp/pygame-ce/=pygame-ce/ -ffile-prefix-map=/tmp/sdl2/=sdl2/ -ffile-prefix-map=/tmp/py311/=py311/"
export LDFLAGS="-Wl,--as-needed"

sdl_ver=$(pkg-config --modversion sdl2)
[ "$sdl_ver" = "2.32.10" ] || { echo "expected sdl2 2.32.10, got $sdl_ver" >&2; exit 1; }
pkg-config --cflags --libs python-3.11 sdl2 SDL2_image SDL2_mixer SDL2_ttf freetype2

cpus=$(nproc 2>/dev/null || echo 4)
meson setup /tmp/pg-build /tmp/pygame-ce \
    --native-file /tmp/py311-native.ini \
    --buildtype=release \
    --prefix=/usr \
    -Dpython.platlibdir=/usr/lib/python3.11/site-packages \
    -Dpython.purelibdir=/usr/lib/python3.11/site-packages \
    -Dsdl_api=2 \
    -Dimage=enabled \
    -Dmixer=enabled \
    -Dfont=enabled \
    -Dfreetype=enabled \
    -Dmidi=disabled \
    -Dstripped=true > /tmp/meson-setup.log 2>&1 || {
    tail -n 120 /tmp/meson-setup.log >&2
    exit 1
}

# Verify build.ninja never pulled headers from /usr/include/SDL2 (sdl2-compat) or system python3.14.
if grep -qE -- '-I/usr/include/SDL2|-I/usr/include/python3\.14' /tmp/pg-build/build.ninja; then
    echo "ERROR: system SDL2 or python3.14 headers leaked into pygame-ce build.ninja" >&2
    grep -E -- '-I/usr/include/SDL2|-I/usr/include/python3\.14' /tmp/pg-build/build.ninja | head -n 10 >&2
    exit 1
fi

meson compile -C /tmp/pg-build -j "$cpus" > /tmp/meson-compile.log 2>&1 || {
    tail -n 120 /tmp/meson-compile.log >&2
    exit 1
}

DESTDIR=/tmp/pg-install meson install -C /tmp/pg-build --no-rebuild \
    --tags runtime,python-runtime,pg-tag > /tmp/meson-install.log 2>&1 || {
    tail -n 120 /tmp/meson-install.log >&2
    exit 1
}

pg_dir=/tmp/pg-install/usr/lib/python3.11/site-packages/pygame
[ -d "$pg_dir" ] || { echo "pygame install dir missing: $pg_dir" >&2; ls -la /tmp/pg-install/usr/lib/python3.11/site-packages >&2 || true; exit 1; }
[ -f "$pg_dir/base.cpython-311-aarch64-linux-gnu.so" ] || { echo "pygame cp311 base C extension missing" >&2; ls -la "$pg_dir" >&2; exit 1; }
[ -f "$pg_dir/freesansbold.ttf" ] || { echo "pygame freesansbold.ttf missing" >&2; exit 1; }

# Strip compiled extensions and scrub any build-time RPATH/RUNPATH.
find "$pg_dir" -type f -name '*.so' | sort | while read -r so; do
    readelf -h "$so" | grep -q 'Machine:.*AArch64' || { echo "$so is not AArch64 ELF" >&2; exit 1; }
    patchelf --remove-rpath "$so" 2>/dev/null || true
    strip --strip-unneeded "$so"
    if readelf -dW "$so" | grep -qE '\((RPATH|RUNPATH)\)'; then
        echo "ERROR: unexpected RPATH/RUNPATH in $so" >&2
        exit 1
    fi
    if readelf -dW "$so" | grep -qE 'libSDL3|libpython3'; then
        echo "ERROR: unexpected DT_NEEDED in $so:" >&2
        readelf -dW "$so" | grep '(NEEDED)' >&2
        exit 1
    fi
done

# Stage site-packages + PEP 621 dist-info metadata.
mkdir -p /tmp/stage/site-packages
cp -a "$pg_dir" /tmp/stage/site-packages/pygame

dist_info="/tmp/stage/site-packages/pygame_ce-${version}.dist-info"
mkdir -p "$dist_info"
cat > "$dist_info/METADATA" <<EOF
Metadata-Version: 2.1
Name: pygame-ce
Version: ${version}
Summary: Python Game Development (Community Edition)
License: LGPL-2.1-or-later
EOF
printf 'gizlet-bazel\n' > "$dist_info/INSTALLER"

install -m 0644 /tmp/pygame-ce/docs/LGPL.txt /tmp/stage/doc/pygame-ce.copyright

mkdir -p "$(dirname "/out/$out")"
tar --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@$SOURCE_DATE_EPOCH" -I 'gzip -n' \
    -cf "/out/$out" -C /tmp/stage .
