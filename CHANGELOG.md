# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.4.1](https://github.com/binado/vai/compare/v0.4.0...v0.4.1) - 2026-12-11

### Other

- publish the vai guide with mdBook ([#96](https://github.com/binado/vai/pull/96))

## [0.4.0](https://github.com/binado/vai/compare/v0.3.2...v0.4.0) - 2026-12-10

### Added

- [**breaking**] rename submit and resubmit to add and requeue ([#94](https://github.com/binado/vai/pull/94))

## [0.3.2](https://github.com/binado/vai/compare/v0.3.1...v0.3.2) - 2026-12-10

### Added

- let the daemon exit when its queue is idle ([#93](https://github.com/binado/vai/pull/93))
- allow single jobs to oversubscribe the CPU budget ([#88](https://github.com/binado/vai/pull/88))

### Other

- enable clippy pedantic lints ([#91](https://github.com/binado/vai/pull/91))
- move lint configuration to workspace.lints ([#90](https://github.com/binado/vai/pull/90))

## [0.3.0](https://github.com/binado/vai/compare/v0.2.0...v0.3.0) - 2026-12-06

### Added

- *(tui)* add vai-tui, a ratatui view of the job queue ([#83](https://github.com/binado/vai/pull/83))
- [**breaking**] remove vai pause and vai resume ([#75](https://github.com/binado/vai/pull/75))
- submit sweeps with vai submit --sweep ([#71](https://github.com/binado/vai/pull/71))
- record provenance at submission ([#69](https://github.com/binado/vai/pull/69))
- add vai clean to delete finished jobs' directories ([#68](https://github.com/binado/vai/pull/68))
- *(daemon)* cap a sweep's running jobs in the scheduler ([#65](https://github.com/binado/vai/pull/65))
- add vai mcp, an MCP server over stdio ([#70](https://github.com/binado/vai/pull/70))
- *(daemon)* record peak memory and CPU time when a job ends ([#67](https://github.com/binado/vai/pull/67))
- *(daemon)* set thread and VAI_ variables when a job starts ([#64](https://github.com/binado/vai/pull/64))
- add vai pause and vai resume ([#66](https://github.com/binado/vai/pull/66))
- build the M0 daemon (submit, ps, show, logs, wait, cancel, resubmit, daemon) ([#61](https://github.com/binado/vai/pull/61))
- [**breaking**] scaffold the daemon design (vai run, vai-proto, vai-daemon) ([#60](https://github.com/binado/vai/pull/60))
- [**breaking**] inline lists and %{file:...} patterns with an optional file ([#50](https://github.com/binado/vai/pull/50))
- *(template)* [**breaking**] replace the k:/v: prefixes with a |key modifier ([#49](https://github.com/binado/vai/pull/49))
- *(load)* [**breaking**] infer the format from content and drop --format ([#48](https://github.com/binado/vai/pull/48))
- *(exec)* [**breaking**] terminate running commands' process groups on interrupt ([#46](https://github.com/binado/vai/pull/46))
- color error, warning, failure and help output ([#45](https://github.com/binado/vai/pull/45))
- *(exec)* [**breaking**] stream --jobs output with labels and make logs opt-in ([#44](https://github.com/binado/vai/pull/44))
- *(lookup)* [**breaking**] say what a non-scalar match found and suggest a fix ([#43](https://github.com/binado/vai/pull/43))
- [**breaking**] match placeholder patterns with globset over /-separated paths ([#41](https://github.com/binado/vai/pull/41))
- *(template)* [**breaking**] render matched keys and array indices ([#37](https://github.com/binado/vai/pull/37))
- *(cli)* add JSON argv output ([#36](https://github.com/binado/vai/pull/36))
- [**breaking**] write --jobs logs to the state dir, add --log-dir ([#34](https://github.com/binado/vai/pull/34))
- *(exec)* run commands in parallel with --jobs ([#31](https://github.com/binado/vai/pull/31))
- *(exec)* echo commands and add --keep-going ([#30](https://github.com/binado/vai/pull/30))
- [**breaking**] expand a parameter file through an argv template ([#27](https://github.com/binado/vai/pull/27))

### Fixed

- *(pattern)* intern patterns by parsed segments ([#40](https://github.com/binado/vai/pull/40))

### Other

- [**breaking**] add an async daemon client to vai-api (renamed from vai-proto) ([#82](https://github.com/binado/vai/pull/82))
- [**breaking**] run vai run through the daemon and drop vai-exec ([#80](https://github.com/binado/vai/pull/80))
- [**breaking**] rename sweep to array ([#79](https://github.com/binado/vai/pull/79))
- [**breaking**] make proto requests plain data ([#77](https://github.com/binado/vai/pull/77))
- [**breaking**] drop the sweep cap and the sweep files ([#76](https://github.com/binado/vai/pull/76))
- [**breaking**] drop environment hashing from provenance ([#74](https://github.com/binado/vai/pull/74))
- [**breaking**] make vai a JSON Lines command runner ([#59](https://github.com/binado/vai/pull/59))
- update changelogs and exclude agent files from packages ([#58](https://github.com/binado/vai/pull/58))
- *(cli)* [**breaking**] make -j output uniform and grouped like parallel ([#57](https://github.com/binado/vai/pull/57))
- split AGENTS.md into root conventions and per-crate guides ([#56](https://github.com/binado/vai/pull/56))
- *(cli)* [**breaking**] drop --exec; -j runs the commands ([#55](https://github.com/binado/vai/pull/55))
- *(template)* [**breaking**] replace expand with an Expander builder ([#54](https://github.com/binado/vai/pull/54))
- [**breaking**] split vai into vai-template, vai-exec and the vai CLI ([#53](https://github.com/binado/vai/pull/53))
- *(exec)* use jiff for the log directory timestamp ([#52](https://github.com/binado/vai/pull/52))
- simplify expand rows, Cmd storage, and print modes ([#42](https://github.com/binado/vai/pull/42))
- [**breaking**] make cli and exec private to the binary ([#35](https://github.com/binado/vai/pull/35))
- show array expansion in README ([#29](https://github.com/binado/vai/pull/29))
- *(spec)* derive Deserialize for Scalar and drop Array wrapper ([#24](https://github.com/binado/vai/pull/24))

vai 0.3.0 is a command runner only. The template expander that the unreleased
development versions carried moved to its own project,
[axes](https://github.com/binado/axes) (binary `axes`, library `axes-template`).

### Changed

- **Breaking:** vai reads its commands as JSON Lines, one JSON array of strings per line (the program, then its arguments), from standard input or from a file given as the optional `INPUT` argument (`-` is standard input), and runs them. Blank lines are skipped; `[]`, malformed JSON, a non-string element or a NUL byte is an error naming the line, and nothing runs. Pipe `axes --json` or any other producer of argv arrays, such as `jq -c`, into it
- **Breaking:** the configuration file, its `command`, `opts`, `args` and `style` keys, and the trailing arguments are gone; to generate commands from TOML or JSON, use axes

### Added

- `--jobs N` (`-j N`) runs up to N commands at once. The default, 1, runs them one at a time, in input order. Like GNU `parallel`, each command's output is held until it finishes and then written whole, so output of different commands never mixes ([#31](https://github.com/binado/vai/pull/31), [#57](https://github.com/binado/vai/pull/57))
- `--keep-going` runs every command after a failure and exits with the status of the first one that failed ([#30](https://github.com/binado/vai/pull/30))
- `--progress` (`-p`) shows running and finished commands instead of their output ([#44](https://github.com/binado/vai/pull/44))
- `--log-dir DIR` or `$VAI_LOG_DIR` also writes each command's output to its own file under `<DIR>/<UTC time>/`. Nothing is written to disk without them ([#34](https://github.com/binado/vai/pull/34), [#44](https://github.com/binado/vai/pull/44))
- Ctrl-C, SIGTERM or SIGHUP stops new commands, sends SIGTERM to each running command's process group and SIGKILL 5 seconds later, and exits with status 130. A second signal sends SIGKILL at once ([#46](https://github.com/binado/vai/pull/46))
- Errors, warnings, failures and `--help` are colored, honoring `NO_COLOR` and `CLICOLOR` ([#45](https://github.com/binado/vai/pull/45))
- The `vai-exec` library crate, which runs the commands. The `vai` package is now only the binary ([#53](https://github.com/binado/vai/pull/53))

### Removed

- **Breaking:** printing commands as shell lines; vai only runs. `--exec` and `--exec=PROGRAM` are gone, since running is the only mode ([#55](https://github.com/binado/vai/pull/55))
- **Breaking:** the `vai` library API, with no re-export. Command generation is in `axes-template`; execution is in `vai-exec` ([#53](https://github.com/binado/vai/pull/53))
- **Breaking:** `--format`

## [0.2.0](https://github.com/binado/vai/compare/v0.1.2...v0.2.0) - 2026-12-01

### Changed

- Rename the package and repository from `toargv` to `vai` ([#15](https://github.com/binado/vai/pull/15))
- Describe the whole command in the config file: the `command`, `opts`, `args`, and `style` keys replace templates, and `--exec` runs the configured command while `--exec=PROGRAM` runs another program ([#12](https://github.com/binado/vai/pull/12))
- Model command options with inline styles; a final spread followed by `args` now needs `style.separator`, and the library error and module surface changed ([#20](https://github.com/binado/vai/pull/20))

## [0.1.2](https://github.com/binado/vai/compare/v0.1.1...v0.1.2) - 2026-08-14

### Other

- bump toml to 1.0 ([#7](https://github.com/binado/vai/pull/7))

## [0.1.1](https://github.com/binado/vai/compare/v0.1.0...v0.1.1) - 2026-08-14

### Other

- bump shlex to 2.0 ([#5](https://github.com/binado/vai/pull/5))

### Changed

- Raise the MSRV from 1.85 to 1.88 so let-chains in `if` conditions compile.
- Drop template-argument indexes from missing-value and type-expansion error
  messages. The configuration path already identifies the placeholder.
- Replace grammar files, inline grammars, and layering with passthrough argv
  templates supporting interpolation, defaults, array spread, conditional
  options, and repeated option/value pairs.
- Replace trailing-command execution with `--exec PROGRAM -- TEMPLATE...`.
- Rename the pure `toargv-grammar` crate to `toargv-template`.

### Removed

- Remove `--json` output and `render_json`. Expanded argv is printed as shell
  syntax; programmatic callers use the library or `--exec`.
- Remove the bracket grammar, grammar codecs, `-f/--grammar-file`,
  `-g/--grammar`, join/count actions, and TextMate grammar.

## [0.1.0] - 2026-08-13

### Added

- Translate TOML and JSON configuration values into ordered argument vectors.
- Load and layer inline grammars from files and command-line arguments.
- Support named and positional `auto`, `value`, `repeat`, and `join` actions.
- Support named `flag` and `count` actions and required named values.
- Print shell-quoted or JSON output, validate inputs, dry-run commands, or
  execute commands directly.
- Publish the pure grammar model, codec, and emitter as `toargv-grammar`.

[Unreleased]: https://github.com/binado/vai/compare/v0.2.0...HEAD
[0.1.0]: https://github.com/binado/vai/releases/tag/v0.1.0
