#!/bin/sh
# Compiles CPython 3.11.18 for ARM64 inside the Debian forky (20261208T000000Z)
# sysroot, linking Runtime 1's glibc, OpenSSL 3, zlib, bz2, sqlite3, expat,
# libffi, and libedit (BSD-3-clause), plus non-Runtime-1 liblzma, libncursesw,
# and libuuid.
set -eu

out=$1
version=3.11.18

mkdir -p /tmp/cpython /tmp/py-build /tmp/py-stage /tmp/stage/doc
tar -xJf /in/cpython.tar.xz -C /tmp/cpython --strip-components=1

export CFLAGS="-O2 -ffile-prefix-map=/tmp/cpython/=cpython-${version}/ -ffile-prefix-map=/tmp/py-build/=py-build/"
export LDFLAGS="-Wl,--as-needed"

cpus=$(nproc 2>/dev/null || echo 4)

cd /tmp/py-build
/tmp/cpython/configure \
    --prefix=/usr \
    --with-system-expat \
    --with-system-ffi \
    --with-openssl=/usr \
    --with-readline=editline \
    --with-tzpath=/usr/share/zoneinfo \
    --with-computed-gotos \
    --disable-test-modules \
    --without-ensurepip \
    --without-static-libpython > /tmp/configure.log 2>&1 || {
    tail -n 120 /tmp/configure.log >&2
    exit 1
}

make -j"$cpus" > /tmp/make.log 2>&1 || {
    tail -n 120 /tmp/make.log >&2
    exit 1
}

make install DESTDIR=/tmp/py-stage > /tmp/install.log 2>&1 || {
    tail -n 120 /tmp/install.log >&2
    exit 1
}

py_bin=/tmp/py-stage/usr/bin/python3.11
[ -x "$py_bin" ] || { echo "compiled python3.11 missing" >&2; exit 1; }
readelf -h "$py_bin" | grep -q 'Machine:.*AArch64' || { echo "python3.11 is not AArch64 ELF" >&2; exit 1; }

# Verify all expected CPython 3.11 stdlib C extensions compiled cleanly.
dynload=/tmp/py-stage/usr/lib/python3.11/lib-dynload
for ext in \
    _asyncio \
    _bz2 \
    _ctypes \
    _curses \
    _curses_panel \
    _decimal \
    _hashlib \
    _lzma \
    _multiprocessing \
    _queue \
    _sqlite3 \
    _ssl \
    _uuid \
    _zoneinfo \
    mmap \
    pyexpat \
    readline \
    resource \
    termios \
    zlib; do
    so="$dynload/${ext}.cpython-311-aarch64-linux-gnu.so"
    [ -f "$so" ] || { echo "ERROR: expected CPython extension missing: $so" >&2; ls -la "$dynload" >&2; exit 1; }
done

# Strip debug info from binary (preserving .dynsym exports for C extensions) and extensions,
# and ensure zero build-time RPATH/RUNPATH.
patchelf --remove-rpath "$py_bin" 2>/dev/null || true
strip --strip-debug "$py_bin"
find "$dynload" -type f -name '*.so' | sort | while read -r so; do
    patchelf --remove-rpath "$so" 2>/dev/null || true
    strip --strip-unneeded "$so"
    if readelf -dW "$so" | grep -qE '\((RPATH|RUNPATH)\)'; then
        echo "ERROR: unexpected RPATH/RUNPATH in $so" >&2
        exit 1
    fi
done

# Make pkg-config files relocatable so pygame-ce can build cleanly against this prefix.
for pc in /tmp/py-stage/usr/lib/pkgconfig/python-*.pc; do
    [ -f "$pc" ] || continue
    sed -i 's|^prefix=.*|prefix=${pcfiledir}/../..|' "$pc"
done

cp -a /tmp/py-stage/usr/. /tmp/stage/
install -m 0644 /tmp/cpython/LICENSE /tmp/stage/doc/cpython.copyright

mkdir -p "$(dirname "/out/$out")"
tar --sort=name --owner=0 --group=0 --numeric-owner \
    --mtime="@$SOURCE_DATE_EPOCH" -I 'gzip -n' \
    -cf "/out/$out" -C /tmp/stage .
