"""Release target policy shared by the release train and Registry publisher."""

from __future__ import annotations

from collections.abc import Iterable


UNIX_TARGETS = [
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "x86_64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-gnu",
    "armv7-unknown-linux-gnueabihf",
]

WINDOWS_TARGETS = [
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
]

# Every worker that publishes Windows binaries ships both supported msvc
# triples, so the default matrix carries them: a worker without Windows is
# the exception and must say so in its catalog entry.
#
# Dropped on 2026-09-03: `i686-pc-windows-msvc`, because 64-bit Windows runs
# 32-bit binaries through WOW64 and Windows 11 has no 32-bit edition.
# Removing a triple here makes it an unknown target, so a catalog entry that
# still names it fails instead of silently publishing a narrower set.
DEFAULT_TARGETS = [*UNIX_TARGETS, *WINDOWS_TARGETS]

TARGET_RUNNERS = {
    "x86_64-apple-darwin": "macos-15-intel",
    "aarch64-apple-darwin": "macos-latest",
    "x86_64-unknown-linux-gnu": "ubuntu-22.04",
    "x86_64-unknown-linux-musl": "ubuntu-latest",
    "aarch64-unknown-linux-gnu": "ubuntu-22.04",
    "armv7-unknown-linux-gnueabihf": "ubuntu-22.04",
    "x86_64-pc-windows-msvc": "windows-latest",
    "aarch64-pc-windows-msvc": "windows-latest",
}

# The release runner group is restricted to the release workflows on main.
# Keep the execution label alongside the target-to-OS policy so every
# Release Control path uses the same isolated GitHub-hosted capacity.
TARGET_LARGER_RUNNERS = {
    # Intel uses a standard GitHub-hosted runner, not the retired paid
    # workers-release-macos-12core pool. Apple Silicon keeps its native M2 pool.
    "x86_64-apple-darwin": "macos-15-intel",
    "aarch64-apple-darwin": "workers-release-macos-arm-5core",
    "x86_64-unknown-linux-gnu": "workers-release-linux-8core",
    "x86_64-unknown-linux-musl": "workers-release-linux-8core",
    "aarch64-unknown-linux-gnu": "workers-release-linux-8core",
    "armv7-unknown-linux-gnueabihf": "workers-release-linux-8core",
    # Windows has no self-hosted pool; GitHub-hosted capacity keeps these
    # targets schedulable without competing for the release runners.
    "x86_64-pc-windows-msvc": "windows-latest",
    "aarch64-pc-windows-msvc": "windows-latest",
}

# A binary links against the glibc of the system that builds it, so the glibc
# targets build in this pinned image and need at most its glibc (2.39), whatever
# image the runner pool moves to. On 2026-12-10 the release pool moved with
# GitHub's ubuntu-latest to Ubuntu 26.04 (glibc 2.43), and iii-directory 1.4.0,
# built there, failed to start on Ubuntu 24.04 and on Debian.
GLIBC_TARGETS = frozenset({"x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "armv7-unknown-linux-gnueabihf"})
GLIBC_BUILD_IMAGE = "ubuntu:24.04@sha256:008173c23f95b170204355c12626cb5a965d779a7e1283b09e9cffbb1bf33ca3"
# The newest glibc a released binary of a glibc target may need: the build image's.
GLIBC_CEILING = (2, 39)


def go_target_env(target: str) -> dict[str, str]:
    """Map the Registry's binary triples to Go's cross-compilation variables."""
    targets = {
        "x86_64-apple-darwin": {"GOOS": "darwin", "GOARCH": "amd64"},
        "aarch64-apple-darwin": {"GOOS": "darwin", "GOARCH": "arm64"},
        "x86_64-unknown-linux-gnu": {"GOOS": "linux", "GOARCH": "amd64"},
        "x86_64-unknown-linux-musl": {"GOOS": "linux", "GOARCH": "amd64"},
        "aarch64-unknown-linux-gnu": {"GOOS": "linux", "GOARCH": "arm64"},
        "armv7-unknown-linux-gnueabihf": {"GOOS": "linux", "GOARCH": "arm", "GOARM": "7"},
        "x86_64-pc-windows-msvc": {"GOOS": "windows", "GOARCH": "amd64"},
        "aarch64-pc-windows-msvc": {"GOOS": "windows", "GOARCH": "arm64"},
    }
    if target not in targets:
        raise ValueError(f"unknown release target: {target}")
    return targets[target]


def normalize_targets(raw: object, *, deploy: str | None = "binary") -> list[str]:
    """Return canonical targets, rejecting unknown triples.

    An omitted target list means every supported target for binaries, Windows
    included. A worker that cannot ship Windows declares that explicitly in the
    catalog rather than omitting the triples silently.
    """
    if raw is None or raw == "":
        return list(DEFAULT_TARGETS) if deploy == "binary" else []
    if isinstance(raw, str):
        values: Iterable[object] = raw.split(",")
    elif isinstance(raw, list):
        values = raw
    else:
        raise ValueError("`targets` must be a comma-separated string or list")

    requested: list[str] = []
    for value in values:
        if not isinstance(value, str) or not value.strip():
            raise ValueError("`targets` entries must be non-empty strings")
        target = value.strip()
        if target not in TARGET_RUNNERS:
            raise ValueError(f"unknown release target: {target}")
        if target in requested:
            raise ValueError(f"duplicate release target: {target}")
        requested.append(target)

    if deploy == "binary" and not requested:
        raise ValueError("binary workers must declare at least one release target")
    return [target for target in DEFAULT_TARGETS if target in requested]
