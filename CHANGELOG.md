# Changelog

All notable changes to this project are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.3] - 2026-12-26

Engineering quality & release checkpoint. Patch-line candidate on top of published `0.2.2`.

### Fixed

- A2A outbound HTTP requests are bounded by an explicit timeout (default
  30s, configurable via `AgentEndpointPolicy::new_with_timeout`); the
  original two-argument constructor is preserved. MCP descriptor lookup no
  longer discloses schemas of permission- or tenant-scoped tools.

### SemVer

- `cargo semver-checks` vs published `0.2.2`: pass after the constructor
  correction.

## [0.2.2] - 2026-12-24

Foundation Consolidation & Developer Adoption. Package remains `axvora-ai`.

### Changed

- Coordinated workspace version bump to `0.2.2`.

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

[Unreleased]: https://github.com/axvora-rs/ai/compare/v0.2.2...HEAD
[0.2.2]: https://github.com/axvora-rs/ai/releases/tag/v0.2.2
[0.0.1]: https://github.com/axvora-rs/ai/releases/tag/v0.0.1
