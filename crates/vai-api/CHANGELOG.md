# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.0](https://github.com/binado/vai/compare/vai-api-v0.3.2...vai-api-v0.4.0) - 2026-12-10

### Added

- [**breaking**] rename submit and resubmit to add and requeue ([#94](https://github.com/binado/vai/pull/94))

## [0.3.2](https://github.com/binado/vai/compare/vai-api-v0.3.1...vai-api-v0.3.2) - 2026-12-10

### Added

- let the daemon exit when its queue is idle ([#93](https://github.com/binado/vai/pull/93))
- allow single jobs to oversubscribe the CPU budget ([#88](https://github.com/binado/vai/pull/88))

### Other

- enable clippy pedantic lints ([#91](https://github.com/binado/vai/pull/91))
- move lint configuration to workspace.lints ([#90](https://github.com/binado/vai/pull/90))

## [0.3.1](https://github.com/binado/vai/compare/vai-api-v0.3.0...vai-api-v0.3.1) - 2026-12-06

### Added

- *(api,daemon)* let clients start the daemon by re-launching their own binary ([#85](https://github.com/binado/vai/pull/85))

## [0.3.0](https://github.com/binado/vai/releases/tag/vai-api-v0.3.0) - 2026-12-06

### Other

- [**breaking**] add an async daemon client to vai-api (renamed from vai-proto) ([#82](https://github.com/binado/vai/pull/82))
