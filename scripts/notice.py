#!/usr/bin/env python3
"""Writes NOTICE.md for io.gizlet.runtime-python from gizlet.toml, engine/upstream.bzl, Debian locks, and optional runtime metadata."""

import json
import re
import sys
import tomllib
from pathlib import Path


def parse_upstream(path: Path) -> dict[str, str]:
    text = path.read_text(encoding="utf-8")
    out: dict[str, str] = {}
    for key in (
        "PYTHON_VERSION",
        "PYTHON_ARCHIVE",
        "PYTHON_SHA256",
        "PYGAME_CE_VERSION",
        "PYGAME_CE_ARCHIVE",
        "PYGAME_CE_SHA256",
        "SDL2_VERSION",
        "SDL2_ARCHIVE",
        "SDL2_SHA256",
    ):
        match = re.search(rf'^{key}\s*=\s*"([^"]+)"', text, re.M)
        if not match:
            raise ValueError(f"{path}: missing {key}")
        out[key] = match.group(1)
    out["PYTHON_URL"] = (
        f"https://www.python.org/ftp/python/"
        f"{out['PYTHON_VERSION']}/{out['PYTHON_ARCHIVE']}"
    )
    out["PYGAME_CE_URL"] = (
        f"https://github.com/pygame-community/pygame-ce/releases/download/"
        f"{out['PYGAME_CE_VERSION']}/{out['PYGAME_CE_ARCHIVE']}"
    )
    out["SDL2_URL"] = (
        f"https://github.com/libsdl-org/SDL/releases/download/"
        f"release-{out['SDL2_VERSION']}/{out['SDL2_ARCHIVE']}"
    )
    return out


def main() -> None:
    if len(sys.argv) not in (4, 5):
        sys.exit(f"usage: {sys.argv[0]} PROJECT_DIR VERSION OUTPUT_MD [RUNTIME_META_JSON]")

    project = Path(sys.argv[1]).resolve()
    version = sys.argv[2]
    output = Path(sys.argv[3])
    meta_path = Path(sys.argv[4]) if len(sys.argv) == 5 else None

    spec = tomllib.loads((project / "gizlet.toml").read_text(encoding="utf-8"))
    up = parse_upstream(project / "engine/upstream.bzl")
    runtime_lock = json.loads((project / "debian/forky-runtime/packages.lock.json").read_text(encoding="utf-8"))
    rt1_lock = json.loads((project / "debian/runtime1/packages.lock.json").read_text(encoding="utf-8"))
    meta = json.loads(meta_path.read_text(encoding="utf-8")) if meta_path and meta_path.is_file() else None

    pkg = spec["packages"][0]
    mount_names = ", ".join(f"`{name}`" for name in pkg.get("mount_names", []))
    release = f"https://github.com/gizlet/runtime-python/releases/tag/v{version}"

    lines = [
        f"# {spec['name']} ({spec['id']}) {version}: notices",
        "",
        f"This package provides the Gizlet Schema 3 shared Python 3.11 + Pygame runtime `{spec['id']}`",
        f"(mount aliases: {mount_names}), built for `aarch64-unknown-linux-gnu` inside",
        f"Debian `{runtime_lock['suite']}` snapshot `{runtime_lock['snapshot']}`",
        f"(`https://snapshot.debian.org/archive/debian/{runtime_lock['snapshot']}/`).",
        "",
        "## Runtime 1 alignment & excluded libraries",
        "",
        "Runtime 1 supplies `libfreetype6`, `libjpeg62-turbo`, `libpng16-16t64`.",
        "",
        f"`runtime.sqfs` ships a relocatable CPython {up['PYTHON_VERSION']} interpreter and stripped standard library,",
        f"`pygame-ce` {up['PYGAME_CE_VERSION']} (`cp311` ABI, compiled with ARM64 NEON against Runtime 1's SDL2 {up['SDL2_VERSION']} ABI),",
        "SDL2 extension libraries (`SDL2_image`, `SDL2_mixer`, `SDL2_ttf`) and their non-Runtime-1 dependencies,",
        "and full copyright notices under `/share/doc/<package>/copyright`.",
        "",
        "It excludes `libc6`, `ld-linux-aarch64.so.1`, `libstdc++6`, `libgcc_s`,",
        "Mesa (`libEGL*`, `libGLES*`, `libgbm*`, `libdrm*`, `dri/*`), ALSA (`libasound*`),",
        "`libSDL2-2.0.so.0`, OpenSSL 3 (`libssl3`, `libcrypto3`), `libedit2`, `zlib1g`, `libbz2`, `libzstd1`,",
        "`libsqlite3`, `libexpat1`, `libffi8`, `libglib2.0`, `libwebp7`, `libogg0`, `libopus0`,",
        "`libvorbis0a`, `libflac14`, and `libmpg123`, reusing Gizlet OS `Runtime 1` at run time.",
        "",
        "## Upstream & compiled components",
        "",
        f"- **CPython** (`{up['PYTHON_VERSION']}`): Python Software Foundation License v2 (`PSF-2.0`)",
        f"  - Source: `{up['PYTHON_URL']}`",
        f"  - SHA-256: `{up['PYTHON_SHA256']}`",
        f"- **pygame-ce** (`{up['PYGAME_CE_VERSION']}`): GNU Lesser General Public License v2.1 (`LGPL-2.1-or-later`)",
        f"  - Source: `{up['PYGAME_CE_URL']}`",
        f"  - SHA-256: `{up['PYGAME_CE_SHA256']}`",
        f"- **SDL2 ABI headers** (`{up['SDL2_VERSION']}`): zlib License (dynamically links Runtime 1 `libSDL2-2.0.so.0`)",
        f"  - Source: `{up['SDL2_URL']}`",
        f"  - SHA-256: `{up['SDL2_SHA256']}`",
        "- **Gizlet packaging, relocatable launcher & Bazel rules**: MIT License (`https://github.com/gizlet/runtime-python`)",
        "",
        "## Corresponding source",
        "",
        f"The corresponding source archive is attached to {release} as",
        f"`{spec['id']}-{version}-source.tar`, containing the pinned upstream archives (`Python`, `pygame-ce`, `SDL2`),",
        "every pinned Debian `forky` source package bundled into `runtime.sqfs`, and this repository's",
        "Bazel rules, build scripts, and packaging files.",
        "",
    ]

    if meta and meta.get("sources"):
        lines += [
            "### Pinned Debian source packages (included in `-source.tar`)",
            "",
            "| Debian source package | Version |",
            "| --- | --- |",
        ]
        for entry in meta["sources"]:
            name, _, ver = entry.partition("=")
            lines.append(f"| {name} | {ver} |")
        lines.append("")

    lines += [
        "### Pinned Debian runtime binary packages bundled in `runtime.sqfs`",
        "",
        "| Package | Version |",
        "| --- | --- |",
    ]
    for p in runtime_lock["packages"]:
        lines.append(f"| {p['name']} | {p['version']} |")

    if meta and meta.get("installed"):
        lines += [
            "",
            "### Embedded copyright notices (`/share/doc/<package>/copyright`)",
            "",
            "| Package | Licenses (from its copyright file) |",
            "| --- | --- |",
        ]
        for item in meta["installed"]:
            lic = item.get("licenses") or "see its copyright file"
            lines.append(f"| {item['package']} | {lic} |")

    lines += [
        "",
        "### Runtime 1 ABI baseline packages (not bundled in `runtime.sqfs`)",
        "",
        "| Package | Version |",
        "| --- | --- |",
    ]
    rt1_highlight = {
        "libc6",
        "libasound2t64",
        "libbz2-1.0",
        "libdrm2",
        "libedit2",
        "libegl1",
        "libegl-mesa0",
        "libexpat1",
        "libffi8",
        "libflac14",
        "libgbm1",
        "libgles2",
        "libglib2.0-0t64",
        "libmpg123-0t64",
        "libogg0",
        "libopus0",
        "libsqlite3-0",
        "libssl3t64",
        "libstdc++6",
        "libfreetype6",
        "libjpeg62-turbo",
        "libpng16-16t64",
        "libvorbis0a",
        "libwayland-client0",
        "libwebp7",
        "libzstd1",
        "zlib1g",
    }
    for p in rt1_lock["packages"]:
        if p["name"] in rt1_highlight:
            lines.append(f"| {p['name']} | {p['version']} |")

    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text("\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
