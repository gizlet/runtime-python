# gizlet/runtime-python

Shared **CPython 3.11.18 + Pygame CE 2.5.8** (`cp311` ABI) ARM64 runtime (`io.gizlet.runtime-python`) for Gizlet OS and PortMaster (`io.gizlet.runtime-pm`).

This revision requires Runtime 1 from Gizlet OS v0.11.9 or later, providing `libjpeg.so.62`, `libpng16.so.16` and `libfreetype.so.6` ([Gizlet OS #217](https://github.com/gizlet/os/pull/217)). Update the system runtime before installing this revision on an older card. The ARM64 smoke test loads the shared libraries from the Runtime 1 fixture.

## Overview

- **Package**: Schema 3 `kind = "runtime"`, `runtime = 1`, `rootfs = "runtime.sqfs"`, `mount_names = ["python_3.11.squashfs", "python3.squashfs"]`.
- **ABI Alignment**: Built with **Bazel + `@gizlet_os`** inside Debian `forky` arm64 snapshot `20261208T000000Z` (matching `gizlet/os/runtime/packages.json`), compiling CPython `3.11.18` (using Runtime 1 OpenSSL 3, zlib, bz2, sqlite3, expat, libffi, and libedit) and `pygame-ce 2.5.8` (`*.cpython-311-aarch64-linux-gnu.so`, ARM64 NEON enabled) directly against Runtime 1's `SDL2 2.32.10` (`sdl2_sysroot`) plus `SDL2_image`, `SDL2_mixer`, `SDL2_ttf`, and the system FreeType 2, PNG and JPEG libraries from the pinned `forky` snapshot.
- **Lean & Relocatable**:
  - `bin/python3` is a relocatable wrapper (with `bin/python`, `bin/python3.11`, `bin/activate`, and `usr/bin/python{,3,3.11}` aliases) that resolves `PYTHONHOME`, `PYTHONTZPATH`, `TZDIR`, `LD_LIBRARY_PATH` (Runtime 1 first), and Runtime 1's `ld-linux-aarch64.so.1` from whichever directory `runtime.sqfs` is mounted at.
  - CPython 3.11 stdlib is stripped of `test/`, docs, `idlelib/`, `tkinter/`, `turtledemo/`, `ensurepip/`, and test C extensions, with deterministic checked-hash CPython 3.11 bytecode (`__pycache__`) precompiled.
  - Zero duplicate `libc6`, `ld-linux-aarch64.so.1`, Mesa (`libEGL*`, `libGLES*`, `libgbm*`, `libdrm*`, `dri/*`), ALSA (`libasound*`), OpenSSL, `libedit`, or `libSDL2-2.0.so*` inside `runtime.sqfs`.
- **Non-root Compatible**: Verified under unprivileged UID `20001` with `NoNewPrivs=1` against a read-only non-standard mount path, masked `/usr/share/zoneinfo`, and the `Runtime 1` fixture.

## Local Build & Verification

```sh
./scripts/dev.sh test
./scripts/dev.sh package
./scripts/dev.sh smoke
./scripts/dev.sh sources
```

Or run the full CI pipeline:

```sh
./scripts/ci.sh
```
