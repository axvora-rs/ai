# Changelog

All notable changes to this project are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Release target

- `0.2.1` - Stabilization & Hardening (supersedes the unpublished `0.0.2`).

### Added

- Agent runtime and interfaces (`8e54c61`)
- Tool registry, MCP and authorization (`d3dd49e`)
- Classified memory and privacy (`9f609f2`)
- Plugin process and WASM isolation (`4b3dc44`)

### Changed

- Workspace dependency lockfile refresh (`d32f861`)
- Coordinated workspace version bump to `0.0.2` (superseded by the `0.2.1` stabilization release) (`8cb189d`)
- Version policy: `0.0.1 -> 0.0.2 -> 0.2.1` is authoritative; the crates.io `0.1.0`/`0.2.0` artifacts are premature and preserved, never yanked.

## [0.0.1] - 2026-12-19

### Added

- Initial `0.0.1` release.
- Packages: `axvora-ai`.
- Initial commit (`ec68145`).

### Changed

- Pin first-party dependencies to 0.0.1 commits (`c898d03`).
- Rename default branch from main to master (`6a64e80`).
- Record first-party git sources in lockfiles (`bc96aff`).

## Published crates.io artifacts (no matching tag)

- `0.1.0` - published 2026-12-06.
- `0.2.0` - published 2026-12-16.

These artifacts predate the corrected version policy. No `v0.1.0` or `v0.2.0` tag exists in this repository, and they are preserved for transparency - never yanked or deleted without explicit maintainer authorization. Their archive `.cargo_vcs_info.json` commits do not exist in this history (see `release/historical-archives.json`).

[Unreleased]: https://github.com/axvora-rs/ai/compare/v0.0.1...HEAD
[0.0.1]: https://github.com/axvora-rs/ai/releases/tag/v0.0.1
