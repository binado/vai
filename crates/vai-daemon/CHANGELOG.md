# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.0](https://github.com/binado/vai/compare/vai-daemon-v0.3.2...vai-daemon-v0.4.0) - 2026-12-10

### Added

- [**breaking**] rename submit and resubmit to add and requeue ([#94](https://github.com/binado/vai/pull/94))

## [0.3.2](https://github.com/binado/vai/compare/vai-daemon-v0.3.1...vai-daemon-v0.3.2) - 2026-12-10

### Added

- let the daemon exit when its queue is idle ([#93](https://github.com/binado/vai/pull/93))
- allow single jobs to oversubscribe the CPU budget ([#88](https://github.com/binado/vai/pull/88))

### Other

- enable clippy pedantic lints ([#91](https://github.com/binado/vai/pull/91))
- move lint configuration to workspace.lints ([#90](https://github.com/binado/vai/pull/90))

## [0.3.1](https://github.com/binado/vai/compare/vai-daemon-v0.3.0...vai-daemon-v0.3.1) - 2026-12-06

### Added

- *(api,daemon)* let clients start the daemon by re-launching their own binary ([#85](https://github.com/binado/vai/pull/85))

## [0.3.0](https://github.com/binado/vai/releases/tag/vai-daemon-v0.3.0) - 2026-12-06

### Added

- *(tui)* add vai-tui, a ratatui view of the job queue ([#83](https://github.com/binado/vai/pull/83))
- [**breaking**] remove vai pause and vai resume ([#75](https://github.com/binado/vai/pull/75))
- submit sweeps with vai submit --sweep ([#71](https://github.com/binado/vai/pull/71))
- record provenance at submission ([#69](https://github.com/binado/vai/pull/69))
- add vai clean to delete finished jobs' directories ([#68](https://github.com/binado/vai/pull/68))
- *(daemon)* cap a sweep's running jobs in the scheduler ([#65](https://github.com/binado/vai/pull/65))
- *(daemon)* record peak memory and CPU time when a job ends ([#67](https://github.com/binado/vai/pull/67))
- *(daemon)* set thread and VAI_ variables when a job starts ([#64](https://github.com/binado/vai/pull/64))
- add vai pause and vai resume ([#66](https://github.com/binado/vai/pull/66))
- build the M0 daemon (submit, ps, show, logs, wait, cancel, resubmit, daemon) ([#61](https://github.com/binado/vai/pull/61))
- [**breaking**] scaffold the daemon design (vai run, vai-proto, vai-daemon) ([#60](https://github.com/binado/vai/pull/60))

### Fixed

- *(daemon)* persist a job as running before spawning it ([#63](https://github.com/binado/vai/pull/63))

### Other

- [**breaking**] add an async daemon client to vai-api (renamed from vai-proto) ([#82](https://github.com/binado/vai/pull/82))
- [**breaking**] rename sweep to array ([#79](https://github.com/binado/vai/pull/79))
- *(daemon)* use etcetera for the state dir, bump wait4 to 0.2 ([#78](https://github.com/binado/vai/pull/78))
- [**breaking**] make proto requests plain data ([#77](https://github.com/binado/vai/pull/77))
- [**breaking**] drop the sweep cap and the sweep files ([#76](https://github.com/binado/vai/pull/76))
- [**breaking**] drop environment hashing from provenance ([#74](https://github.com/binado/vai/pull/74))
- [**breaking**] probe orphan process groups instead of watching the leader ([#73](https://github.com/binado/vai/pull/73))
