# gizlet/runtime-python

Shared **CPython 3.11.18 + Pygame CE 2.5.8** (`cp311` ABI) ARM64 runtime (`io.gizlet.runtime-python`) for Gizlet OS — usable directly as a Schema 3 `runner` (via `bin/launch`) or mounted as a shared runtime for legacy PortMaster (`io.gizlet.runtime-pm`) ports.

This revision requires Runtime 1 from Gizlet OS v0.11.9 or later, providing `libjpeg.so.62`, `libpng16.so.16` and `libfreetype.so.6` ([Gizlet OS #217](https://github.com/gizlet/os/pull/217)). Update the system runtime before installing this revision on an older card. The ARM64 smoke test loads the shared libraries from the Runtime 1 fixture.

## Direct Runner Usage

Python and Pygame games can target `io.gizlet.runtime-python` directly in `gizlet.toml` without `runtime-pm`:

```toml
[[packages]]
runner = "github.com/gizlet/runtime-python"
entry = "main.py"
args = ["--gptk=controls.gptk"]
```

- **Entry binary**: `bin/launch` (static `aarch64-unknown-linux-musl` binary placed alongside `runtime.sqfs` inside the `.gzl`).
- **Runner protocol**: `bin/launch run --dir=<dir> --entry=<relpath> --save=<save_dir> [-- [--gptk=<relpath>] <app_args...>]` (both `=` and space-separated forms are supported). `--entry` may be a regular file (e.g. `main.py`) or a directory (e.g. `.` or `game/` containing `__main__.py`), canonicalized strictly under `--dir`. `--gptk` is accepted before `--` and as a leading option after `--` (stopping at a second `--` or the first unrecognized argument, forwarding all trailing arguments verbatim after the resolved entry to Python).
- **Runtime execution & environment**: Creates writable `home`, `tmp`, `cache`, `cache/mesa`, `config`, `data`, and `pycache` directories under canonical `--save`; sets `HOME`, `TMPDIR`, `XDG_*_HOME`, `MESA_SHADER_CACHE_DIR`, `PYTHONPYCACHEPREFIX`, `GIZLET_SAVE_DIR`, `GIZLET_RUNTIME_1`, `PYTHONHOME` (overwriting any caller value), and `PYTHONTZPATH` / `TZDIR` (when `<runner_root>/share/zoneinfo` exists and they are unset/empty); prepends `<runner_root>/lib` to `LD_LIBRARY_PATH` when present; sets `cwd` to canonical `--dir`; and launches `<runner_root>/libexec/python3.11` with `--argv0 <runner_root>/bin/python3` (so `sys.executable` preserves the relocatable wrapper for `subprocess` and `multiprocessing`) via Runtime 1 `bin/gizlet-run` (falling back to `lib/ld-linux-aarch64.so.1 --library-path <rt1>/lib:<runner_root>/lib[:<existing>] --argv0 <runner_root>/bin/python3` with `OPENSSL_MODULES` when present and unset).
- **`--gptk=<relpath>`**: Optionally spawns Runtime 1's `bin/gptokeyb2 python3.11 -c <file>` (resolving `<relpath>` inside `--dir`, or `GIZLET_APP_DIR` if separate, and preloading `lib/libinterpose.aarch64.so` on `gptokeyb2` only), forwarding `SIGTERM`/`SIGINT`/`SIGHUP` and cleanly terminating `gptokeyb2` (`SIGTERM`, up to 1s poll, then `SIGKILL`) when Python exits.
- **Legacy PortMaster compatibility**: `mount_names` (`python_3.11.squashfs`, `python3.squashfs`) and `runtime.sqfs` contents remain unchanged for `io.gizlet.runtime-pm` ports.

## Overview

- **Package**: Schema 3 `kind = "runtime"`, `runtime = 1`, `entry = "bin/launch"`, `rootfs = "runtime.sqfs"`, `mount_names = ["python_3.11.squashfs", "python3.squashfs"]`.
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
