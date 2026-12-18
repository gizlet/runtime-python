#!/bin/bash
# Smoke verification for io.gizlet.runtime-python (CPython 3.11.18 + Pygame CE 2.5.8)
# inside the forky VM/namespace:
#   1. Unpacks runtime.sqfs to a non-standard read-only mount path (with spaces).
#   2. Asserts zero duplicate libc6 / Mesa / ALSA / SDL2 libraries, zero absolute symlinks,
#      and zero RPATH/RUNPATH across all ELF binaries and extensions.
#   3. Unpacks Runtime 1 fixture and verifies ld-linux-aarch64.so.1 --list has 0 missing deps
#      across libexec/python3.11, lib/*.so*, lib-dynload/*.so, and pygame/**/*.so.
#   4. Runs comprehensive verification under unprivileged UID 20001 / GID 20001 with
#      NoNewPrivs=1 against the read-only non-standard mount path and Runtime 1 fixture:
#        - python3/python/python3.11 --version, -I isolated mode, polluted PYTHONHOME override
#        - bin/activate sourcing (including PYTHONTZPATH)
#        - zoneinfo lookup with /usr/share/zoneinfo masked out in a private mount namespace
#          (proving PYTHONTZPATH reads bundled $rootfs/share/zoneinfo without system tzdata)
#        - LD_BIND_NOW=1 + RTLD_NOW symbol resolution across all stdlib & cp311 pygame C
#          extensions and libSDL2_{image,mixer,ttf}
#        - SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy pygame.init(), display, surface/draw,
#          PNG/BMP image save+load, SDL2_ttf & freetype font rendering, SDL2_mixer audio,
#          subprocess [sys.executable, ...], and clean shutdown with zero orphan processes.
set -eu

sqfs=$1
rt1_tar=$2
launch_bin=${3:?usage: smoke_python.sh RUNTIME_SQFS RUNTIME1_TAR LAUNCH_BIN}

work=$(mktemp -d)
trap 'chmod -R u+w "$work" 2>/dev/null || true; rm -rf "$work"' EXIT
chmod 0755 "$work"

# Deliberately use a non-standard mount path containing a space to prove full relocatability.
rootfs="$work/custom mnt/py-runtime-root"
rt1="$work/rt1"
mkdir -p "$work/custom mnt" "$rt1"
chmod 0755 "$work/custom mnt" "$rt1"

unsquashfs -q -d "$rootfs" "$sqfs"
tar -xzf "$rt1_tar" -C "$rt1"

# 1. Assert zero forbidden Runtime 1 system libraries in runtime.sqfs.
forbidden=$(find "$rootfs" \( \( -type f -o -type l \) \( \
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
\) \) -o -type d -name 'dri' -o -type d -name 'gconv' -o -type d -name 'alsa-lib')
[ -z "$forbidden" ] || { echo "FAIL: forbidden system libraries in runtime.sqfs: $forbidden" >&2; exit 1; }

abs_links=$(find "$rootfs" -type l -lname '/*')
[ -z "$abs_links" ] || { echo "FAIL: absolute symlinks in runtime.sqfs: $abs_links" >&2; exit 1; }

# Assert stripped stdlib directories are absent.
for bloat in \
    lib/python3.11/test \
    lib/python3.11/idlelib \
    lib/python3.11/tkinter \
    lib/python3.11/turtledemo \
    lib/python3.11/ensurepip \
    lib/python3.11/pydoc_data; do
    [ ! -e "$rootfs/$bloat" ] || { echo "FAIL: unexpected bloat $bloat in runtime.sqfs" >&2; exit 1; }
done

# Assert expected entrypoints, cp311 extensions, and notices exist.
for req in \
    bin/python3 \
    bin/python \
    bin/python3.11 \
    bin/activate \
    libexec/python3.11 \
    usr/bin/python3 \
    usr/bin/python \
    usr/bin/python3.11 \
    lib/libSDL2_image-2.0.so.0 \
    lib/libSDL2_mixer-2.0.so.0 \
    lib/libSDL2_ttf-2.0.so.0 \
    lib/python3.11/site-packages/pygame/__init__.py \
    lib/python3.11/site-packages/pygame/base.cpython-311-aarch64-linux-gnu.so \
    lib/python3.11/site-packages/pygame/freesansbold.ttf \
    share/zoneinfo/Asia/Shanghai \
    share/doc/python3.11/copyright \
    share/doc/pygame-ce/copyright \
    share/doc/runtime-python/copyright \
    share/doc/libncursesw6/copyright; do
    [ -e "$rootfs/$req" ] || { echo "FAIL: missing $req in runtime.sqfs" >&2; exit 1; }
done

# 2. Check dynamic library resolution across binary, lib/*.so*, lib-dynload/*.so, and pygame/**/*.so.
echo "=== Checking dynamic dependencies against Runtime 1 fixture ==="
ld_lib_path="$rt1/lib:$rootfs/lib"
for pair in \
    libSDL2_image-2.0.so.0:libjpeg.so.62 \
    libSDL2_image-2.0.so.0:libpng16.so.16 \
    libSDL2_ttf-2.0.so.0:libfreetype.so.6; do
    addon=${pair%:*}
    dependency=${pair#*:}
    resolved=$("$rt1/lib/ld-linux-aarch64.so.1" --inhibit-cache --library-path "$ld_lib_path" --list "$rootfs/lib/$addon")
    grep -Fq "$dependency => $rt1/lib/$dependency " <<< "$resolved" || {
        echo "FAIL: $addon did not load $dependency from Runtime 1" >&2
        exit 1
    }
done
checked_elfs=0
while IFS= read -r -d '' elf; do
    checked_elfs=$((checked_elfs + 1))
    ld_out=$("$rt1/lib/ld-linux-aarch64.so.1" --library-path "$ld_lib_path" --list "$elf" 2>&1) || {
        echo "FAIL: ld.so --list failed on $elf:" >&2
        echo "$ld_out" >&2
        exit 1
    }
    if printf '%s\n' "$ld_out" | grep -q 'not found'; then
        echo "FAIL: unresolved shared library in $elf:" >&2
        echo "$ld_out" >&2
        exit 1
    fi
    if readelf -dW "$elf" | grep -qE '\((RPATH|RUNPATH)\)'; then
        echo "FAIL: unexpected RPATH/RUNPATH in $elf" >&2
        exit 1
    fi
done < <(find "$rootfs/libexec" "$rootfs/lib" -type f \( -path "$rootfs/libexec/*" -o -name '*.so' -o -name '*.so.*' \) -print0 | sort -z)
echo "Verified $checked_elfs ELF binaries/extensions with 0 missing shared libraries."
[ "$checked_elfs" -ge 50 ] || { echo "FAIL: unexpectedly few ELF files ($checked_elfs)" >&2; exit 1; }

# 3. Make unpacked runtime.sqfs and Runtime 1 fixture read-only & root-owned, and prepare UID 20001 workspace.
chmod -R a-w "$rootfs" "$rt1"
u_home="$work/user20001"
mkdir -p "$u_home/.config" "$u_home/.local/share" "$u_home/cache/mesa" "$u_home/tmp"
chown -R 20001:20001 "$u_home"
chmod 0700 "$u_home"

run_unpriv() {
    setpriv --reuid=20001 --regid=20001 --clear-groups --no-new-privs \
        env -i \
            PATH=/usr/bin:/bin \
            HOME="$u_home" \
            TMPDIR="$u_home/tmp" \
            XDG_CONFIG_HOME="$u_home/.config" \
            XDG_DATA_HOME="$u_home/.local/share" \
            XDG_CACHE_HOME="$u_home/cache" \
            MESA_SHADER_CACHE_DIR="$u_home/cache/mesa" \
            __EGL_VENDOR_LIBRARY_DIRS="$rt1/share/glvnd/egl_vendor.d" \
            LIBGL_DRIVERS_PATH="$rt1/lib/dri" \
            GBM_BACKENDS_PATH="$rt1/lib/gbm" \
            ALSA_CONFIG_DIR="$rt1/share/alsa" \
            ALSA_CONFIG_PATH="$rt1/share/alsa/alsa.conf" \
            GIZLET_RUNTIME_1="$rt1" \
            SDL_VIDEODRIVER=dummy \
            SDL_AUDIODRIVER=dummy \
            LD_BIND_NOW=1 \
            "$@"
}

echo "=== Running non-root UID 20001 smoke checks from non-standard read-only mount ==="

# 4a. Check python3 --version and all symlink aliases (without caller setting PYTHONHOME or LD_LIBRARY_PATH!).
for bin_alias in bin/python3 bin/python bin/python3.11 usr/bin/python3 usr/bin/python usr/bin/python3.11; do
    ver=$(run_unpriv "$rootfs/$bin_alias" --version)
    echo "  $bin_alias -> $ver"
    printf '%s\n' "$ver" | grep -q '^Python 3\.11\.18$'
done

# 4b. Check isolated mode (-I), stdin 0-arg execution, and polluted PYTHONHOME override.
iso_ver=$(run_unpriv "$rootfs/bin/python3" -I --version)
printf '%s\n' "$iso_ver" | grep -q '^Python 3\.11\.18$'
stdin_out=$(printf 'print("STDIN_OK")\n' | run_unpriv "$rootfs/bin/python3")
[ "$stdin_out" = "STDIN_OK" ] || { echo "FAIL: stdin execution returned '$stdin_out'" >&2; exit 1; }
override_prefix=$(run_unpriv env PYTHONHOME=/usr "$rootfs/bin/python3" -c 'import sys; print(sys.prefix)')
[ "$override_prefix" = "$rootfs" ] || { echo "FAIL: PYTHONHOME=/usr was not overridden (got '$override_prefix')" >&2; exit 1; }

# 4c. Check bin/activate sourcing in bash.
act_out=$(run_unpriv /bin/bash -eu -c '
    source "$1/bin/activate"
    python3 --version
    python -c "import os, sys, zoneinfo; assert sys.prefix == \"$1\", sys.prefix; assert zoneinfo.TZPATH == (os.path.join(\"$1\", \"share/zoneinfo\"),), zoneinfo.TZPATH; print(\"ACTIVATE_OK\")"
    deactivate
' _ "$rootfs")
echo "$act_out"
printf '%s\n' "$act_out" | grep -q 'ACTIVATE_OK'

# 4d. Verify zoneinfo reads bundled $rootfs/share/zoneinfo even when system /usr/share/zoneinfo is empty.
tz_out=$(unshare -m /bin/bash -eu -c '
    if [ -d /usr/share/zoneinfo ]; then
        mount -t tmpfs -o mode=0755,size=1m tmpfs /usr/share/zoneinfo
    fi
    setpriv --reuid=20001 --regid=20001 --clear-groups --no-new-privs \
        env -i PATH=/usr/bin:/bin HOME="$3" GIZLET_RUNTIME_1="$2" \
        "$1/bin/python3" -c "
import os, pathlib, zoneinfo
assert not any(pathlib.Path(\"/usr/share/zoneinfo\").iterdir()) if pathlib.Path(\"/usr/share/zoneinfo\").is_dir() else True
assert zoneinfo.TZPATH == (os.path.join(\"$1\", \"share/zoneinfo\"),), zoneinfo.TZPATH
tz = zoneinfo.ZoneInfo(\"Asia/Shanghai\")
assert tz.key == \"Asia/Shanghai\"
assert zoneinfo.ZoneInfo(\"UTC\").key == \"UTC\"
print(\"ZONEINFO_BUNDLED_OK\")
"
' _ "$rootfs" "$rt1" "$u_home")
echo "$tz_out"
printf '%s\n' "$tz_out" | grep -q 'ZONEINFO_BUNDLED_OK'

# 4e. Comprehensive CPython 3.11 + Pygame CE + RTLD_NOW symbol & functional verification under UID 20001 + NoNewPrivs=1.
run_unpriv "$rootfs/bin/python3" - "$rootfs" "$u_home/tmp" <<'PY'
import ctypes
import importlib
import importlib.metadata
import io
import os
import pathlib
import struct
import subprocess
import sys
import sysconfig
import wave

rootfs = pathlib.Path(sys.argv[1]).resolve()
tmpdir = pathlib.Path(sys.argv[2])

# Verify CPython 3.11 ABI, non-root UID 20001, and NoNewPrivs=1.
assert sys.version_info[:2] == (3, 11), f"expected Python 3.11, got {sys.version_info}"
assert sysconfig.get_config_var("EXT_SUFFIX") == ".cpython-311-aarch64-linux-gnu.so", sysconfig.get_config_var("EXT_SUFFIX")
assert os.getuid() == 20001, f"expected uid 20001, got {os.getuid()}"
assert os.getgid() == 20001, f"expected gid 20001, got {os.getgid()}"
status = pathlib.Path("/proc/self/status").read_text()
assert "NoNewPrivs:\t1" in status, f"expected NoNewPrivs: 1 in /proc/self/status"

# Verify relocatability: sys.prefix and sys.executable point into our non-standard mount path.
assert pathlib.Path(sys.prefix).resolve() == rootfs, f"sys.prefix={sys.prefix} != {rootfs}"
assert pathlib.Path(sys.executable).resolve() == (rootfs / "bin/python3").resolve(), f"sys.executable={sys.executable}"

# Verify read-only mount prevents writes into runtime rootfs.
try:
    (rootfs / "should_fail").write_text("x")
    raise AssertionError("runtime rootfs unexpectedly writable by UID 20001")
except PermissionError:
    pass

# Force immediate symbol binding (RTLD_NOW) so ANY missing dynamic symbol fails at import/dlopen!
sys.setdlopenflags(os.RTLD_NOW)

# Verify Runtime 1 SDL2 and bundled SDL2 extension libraries resolve 100% of symbols with RTLD_NOW.
for libname in (
    "libSDL2-2.0.so.0",
    "libSDL2_image-2.0.so.0",
    "libSDL2_mixer-2.0.so.0",
    "libSDL2_ttf-2.0.so.0",
):
    ctypes.CDLL(libname, mode=os.RTLD_NOW)

# Verify stdlib C extensions resolve cleanly with RTLD_NOW.
stdlib_mods = [
    "_asyncio", "_bz2", "_ctypes", "_curses", "_curses_panel",
    "_decimal", "_hashlib", "_lzma", "_multiprocessing", "_queue",
    "_sqlite3", "_ssl", "_uuid", "_zoneinfo", "mmap",
    "pyexpat", "readline", "resource", "termios", "zlib",
    "json", "sqlite3", "ssl", "urllib.parse", "zoneinfo",
]
for mod in stdlib_mods:
    importlib.import_module(mod)

# Verify zoneinfo TZPATH points strictly to the bundled share/zoneinfo.
import zoneinfo
assert zoneinfo.TZPATH == (str(rootfs / "share/zoneinfo"),), zoneinfo.TZPATH
assert zoneinfo.ZoneInfo("UTC").key == "UTC"
assert zoneinfo.ZoneInfo("Asia/Shanghai").key == "Asia/Shanghai"

# Verify EVERY compiled cp311 .so extension under pygame/ imports cleanly with RTLD_NOW!
import pygame
pg_root = pathlib.Path(pygame.__file__).resolve().parent
assert str(pg_root).startswith(str(rootfs)), f"pygame loaded from outside mount: {pg_root}"
assert importlib.metadata.version("pygame-ce") == "2.5.8"

pg_sos = sorted(pg_root.rglob("*.so"))
assert len(pg_sos) >= 20, f"expected >=20 pygame C extensions, found {len(pg_sos)}"
for so in pg_sos:
    assert so.name.endswith(".cpython-311-aarch64-linux-gnu.so"), f"unexpected ABI tag on {so.name}"
    rel = so.relative_to(pg_root)
    mod_parts = ["pygame"] + list(rel.parts[:-1]) + [rel.name.split(".")[0]]
    mod_name = ".".join(mod_parts)
    importlib.import_module(mod_name)
print(f"Imported all {len(pg_sos)} cp311 pygame C extensions with RTLD_NOW (0 unresolved symbols).")

# Full Pygame end-to-end smoke test under dummy video + dummy audio.
passed, failed = pygame.init()
assert failed == 0, f"pygame.init() had {failed} failed modules (passed={passed})"
sdl_ver = pygame.get_sdl_version()
assert sdl_ver == (2, 32, 10), f"expected Runtime 1 SDL2 (2, 32, 10), got {sdl_ver}"
assert pygame.image.get_extended(), "SDL2_image extended formats not enabled"

screen = pygame.display.set_mode((320, 240))
screen.fill((16, 32, 48))
pygame.draw.rect(screen, (255, 128, 0), pygame.Rect(10, 20, 100, 80))
scaled = pygame.transform.smoothscale(screen, (160, 120))
assert scaled.get_size() == (160, 120)

# Test SDL2_image save + load (PNG and BMP).
for ext in ("png", "bmp"):
    img_path = tmpdir / f"smoke.{ext}"
    pygame.image.save(screen, str(img_path))
    loaded = pygame.image.load(str(img_path))
    assert loaded.get_size() == (320, 240)
    assert loaded.get_at((15, 25))[:3] == (255, 128, 0)

# Test SDL2_ttf (bundled freesansbold.ttf) and pygame.freetype.
font = pygame.font.Font(None, 24)
text_surf = font.render("Gizlet OS", True, (255, 255, 255))
assert text_surf.get_width() > 0 and text_surf.get_height() > 0

import pygame.freetype
ft_font = pygame.freetype.Font(None, 20)
ft_surf, ft_rect = ft_font.render("Python 3.11", (255, 255, 255))
assert ft_rect.width > 0 and ft_rect.height > 0

# Test SDL2_mixer with an in-memory WAV sample.
pygame.mixer.init(frequency=22050, size=-16, channels=1, buffer=512)
buf = io.BytesIO()
with wave.open(buf, "wb") as wf:
    wf.setnchannels(1)
    wf.setsampwidth(2)
    wf.setframerate(22050)
    wf.writeframes(struct.pack("<" + "h" * 256, *([0] * 256)))
buf.seek(0)
snd = pygame.mixer.Sound(file=buf)
assert snd.get_length() > 0
ch = snd.play()
if ch is not None:
    ch.stop()
pygame.mixer.quit()

# Verify subprocess re-invocation via sys.executable works cleanly.
sub = subprocess.run(
    [sys.executable, "-c", "import pygame; print('SUBPROC_OK', pygame.ver)"],
    capture_output=True,
    text=True,
    check=True,
)
assert "SUBPROC_OK" in sub.stdout, sub.stdout

pygame.quit()
print(f"PYGAME_SMOKE_OK: Python {sys.version.split()[0]}, pygame-ce {pygame.ver}, SDL {sdl_ver}, uid={os.getuid()}")
PY

# 4f. Verify Schema 3 bin/launch runner through both gizlet-run and ld.so fallback paths.
echo "=== Running Schema 3 bin/launch runner checks (gizlet-run and ld.so fallback) ==="
pkg_dir="$work/runner pkg"
mkdir -p "$pkg_dir/bin"
install -m 0555 "$launch_bin" "$pkg_dir/bin/launch"
chmod 0555 "$pkg_dir" "$pkg_dir/bin"

ro_app="$work/ro-app"
mkdir -p "$ro_app"
cat > "$ro_app/helper.py" <<'PY'
VALUE = "helper-ok"
PY
cat > "$ro_app/main.py" <<'PY'
import os
import pathlib
import subprocess
import sys

expected_wrapper = os.environ["EXPECTED_WRAPPER"]
expected_root = str(pathlib.Path(expected_wrapper).parent.parent)
save_dir = pathlib.Path(os.environ["EXPECTED_SAVE"]).resolve()
app_dir = pathlib.Path(os.environ["EXPECTED_APP"]).resolve()

assert os.getuid() == 20001, f"expected uid 20001, got {os.getuid()}"
assert "NoNewPrivs:\t1" in pathlib.Path("/proc/self/status").read_text(), "expected NoNewPrivs: 1"
assert sys.argv[1:] == ["--smoke-arg", "with space"], f"unexpected argv: {sys.argv}"
assert pathlib.Path.cwd().resolve() == app_dir, f"cwd={pathlib.Path.cwd()} != {app_dir}"
assert os.environ.get("PYTHONHOME") == expected_root, f"PYTHONHOME={os.environ.get('PYTHONHOME')!r}"
assert sys.executable == expected_wrapper, f"sys.executable={sys.executable!r} != {expected_wrapper!r}"

expected_pycache = save_dir / "pycache"
assert os.environ.get("PYTHONPYCACHEPREFIX") == str(expected_pycache), (
    f"PYTHONPYCACHEPREFIX={os.environ.get('PYTHONPYCACHEPREFIX')!r} != {str(expected_pycache)!r}"
)

import helper  # noqa: E402
assert helper.VALUE == "helper-ok"
pycs = list(expected_pycache.rglob("helper.cpython-311.pyc"))
assert pycs, f"expected helper.cpython-311.pyc under {expected_pycache}"
app_entries = sorted(p.relative_to(app_dir).as_posix() for p in app_dir.rglob("*"))
assert app_entries == ["helper.py", "main.py"], f"unexpected files in read-only app: {app_entries}"

child_code = """
import os, pathlib, sys
import pygame
expected_wrapper = os.environ["EXPECTED_WRAPPER"]
rt1_lib = pathlib.Path(os.environ["EXPECTED_RT1_LIB"]).resolve()
assert sys.executable == expected_wrapper, f"child sys.executable={sys.executable!r} != {expected_wrapper!r}"
maps = pathlib.Path("/proc/self/maps").read_text().splitlines()
mapped = {parts[5].strip() for line in maps if len(parts := line.split(None, 5)) == 6}
expected_ld = str((rt1_lib / "ld-linux-aarch64.so.1").resolve())
expected_libc = str((rt1_lib / "libc.so.6").resolve())
assert expected_ld in mapped, f"missing {expected_ld} in {sorted(p for p in mapped if 'ld-linux' in p)}"
assert expected_libc in mapped, f"missing {expected_libc} in {sorted(p for p in mapped if 'libc.so' in p)}"
host_libs = [p for p in mapped if p.startswith(("/lib/", "/usr/lib/")) and os.path.basename(p) in ("ld-linux-aarch64.so.1", "libc.so.6")]
assert not host_libs, f"host glibc mapped in child: {host_libs}"
print(f"CHILD_OK:{sys.executable}:{pygame.ver}")
"""
child_env = {k: v for k, v in os.environ.items() if k != "LD_LIBRARY_PATH"}
try:
    sub = subprocess.run(
        [sys.executable, "-c", child_code],
        env=child_env,
        capture_output=True,
        text=True,
        check=True,
    )
except subprocess.CalledProcessError as exc:
    raise AssertionError(
        f"child exited {exc.returncode}\nstdout:\n{exc.stdout}\nstderr:\n{exc.stderr}"
    ) from exc
assert f"CHILD_OK:{expected_wrapper}:" in sub.stdout, (sub.stdout, sub.stderr)
print(f"RUNNER_OK:{os.environ['RUNNER_MODE']}:{sub.stdout.strip()}")
PY
chmod 0444 "$ro_app/helper.py" "$ro_app/main.py"
chmod 0555 "$ro_app"

rt1_with_run="$work/rt1-with-run"
mkdir -p "$rt1_with_run/bin"
for item in "$rt1"/*; do
    ln -s "$item" "$rt1_with_run/$(basename "$item")"
done
cat > "$rt1_with_run/bin/gizlet-run" <<'EOF'
#!/bin/sh
set -eu
rt1=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
if [ -n "${GIZLET_RUN_MARKER:-}" ]; then
    printf '%s\n' "$@" > "$GIZLET_RUN_MARKER"
fi
exec "$rt1/lib/ld-linux-aarch64.so.1" --library-path "$rt1/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" "$@"
EOF
chmod 0555 "$rt1_with_run/bin/gizlet-run" "$rt1_with_run/bin" "$rt1_with_run"

expected_wrapper="$(readlink -f "$rootfs")/bin/python3"
mkdir -p "$u_home/runner-saves"
chown 20001:20001 "$u_home/runner-saves"

run_launch_mode() {
    mode=$1
    rt1_arg=$2
    marker=$3
    save_dir="$u_home/runner-saves/$mode"
    setpriv --reuid=20001 --regid=20001 --clear-groups --no-new-privs \
        env -i \
            PATH=/usr/bin:/bin \
            GIZLET_RUNNER_ROOT="$rootfs" \
            GIZLET_RUNTIME_1="$rt1_arg" \
            GIZLET_RUN_MARKER="$marker" \
            PYTHONHOME=/usr \
            SDL_VIDEODRIVER=dummy \
            SDL_AUDIODRIVER=dummy \
            LD_BIND_NOW=1 \
            RUNNER_MODE="$mode" \
            EXPECTED_WRAPPER="$expected_wrapper" \
            EXPECTED_SAVE="$save_dir" \
            EXPECTED_APP="$ro_app" \
            EXPECTED_RT1_LIB="$rt1/lib" \
            "$pkg_dir/bin/launch" run --dir="$ro_app" --entry=main.py --save="$save_dir" -- --smoke-arg "with space"
}

gizlet_marker="$u_home/runner-saves/gizlet-run.marker"
run_launch_mode "gizlet-run" "$rt1_with_run" "$gizlet_marker"
[ -s "$gizlet_marker" ] || { echo "FAIL: gizlet-run marker was not written" >&2; exit 1; }
expected_head=$(printf '%s\n%s\n%s' "--argv0" "$expected_wrapper" "$(readlink -f "$rootfs")/libexec/python3.11")
actual_head=$(head -n 3 "$gizlet_marker")
[ "$actual_head" = "$expected_head" ] || {
    echo "FAIL: unexpected gizlet-run leading args:" >&2
    cat "$gizlet_marker" >&2
    exit 1
}

run_launch_mode "ldso-fallback" "$rt1" ""

# 5. Assert zero orphan processes owned by UID 20001 remain after exit.
orphans=$(awk '/^Uid:/ { if ($2 == 20001) print FILENAME }' /proc/[0-9]*/status 2>/dev/null || true)
[ -z "$orphans" ] || { echo "FAIL: orphan UID 20001 processes remain after exit: $orphans" >&2; exit 1; }

echo "smoke_python.sh: all checks passed"
