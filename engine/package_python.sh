#!/bin/sh
# Packages a lean, relocatable ARM64 CPython 3.11.18 + Pygame CE 2.5.8 runtime.sqfs
# aligned to Debian forky (20261208T000000Z) and Gizlet OS Runtime 1, with zero
# duplicate libc6 / Mesa / ALSA / SDL2 libraries.
set -eu

out=$1
meta_out=${2:-}

unpack=/tmp/unpack
cpython=/tmp/cpython
payload=/tmp/payload
root=/tmp/runtime-root

mkdir -p "$unpack" "$cpython" "$payload" \
    "$root/bin" "$root/libexec" "$root/lib" \
    "$root/etc" "$root/share/doc" \
    "$root/usr/bin" "$root/usr/lib" "$root/usr/share"

# Unpack pinned non-Runtime-1 Debian forky packages and collect source metadata.
python3 - "$unpack" /tmp/sources.list <<'PY'
import pathlib, subprocess, sys

unpack = pathlib.Path(sys.argv[1])
sources_out = pathlib.Path(sys.argv[2])
sources = set()

for deb in sorted(pathlib.Path("/in/debs").glob("*.deb")):
    pkg = subprocess.check_output(["dpkg-deb", "-f", str(deb), "Package"], text=True).strip()
    ver = subprocess.check_output(["dpkg-deb", "-f", str(deb), "Version"], text=True).strip()
    src_raw = subprocess.check_output(["dpkg-deb", "-f", str(deb), "Source"], text=True).strip()
    if src_raw:
        src_name, _, rest = src_raw.partition(" ")
        src_ver = rest.strip("()") or ver
    else:
        src_name, src_ver = pkg, ver
    if src_name in ("glibc", "sdl2-compat", "libsdl3", "mesa", "alsa-lib"):
        raise SystemExit(f"Forbidden Runtime 1 source package in forky-runtime debs: {pkg} ({src_name})")
    sources.add(f"{src_name}={src_ver}")
    subprocess.check_call(["dpkg-deb", "-x", str(deb), str(unpack)])

sources_out.write_text("".join(f"{s}\n" for s in sorted(sources)), encoding="utf-8")
PY

# 1. Unpack compiled CPython 3.11.18 and install ELF binary under libexec/.
tar -xzf /in/cpython.tar.gz -C "$cpython"
[ -x "$cpython/bin/python3.11" ] || { echo "missing compiled bin/python3.11" >&2; exit 1; }
install -m 0755 "$cpython/bin/python3.11" "$root/libexec/python3.11"
readelf -h "$root/libexec/python3.11" | grep -q 'Machine:.*AArch64' || {
    echo "libexec/python3.11 is not AArch64 ELF" >&2
    exit 1
}

# 2. Install non-Runtime-1 shared libraries into lib/.
for dir in "$unpack/usr/lib/aarch64-linux-gnu" "$unpack/lib/aarch64-linux-gnu"; do
    if [ -d "$dir" ]; then
        cp -a "$dir/." "$root/lib/"
    fi
done
rm -rf "$root/lib/pkgconfig" "$root/lib/gconv" "$root/lib/dri" "$root/lib/alsa-lib"
find "$root/lib" -maxdepth 1 \( -name '*.a' -o -name '*.la' \) -delete

# 3. Install CPython 3.11.18 stdlib and strip tests, docs, idle, tkinter, ensurepip, and build config.
[ -d "$cpython/lib/python3.11" ] || { echo "missing lib/python3.11 in cpython archive" >&2; exit 1; }
cp -a "$cpython/lib/python3.11" "$root/lib/python3.11"

rm -rf \
    "$root/lib/python3.11/test" \
    "$root/lib/python3.11/idlelib" \
    "$root/lib/python3.11/tkinter" \
    "$root/lib/python3.11/turtledemo" \
    "$root/lib/python3.11/turtle.py" \
    "$root/lib/python3.11/ensurepip" \
    "$root/lib/python3.11/pydoc_data" \
    "$root/lib/python3.11/unittest/test" \
    "$root/lib/python3.11/ctypes/test" \
    "$root/lib/python3.11/sqlite3/test" \
    "$root/lib/python3.11/lib2to3/tests" \
    "$root/lib/python3.11/distutils/tests" \
    "$root/lib/python3.11/venv/scripts/nt" \
    "$root/lib/python3.11/config-3.11-aarch64-linux-gnu" \
    "$root/lib/python3.11/lib-dynload/"_test*.so \
    "$root/lib/python3.11/lib-dynload/"_xxtestfuzz*.so \
    "$root/lib/python3.11/lib-dynload/"_ctypes_test*.so \
    "$root/lib/python3.11/lib-dynload/"xxlimited*.so \
    "$root/lib/python3.11/lib-dynload/"xxsubtype*.so

find "$root/lib/python3.11" -type d -name '__pycache__' -exec rm -rf {} +

# 4. Install compiled cp311 pygame-ce 2.5.8 payload into lib/python3.11/site-packages/.
tar -xzf /in/payload.tar.gz -C "$payload"
mkdir -p "$root/lib/python3.11/site-packages"
cp -a "$payload/site-packages/." "$root/lib/python3.11/site-packages/"

# Regenerate clean, deterministic checked-hash CPython 3.11 bytecode with canonical paths.
"$cpython/bin/python3.11" -m compileall -q -f -j 4 --invalidation-mode=checked-hash \
    -s "$root" -p / \
    "$root/lib/python3.11"

# 5. Install slim zoneinfo (without right/ and posix/ duplicates) and mime.types.
if [ -d "$unpack/usr/share/zoneinfo" ]; then
    cp -a "$unpack/usr/share/zoneinfo" "$root/share/zoneinfo"
    rm -rf "$root/share/zoneinfo/right" "$root/share/zoneinfo/posix"
    find "$root/share/zoneinfo" -type l -lname '/*' -delete
fi
if [ -f "$unpack/etc/mime.types" ]; then
    install -m 0644 "$unpack/etc/mime.types" "$root/etc/mime.types"
fi

# 6. Install relocatable bin/python3 wrapper, CPython 3.11 aliases, and bin/activate.
cat > "$root/bin/python3" <<'EOF'
#!/bin/sh
# Relocatable CPython 3.11.18 launcher for io.gizlet.runtime-python.
# Resolves PYTHONHOME, PYTHONTZPATH, bundled runtime libraries, and Gizlet OS
# Runtime 1 regardless of where runtime.sqfs is mounted.
set -eu

self=$0
case "$self" in
    */*) ;;
    *)
        if resolved=$(command -v -- "$self" 2>/dev/null); then
            self=$resolved
        fi
        ;;
esac

if resolved=$(readlink -f -- "$self" 2>/dev/null); then
    self_real=$resolved
else
    self_real=$self
fi

bin_dir=$(CDPATH='' cd -- "$(dirname -- "$self_real")" && pwd)
root=$(CDPATH='' cd -- "$bin_dir/.." && pwd)
python_bin="$root/libexec/python3.11"

export PYTHONHOME="$root"

if [ -d "$root/share/zoneinfo" ]; then
    if [ -z "${PYTHONTZPATH:-}" ]; then
        export PYTHONTZPATH="$root/share/zoneinfo"
    fi
    if [ -z "${TZDIR:-}" ]; then
        export TZDIR="$root/share/zoneinfo"
    fi
fi

rt1=${GIZLET_RUNTIME_1:-/data/device/runtime/1}
lib_path=${LD_LIBRARY_PATH:-}

if [ -d "$rt1/lib" ]; then
    case ":$lib_path:" in
        *":$rt1/lib:"*) ;;
        "::") lib_path="$rt1/lib" ;;
        *) lib_path="$rt1/lib:$lib_path" ;;
    esac
fi

case ":$lib_path:" in
    *":$root/lib:"*) ;;
    "::") lib_path="$root/lib" ;;
    *) lib_path="$lib_path:$root/lib" ;;
esac
export LD_LIBRARY_PATH="$lib_path"

argv0="$bin_dir/python3"

if [ -x "$rt1/lib/ld-linux-aarch64.so.1" ]; then
    exec "$rt1/lib/ld-linux-aarch64.so.1" --argv0 "$argv0" --library-path "$lib_path" "$python_bin" "$@"
fi
exec "$python_bin" "$@"
EOF
chmod 0755 "$root/bin/python3"

for alias in python python3.11; do
    ln -s python3 "$root/bin/$alias"
done

cat > "$root/bin/activate" <<'EOF'
# Source this script to activate io.gizlet.runtime-python:
#   source /path/to/mounted/python/bin/activate
if [ -n "${BASH_VERSION:-}" ]; then
    _gizlet_py_src="${BASH_SOURCE[0]}"
elif [ -n "${ZSH_VERSION:-}" ]; then
    _gizlet_py_src="${(%):-%x}"
else
    _gizlet_py_src="${PYTHONHOME:+${PYTHONHOME}/bin/activate}"
fi

if [ -n "${_gizlet_py_src:-}" ] && [ -e "$_gizlet_py_src" ]; then
    _gizlet_py_bin=$(CDPATH='' cd -- "$(dirname -- "$_gizlet_py_src")" && pwd)
    _gizlet_py_root=$(CDPATH='' cd -- "$_gizlet_py_bin/.." && pwd)
elif [ -n "${PYTHONHOME:-}" ] && [ -d "${PYTHONHOME}/bin" ]; then
    _gizlet_py_root="$PYTHONHOME"
    _gizlet_py_bin="${PYTHONHOME}/bin"
else
    echo "activate: cannot determine Python runtime directory; set PYTHONHOME or source from bash" >&2
    unset _gizlet_py_src
    return 1 2>/dev/null || exit 1
fi

_OLD_GIZLET_PY_PATH="${PATH:-}"
_OLD_GIZLET_PY_PYTHONHOME="${PYTHONHOME:-}"
_OLD_GIZLET_PY_PYTHONTZPATH="${PYTHONTZPATH:-}"
_OLD_GIZLET_PY_TZDIR="${TZDIR:-}"
_OLD_GIZLET_PY_LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}"

export PYTHONHOME="$_gizlet_py_root"
export PATH="$_gizlet_py_bin:${PATH:-}"
if [ -d "$_gizlet_py_root/share/zoneinfo" ]; then
    export PYTHONTZPATH="$_gizlet_py_root/share/zoneinfo"
    export TZDIR="$_gizlet_py_root/share/zoneinfo"
fi
case ":${LD_LIBRARY_PATH:-}:" in
    *":$_gizlet_py_root/lib:"*) ;;
    "::") export LD_LIBRARY_PATH="$_gizlet_py_root/lib" ;;
    *) export LD_LIBRARY_PATH="${LD_LIBRARY_PATH}:$_gizlet_py_root/lib" ;;
esac

deactivate() {
    PATH="${_OLD_GIZLET_PY_PATH:-$PATH}"
    export PATH
    if [ -n "${_OLD_GIZLET_PY_PYTHONHOME:-}" ]; then
        PYTHONHOME="$_OLD_GIZLET_PY_PYTHONHOME"
        export PYTHONHOME
    else
        unset PYTHONHOME
    fi
    if [ -n "${_OLD_GIZLET_PY_PYTHONTZPATH:-}" ]; then
        PYTHONTZPATH="$_OLD_GIZLET_PY_PYTHONTZPATH"
        export PYTHONTZPATH
    else
        unset PYTHONTZPATH
    fi
    if [ -n "${_OLD_GIZLET_PY_TZDIR:-}" ]; then
        TZDIR="$_OLD_GIZLET_PY_TZDIR"
        export TZDIR
    else
        unset TZDIR
    fi
    if [ -n "${_OLD_GIZLET_PY_LD_LIBRARY_PATH:-}" ]; then
        LD_LIBRARY_PATH="$_OLD_GIZLET_PY_LD_LIBRARY_PATH"
        export LD_LIBRARY_PATH
    else
        unset LD_LIBRARY_PATH
    fi
    unset _OLD_GIZLET_PY_PATH _OLD_GIZLET_PY_PYTHONHOME _OLD_GIZLET_PY_PYTHONTZPATH _OLD_GIZLET_PY_TZDIR _OLD_GIZLET_PY_LD_LIBRARY_PATH
    unset -f deactivate
}

unset _gizlet_py_src _gizlet_py_bin _gizlet_py_root
EOF
chmod 0644 "$root/bin/activate"

# Relative /usr compatibility symlinks for scripts probing $mount/usr/bin/python3.
ln -s ../../bin/python3 "$root/usr/bin/python3"
ln -s ../../bin/python3 "$root/usr/bin/python"
ln -s ../../bin/python3 "$root/usr/bin/python3.11"
ln -s ../../lib/python3.11 "$root/usr/lib/python3.11"
ln -s ../../share/doc "$root/usr/share/doc"

# 7. Install full copyright notices for every included Debian package, CPython, pygame-ce, and runtime-python.
for doc in "$unpack"/usr/share/doc/*; do
    pkg=${doc##*/}
    if [ -f "$doc/copyright" ]; then
        mkdir -p "$root/share/doc/$pkg"
        install -m 0644 "$doc/copyright" "$root/share/doc/$pkg/copyright"
    elif [ -L "$doc" ]; then
        target=$(readlink "$doc")
        if [ -f "/usr/share/doc/$target/copyright" ]; then
            mkdir -p "$root/share/doc/$pkg"
            install -m 0644 "/usr/share/doc/$target/copyright" "$root/share/doc/$pkg/copyright"
        fi
    fi
done
mkdir -p "$root/share/doc/python3.11" "$root/share/doc/pygame-ce"
install -m 0644 "$cpython/doc/cpython.copyright" "$root/share/doc/python3.11/copyright"
install -m 0644 "$payload/doc/pygame-ce.copyright" "$root/share/doc/pygame-ce/copyright"
for notice in /in/notices/*; do
    [ -f "$notice" ] || continue
    pkg=${notice##*/}
    mkdir -p "$root/share/doc/$pkg"
    install -m 0644 "$notice" "$root/share/doc/$pkg/copyright"
done

# 8. Assert zero forbidden Runtime 1 system libraries are bundled in runtime.sqfs.
# Note: libSDL2_image*, libSDL2_mixer*, libSDL2_ttf* are SDL2 add-ons NOT in Runtime 1;
# base libSDL2.so* and libSDL2-2.0.so* MUST come from Runtime 1.
forbidden=$(find "$root" \( -type f -o -type l \) \( \
    -name 'libpng16.so*' -o -name 'libfreetype.so*' -o -name 'libjpeg.so*' -o \
    -name 'libc.so*' -o -name 'ld-linux-aarch64.so*' -o \
    -name 'libm.so*' -o -name 'libmvec.so*' -o -name 'libpthread.so*' -o \
    -name 'libdl.so*' -o -name 'librt.so*' -o -name 'libresolv.so*' -o \
    -name 'libstdc++*' -o -name 'libgcc_s*' -o \
    -name 'libEGL*' -o -name 'libGLES*' -o -name 'libGLX*' -o \
    -name 'libOpenGL*' -o -name 'libGLdispatch*' -o -name 'libglvnd*' -o \
    -name 'libgbm*' -o -name 'libdrm*' -o -name 'libgallium*' -o \
    -name 'libglapi*' -o -name 'libLLVM*' -o \
    -name 'libasound*' -o \
    -name 'libSDL2.so*' -o -name 'libSDL2-2.0.so*' -o -name 'libSDL3*' -o -name 'libSDL.so*' -o -name 'libSDL-*' -o \
    -name 'libssl.so*' -o -name 'libcrypto.so*' -o \
    -name 'libz.so*' -o -name 'libbz2.so*' -o -name 'libzstd.so*' -o \
    -name 'libsqlite3.so*' -o -name 'libexpat.so*' -o -name 'libffi.so*' -o -name 'libedit.so*' \
\) -o -type d -name 'dri' -o -type d -name 'gconv' -o -type d -name 'alsa-lib')
if [ -n "$forbidden" ]; then
    echo "ERROR: forbidden Runtime 1 system libraries present in runtime.sqfs:" >&2
    echo "$forbidden" >&2
    exit 1
fi

abs_links=$(find "$root" -type l -lname '/*')
[ -z "$abs_links" ] || { echo "ERROR: absolute symlinks in runtime.sqfs: $abs_links" >&2; exit 1; }

# Verify zero RPATH/RUNPATH across all ELF binaries and shared objects.
find "$root" -type f \( -name '*.so' -o -name '*.so.*' -o -path "$root/libexec/*" \) | sort | while read -r elf; do
    if readelf -dW "$elf" 2>/dev/null | grep -qE '\((RPATH|RUNPATH)\)'; then
        echo "ERROR: unexpected RPATH/RUNPATH in $elf:" >&2
        readelf -dW "$elf" | grep -E '\((RPATH|RUNPATH)\)' >&2
        exit 1
    fi
done

# Emit notice metadata JSON when requested.
if [ -n "$meta_out" ]; then
    mkdir -p "$(dirname "/out/$meta_out")"
    python3 - "$root" /tmp/sources.list "/out/$meta_out" <<'PY'
import json, pathlib, re, sys

root = pathlib.Path(sys.argv[1])
sources = [line.strip() for line in pathlib.Path(sys.argv[2]).read_text(encoding="utf-8").splitlines() if line.strip()]
doc_dir = root / "share/doc"
installed = []
EXPLICIT_LICENSES = {
    "libncursesw6": "MIT / X11",
    "pygame-ce": "LGPL-2.1-or-later",
    "python3.11": "PSF-2.0",
    "runtime-python": "MIT",
}
if doc_dir.is_dir():
    for pkg_dir in sorted(p for p in doc_dir.iterdir() if p.is_dir()):
        cfile = pkg_dir / "copyright"
        found = []
        if pkg_dir.name in EXPLICIT_LICENSES:
            found = [EXPLICIT_LICENSES[pkg_dir.name]]
        elif cfile.is_file():
            text = cfile.read_text(errors="replace")
            if "copyright-format/1.0" in text[:400]:
                for m in re.finditer(r"^License:\s*(\S.*)$", text, re.M):
                    name = m.group(1).strip()
                    if name not in found:
                        found.append(name)
        installed.append({"package": pkg_dir.name, "licenses": ", ".join(found[:6])})

pathlib.Path(sys.argv[3]).write_text(
    json.dumps({"sources": sources, "installed": installed}, indent=2, sort_keys=True) + "\n",
    encoding="utf-8",
)
PY
fi

epoch=$SOURCE_DATE_EPOCH
find "$root" -exec touch -h -d "@$epoch" {} +
unset SOURCE_DATE_EPOCH
mkdir -p "$(dirname "/out/$out")"
mksquashfs "$root" "/out/$out" -comp zstd -b 1M -Xcompression-level 19 -noappend -no-xattrs -all-root \
    -all-time "$epoch" -mkfs-time "$epoch" -no-progress -quiet
