# Changelog

All notable changes to this crate will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.3.0](https://github.com/binado/vai/releases/tag/vai-exec-v0.3.0) - 2026-12-05

### Other

- [**breaking**] make vai a JSON Lines command runner ([#59](https://github.com/binado/vai/pull/59))
- update changelogs and exclude agent files from packages ([#58](https://github.com/binado/vai/pull/58))
- *(cli)* [**breaking**] make -j output uniform and grouped like parallel ([#57](https://github.com/binado/vai/pull/57))
- split AGENTS.md into root conventions and per-crate guides ([#56](https://github.com/binado/vai/pull/56))
- [**breaking**] split vai into vai-template, vai-exec and the vai CLI ([#53](https://github.com/binado/vai/pull/53))

### Added

- First release, split out of `vai` ([#53](https://github.com/binado/vai/pull/53)). `run` executes commands up to N at once and reports `Event`s to an `Observer`, holding or streaming output and optionally logging it to a directory; `Cancel` terminates and kills running process groups; `render_shell` and `render_command` quote commands as shell syntax ([#57](https://github.com/binado/vai/pull/57))
