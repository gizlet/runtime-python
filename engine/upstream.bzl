"""Pinned upstream source archives for io.gizlet.runtime-python (SHA-256 verified)."""

load("@gizlet_os//third_party:pinned_files.bzl", "pinned_files_extension")

PYTHON_VERSION = "3.11.18"
PYTHON_ARCHIVE = "Python-3.11.18.tar.xz"
PYTHON_URL = "https://www.python.org/ftp/python/3.11.18/" + PYTHON_ARCHIVE
PYTHON_SHA256 = "9120e0a653868f6e3698d36cdd99e5a58903ec9469e448f21d98f7b16d8fa290"

PYGAME_CE_VERSION = "2.5.8"
PYGAME_CE_ARCHIVE = "pygame_ce-2.5.8.tar.gz"
PYGAME_CE_URL = "https://github.com/pygame-community/pygame-ce/releases/download/2.5.8/" + PYGAME_CE_ARCHIVE
PYGAME_CE_SHA256 = "3c8e69088ead310037972c391306ea58e74d7296b35d1890067749235fd554ba"

SDL2_VERSION = "2.32.10"
SDL2_ARCHIVE = "SDL2-2.32.10.tar.gz"
SDL2_URL = "https://github.com/libsdl-org/SDL/releases/download/release-2.32.10/" + SDL2_ARCHIVE
SDL2_SHA256 = "5f5993c530f084535c65a6879e9b26ad441169b3e25d789d83287040a9ca5165"

upstream = pinned_files_extension(
    name = "upstream",
    files = {
        PYTHON_ARCHIVE: [PYTHON_URL, PYTHON_SHA256],
        PYGAME_CE_ARCHIVE: [PYGAME_CE_URL, PYGAME_CE_SHA256],
        SDL2_ARCHIVE: [SDL2_URL, SDL2_SHA256],
    },
    doc = "Provides SHA-256 pinned CPython 3.11.18, pygame-ce 2.5.8, and SDL2 2.32.10 source archives.",
)
