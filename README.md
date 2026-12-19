# gizlet/runtime-python

Shared **CPython 3.11.18 + Pygame CE 2.5.8** (`cp311` ABI) ARM64 runtime (`io.gizlet.runtime-python`) for Gizlet OS. Apps use it as a Schema 3 `runner` (via `bin/launch`). Existing `io.gizlet.runtime-pm` ports can also mount it.

Requires Gizlet OS 0.11.9 or later, whose Runtime 1 provides `libjpeg.so.62`, `libpng16.so.16` and `libfreetype.so.6`. Update the system runtime before installing it on an older card.

Invariants for contributors: [AGENTS.md](AGENTS.md). Cross-repo runtime contract: [runtimes.md](https://github.com/gizlet/skill/blob/main/skills/gizlet-dev/references/runtimes.md) and the [porting guide](https://github.com/gizlet/skill/blob/main/skills/gizlet-dev/references/porting.md).

## Direct Runner Usage

Python and Pygame games target `io.gizlet.runtime-python` directly in `gizlet.toml`:

```toml
[[packages]]
runner = "github.com/gizlet/runtime-python"
entry = "main.py"
args = ["--gptk=controls.gptk"]
```

- **Entry binary**: `bin/launch`, a static `aarch64-unknown-linux-musl` binary shipped next to `runtime.sqfs` in the `.gzl`.
- **Runner CLI**: `bin/launch run --dir=<dir> --entry=<relpath> --save=<save_dir> [--gptk=<relpath>] [-- [--gptk=<relpath>] <app_args...>]` (`=` and space-separated forms both work). `--entry` is a file (e.g. `main.py`) or a directory containing `__main__.py` (e.g. `.` or `game/`), and must stay inside `--dir`. Arguments after `--` (other than a leading `--gptk`) go to Python unchanged.
- **Execution**: the runner creates writable `home`, `tmp`, `cache`, `config`, `data` and `pycache` directories under `--save`, points `HOME`, `TMPDIR`, `XDG_*_HOME`, `PYTHONPYCACHEPREFIX` and related variables at them, sets the working directory to `--dir`, and starts `libexec/python3.11` through Runtime 1 with `sys.executable` set to the relocatable `bin/python3` wrapper, so `subprocess` and `multiprocessing` work.
- **`--gptk=<relpath>`**: starts Runtime 1's `gptokeyb2` with that mapping file alongside Python and stops it when Python exits.

The full flag, environment and Runtime 1 lookup rules are in [AGENTS.md](AGENTS.md#runner-contract).

### Legacy `runtime-pm` compatibility

`mount_names = ["python_3.11.squashfs", "python3.squashfs"]` is kept only so existing `io.gizlet.runtime-pm` ports keep working. `runtime-pm` is frozen. New ports must use the direct runner above, not `runtime-pm` (see the [porting guide](https://github.com/gizlet/skill/blob/main/skills/gizlet-dev/references/porting.md)).

## Overview

- **Package**: Schema 3 `kind = "runtime"`, `runtime = 1`, `entry = "bin/launch"`, `rootfs = "runtime.sqfs"`, `mount_names = ["python_3.11.squashfs", "python3.squashfs"]`.
- **ABI Alignment**: built with **Bazel + `@gizlet_os`** inside a Debian `forky` arm64 snapshot that follows gizlet/os `runtime/packages.json`. CPython `3.11.18` links Runtime 1's OpenSSL 3, zlib, bz2, sqlite3, expat, libffi and libedit. `pygame-ce 2.5.8` (`*.cpython-311-aarch64-linux-gnu.so`, ARM64 NEON enabled) links Runtime 1's `SDL2 2.32.10`, FreeType, libpng and libjpeg, plus the bundled `SDL2_image`, `SDL2_mixer` and `SDL2_ttf`.
- **Contents of `runtime.sqfs`**:
  - `bin/python3`: a relocatable wrapper (with `bin/python`, `bin/python3.11`, `bin/activate` and `usr/bin/python{,3,3.11}` aliases) that resolves `PYTHONHOME`, `PYTHONTZPATH`, `TZDIR`, `LD_LIBRARY_PATH` (Runtime 1 first) and Runtime 1's `ld-linux-aarch64.so.1` from wherever `runtime.sqfs` is mounted.
  - `libexec/python3.11` and the CPython 3.11 stdlib without `test/`, docs, `idlelib/`, `tkinter/`, `turtledemo/`, `ensurepip/` or test C extensions, with deterministic checked-hash bytecode (`__pycache__`) precompiled.
  - Pygame CE, the SDL2 add-ons and their non-Runtime-1 dependencies, and `share/zoneinfo`.
  - No libraries that Runtime 1 provides. The build fails if any are present ([AGENTS.md](AGENTS.md#invariants) has the list).
- **Non-root Compatible**: the smoke test runs as unprivileged UID `20001` with `NoNewPrivs=1` from a read-only non-standard mount path, with `/usr/share/zoneinfo` masked, against the Runtime 1 fixture.

## Local Build & Verification

```sh
./scripts/dev.sh build
./scripts/dev.sh test
./scripts/dev.sh package
./scripts/dev.sh smoke
./scripts/dev.sh sources
```

Or run the full CI pipeline:

```sh
./scripts/ci.sh
```
