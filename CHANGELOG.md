# Changelog

All notable changes to this project are documented here. The format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres
to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [1.0.0] - 2026-12-29

First release.

### Added

- `Plan::postgres`, `Plan::mysql` and `Plan::sqlite`, which read the plan of each database.
- `Plan::assert_indexed` and `Plan::assert_indexed_except`, for the tests.
- `Plan::with_limit`, for the databases whose plan does not say the `LIMIT`.
- `Plan::scans`, with the table, the index, the filter and the problem.

[Unreleased]: https://github.com/fernandodilland/explained/compare/v1.0.0...HEAD
[1.0.0]: https://github.com/fernandodilland/explained/releases/tag/v1.0.0
