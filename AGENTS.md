# runtime-python

`io.gizlet.runtime-python`: CPython 3.11 + Pygame CE (ARM64, `cp311`) as a Schema 3 `kind = "runtime"` package (`runtime = 1`, `rootfs = "runtime.sqfs"`). `gizlet.toml` sets `entry = "bin/launch"` (a static `aarch64-unknown-linux-musl` Rust runner shipped beside `runtime.sqfs`) and `mount_names = ["python_3.11.squashfs", "python3.squashfs"]`, so `io.gizlet.runtime-pm` ports can still mount it; keep the `runtime.sqfs` layout (`bin/python3` relocatable wrapper, `libexec/python3.11`) working for both. Details in [README.md](README.md).

## Runner contract
`bin/launch run --dir=<dir> --entry=<relpath> --save=<save_dir> [--gptk=<relpath>] [-- [--gptk=<relpath>] <app_args...>]` (`src/cli.rs` `USAGE`; `=` and space forms both parse).
- `--dir` falls back to `GIZLET_PAYLOAD_ROOT`, then `GIZLET_APP_DIR`; `--save` falls back to `GIZLET_SAVE_DIR`.
- `--entry`: relative POSIX path (no `..`, `:`, `\` or empty segments, and no `.` segment except a bare `.`) to a file or a `__main__.py` directory; it must canonicalize inside `--dir`, and symlinks that escape are rejected.
- `--gptk`: also accepted as a leading option after `--`, up to a second `--` (which is dropped) or the first other argument; everything after that goes to Python unchanged. The file is resolved in `--dir`, falling back to `GIZLET_APP_DIR`. Runs Runtime 1 `bin/gptokeyb2 python3.11 -c <file>`, with `lib/libinterpose.aarch64.so` in its `LD_PRELOAD` only. The runner forwards `SIGTERM`/`SIGINT`/`SIGHUP` and, when Python exits, stops gptokeyb2 with `SIGTERM`, then `SIGKILL` after 1 s. Without `--gptk`, the runner `exec`s Python directly.
- Runs `<runner_root>/libexec/python3.11 <entry> <args>` with `--argv0 <runner_root>/bin/python3` so `sys.executable` is the wrapper. It goes through Runtime 1 `bin/gizlet-run`, falling back to `lib/ld-linux-aarch64.so.1 --library-path <rt1>/lib:<runner_root>/lib[:$LD_LIBRARY_PATH]`, which also sets `OPENSSL_MODULES=<rt1>/lib/ossl-modules` if that path exists and the variable is unset. The working directory is the canonical `--dir`.
- `<runner_root>` comes from `GIZLET_RUNNER_ROOT`, falling back to the directory above `bin/launch`.
- Runtime 1 comes from `$GIZLET_RUNTIME_1` exactly as given. Without it, the runner probes `/run/gizlet-ota-runtime`, `/data/device/runtime/1-current`, `/data/device/runtime/1` (default) for `bin/gizlet-run` or the loader.
- Creates `home tmp cache cache/mesa config data pycache` under the canonical `--save`.
- Sets `HOME`, `TMPDIR`, `XDG_{CACHE,CONFIG,DATA}_HOME`, `MESA_SHADER_CACHE_DIR`, `PYTHONPYCACHEPREFIX`, `GIZLET_SAVE_DIR`, `GIZLET_RUNTIME_1`, `GIZLET_RUNNER_ROOT` and `PYTHONHOME`, overriding any existing values.
- Sets only when unset: `GIZLET_APP_DIR`, plus `PYTHONTZPATH`/`TZDIR` (if `share/zoneinfo` exists).
- Prepends `<runner_root>/lib` to `LD_LIBRARY_PATH` if that directory exists.

## Invariants
- **Runtime 1 sharing:** libraries are linked against Runtime 1 and never bundled. `engine/package_python.sh` step 8 and `engine/smoke_python.sh` step 1 fail the build on these:
  - glibc and its libraries, including `ld-linux-aarch64.so*`, `libstdc++`, `libgcc_s`
  - Mesa/GLVND/libdrm/LLVM
  - ALSA (`libasound*`, `alsa-lib/`)
  - `libSDL2.so*`/`libSDL2-2.0.so*`/SDL3
  - OpenSSL
  - zlib/bz2/zstd, sqlite3, expat, libffi, libedit
  - libpng16, freetype, libjpeg
  - `dri/`, `gconv/` directories

  Only the SDL2 add-ons (`SDL2_image`, `SDL2_mixer`, `SDL2_ttf`) ship in `runtime.sqfs`. A newly needed system library goes into Runtime 1 ([gizlet/os runtime/README.md](https://github.com/gizlet/os/blob/main/runtime/README.md)); this repo does not ship it.
- **Non-root, no orphans:** the smoke test runs both `bin/python3` and `bin/launch` (in both `gizlet-run` and ld.so modes) as UID/GID 20001 with `NoNewPrivs=1` from a read-only, root-owned mount. It fails if any UID 20001 process remains afterwards. The runner itself does nothing privileged: no namespaces, no `/dev/uinput`, no `CAP_SYS_ADMIN`.
- **Debian pins:** the snapshots in `debian/{forky-build,forky-runtime,runtime1}/packages.json` must match gizlet/os `runtime/packages.json`. Update them together with `scripts/update_lock.py`. `debian/bookworm` is only the build VM.
- **Build:** use only Bazel (`MODULE.bazel` → `gizlet_os`; `debian_rootfs` and `krun_action` from `@gizlet_os`). The build is the same on macOS (libkrun) and on `ubuntu-24.04-arm` CI. Never run `mmdebstrap` outside the Bazel actions. Validate with `./scripts/ci.sh` (`./scripts/dev.sh test|package|smoke|sources`).
- **Compliance:** releases ship `dist/sources/io.gizlet.runtime-python-<version>-NOTICE.md` and `-source.tar` (`scripts/notice.py`, `scripts/sources.py`).
