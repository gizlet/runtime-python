# gizlet/runtime-python

Shared **Python 3.14 + Pygame CE 2.5.8** ARM64 runtime (`io.gizlet.runtime-python`) for Gizlet OS and PortMaster (`io.gizlet.runtime-pm`).

## Overview

- **Package**: Schema 3 `kind = "runtime"`, `runtime = 1`, `rootfs = "runtime.sqfs"`, `mount_names = ["python_3.11.squashfs", "python_3.12.squashfs", "python_3.13.squashfs", "python3.squashfs"]`.
- **ABI Alignment**: Built with **Bazel + `@gizlet_os`** inside Debian `forky` arm64 snapshot `20261208T000000Z` (matching `gizlet/os/runtime/packages.json`), compiling `pygame-ce 2.5.8` (with ARM64 NEON enabled) directly against Runtime 1's `SDL2 2.32.10` (`sdl2_sysroot`) plus `SDL2_image`, `SDL2_mixer`, `SDL2_ttf`, and `FreeType 2` from the pinned `forky` snapshot.
- **Lean & Relocatable**:
  - `bin/python3` is a relocatable wrapper (with `bin/python`, `bin/python3.11`, `bin/python3.12`, `bin/python3.13`, `bin/python3.14`, `bin/activate`, and `usr/bin/python{,3}` aliases) that resolves `PYTHONHOME`, `LD_LIBRARY_PATH`, `TZDIR`, and Runtime 1's `ld-linux-aarch64.so.1` from whichever directory `runtime.sqfs` is mounted at.
  - Python 3.14 stdlib is stripped of `test/`, docs, `idlelib/`, `tkinter/`, `turtledemo/`, `ensurepip/`, and test C extensions, with deterministic checked-hash bytecode (`__pycache__`) precompiled.
  - Zero duplicate `libc6`, `ld-linux-aarch64.so.1`, Mesa (`libEGL*`, `libGLES*`, `libgbm*`, `libdrm*`, `dri/*`), ALSA (`libasound*`), OpenSSL, or `libSDL2-2.0.so*` inside `runtime.sqfs`.
- **Non-root Compatible**: Verified under unprivileged UID `20001` with `NoNewPrivs=1` against a read-only non-standard mount path and the `Runtime 1` fixture.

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
