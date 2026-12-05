use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

/// One argv array: the program, then its arguments.
type Argv = Vec<String>;

fn argv(words: &[&str]) -> Argv {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// `sh -c script` with `args` as `$0`, `$1`, ….
fn sh(script: &str, args: &[&str]) -> Argv {
    let mut words = argv(&["sh", "-c", script]);
    words.extend(args.iter().map(|arg| (*arg).to_owned()));
    words
}

/// The commands as JSON Lines, the way a producer such as `axes --json` writes them.
fn jsonl(commands: &[Argv]) -> String {
    commands
        .iter()
        .map(|command| serde_json::to_string(command).unwrap() + "\n")
        .collect()
}

/// `vai` with `arguments`, and neither a log directory nor a session from
/// the environment.
fn bare(arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vai"));
    command
        .args(arguments)
        .env_remove("VAI_LOG_DIR")
        .env_remove("VAI_SESSION");
    command
}

/// `vai run` with `arguments`.
fn command(arguments: &[&str]) -> Command {
    let mut command = bare(&["run"]);
    command.args(arguments);
    command
}

fn output(mut command: Command, input: &str) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // vai may exit before reading everything, for example on a usage error.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

/// Runs vai with `input` on its standard input.
fn vai(arguments: &[&str], input: &str) -> Output {
    output(command(arguments), input)
}

/// Runs vai over `commands` read from standard input.
fn run(arguments: &[&str], commands: &[Argv]) -> Output {
    vai(arguments, &jsonl(commands))
}

/// Runs vai in `directory` over `commands`, without a log directory.
fn run_in(directory: &Path, arguments: &[&str], commands: &[Argv]) -> Output {
    let mut command = command(arguments);
    command.current_dir(directory);
    output(command, &jsonl(commands))
}

/// Runs vai in `directory` over `commands`, with logs going to `directory/logs`.
fn run_logged(directory: &Path, arguments: &[&str], commands: &[Argv]) -> Output {
    let mut command = command(arguments);
    command
        .current_dir(directory)
        .env("VAI_LOG_DIR", directory.join("logs"));
    output(command, &jsonl(commands))
}

#[track_caller]
fn assert_stdout(output: Output, expected: &str) {
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{stderr}");
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[track_caller]
fn assert_failure(output: Output, code: i32, message: &str) {
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(code), "{stderr}");
    assert!(output.stdout.is_empty(), "{stderr}");
    assert!(stderr.contains(message), "{stderr}");
}

fn lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn run_dirs(directory: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<_> = fs::read_dir(directory.join("logs"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    dirs.sort();
    dirs
}

/// Two commands, `echo` of each name.
fn echoes(names: &[&str]) -> Vec<Argv> {
    names.iter().map(|name| argv(&["echo", name])).collect()
}

// Input

#[test]
fn reads_commands_from_standard_input() {
    assert_stdout(run(&[], &echoes(&["a", "b"])), "a\nb\n");
}

#[test]
fn a_dash_reads_standard_input() {
    assert_stdout(run(&["-"], &echoes(&["a", "b"])), "a\nb\n");
}

#[test]
fn reads_commands_from_a_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("commands.jsonl");
    fs::write(&path, jsonl(&echoes(&["a", "b"]))).unwrap();

    // Standard input is ignored when a file is given.
    let output = vai(&[path.to_str().unwrap()], &jsonl(&echoes(&["stdin"])));

    assert_stdout(output, "a\nb\n");
}

#[test]
fn a_missing_file_is_an_error() {
    assert_failure(
        vai(&["/nonexistent/vai-commands.jsonl"], ""),
        1,
        "failed to read `/nonexistent/vai-commands.jsonl`",
    );
}

#[test]
fn empty_input_runs_nothing() {
    assert_stdout(vai(&[], ""), "");
}

#[test]
fn blank_lines_are_skipped_but_counted() {
    let input = "\n[\"echo\",\"a\"]\n   \n\t\r\n[\"echo\",\"b\"]\n\n[\"echo\",1]\n";

    assert_failure(vai(&[], input), 1, "line 7:");
    assert_stdout(
        vai(&[], "\n[\"echo\",\"a\"]\n   \n\r\n[\"echo\",\"b\"]"),
        "a\nb\n",
    );
}

#[test]
fn crlf_line_endings_are_accepted() {
    assert_stdout(
        vai(&[], "[\"echo\",\"a\"]\r\n[\"echo\",\"b\"]\r\n"),
        "a\nb\n",
    );
}

#[test]
fn a_line_without_a_program_is_an_error_and_nothing_runs() {
    let directory = tempfile::tempdir().unwrap();
    let input = format!("{}[]\n", jsonl(&[argv(&["touch", "ran"])]));

    let mut command = command(&[]);
    command.current_dir(directory.path());
    assert_failure(
        output(command, &input),
        1,
        "line 2: no program: the array is empty",
    );
    assert!(!directory.path().join("ran").exists());
}

#[test]
fn malformed_json_names_the_line_and_nothing_runs() {
    let directory = tempfile::tempdir().unwrap();
    let input = format!("{}[\"echo\", \"a\"\n", jsonl(&[argv(&["touch", "ran"])]));

    let mut command = command(&[]);
    command.current_dir(directory.path());
    assert_failure(
        output(command, &input),
        1,
        "line 2: not a JSON array of strings: EOF while parsing a list",
    );
    assert!(!directory.path().join("ran").exists());
}

#[test]
fn a_non_string_element_names_the_line_and_column() {
    assert_failure(
        vai(&[], "[\"echo\",\"a\"]\n[\"echo\", 1]\n"),
        1,
        "line 2: not a JSON array of strings: invalid type: integer `1`, expected a string at column 10",
    );
}

#[test]
fn every_line_must_be_an_array_of_strings() {
    for line in [
        r#"{"program":"echo"}"#,
        r#""echo a""#,
        r#"["echo",null]"#,
        r#"["echo",["a"]]"#,
        r#"["echo"]["a"]"#,
        "echo a",
    ] {
        assert_failure(vai(&[], line), 1, "line 1: not a JSON array of strings");
    }
}

#[cfg(unix)]
#[test]
fn a_newline_in_an_argument_stays_one_argument() {
    // `printf` writes the JSON escape `\n`, which vai decodes into a newline.
    let script = format!(
        r#"printf '%s\n' '["sh","-c","printf \"<%s>\" \"$0\"","a\nb"]' | '{}' run"#,
        env!("CARGO_BIN_EXE_vai")
    );

    let output = Command::new("sh")
        .args(["-c", &script])
        .env_remove("VAI_LOG_DIR")
        .output()
        .unwrap();

    // vai ends the command's unterminated last line.
    assert_stdout(output, "<a\nb>\n");
}

#[test]
fn an_unquotable_argument_runs_and_prints_nothing() {
    let directory = tempfile::tempdir().unwrap();
    let input = "[\"touch\",\"ran\"]\n[\"echo\",\"a\\u0000b\"]\n";

    for flags in [&[][..], &["--keep-going"], &["-j", "2"]] {
        let mut command = command(flags);
        command.current_dir(directory.path());
        let output = output(command, input);

        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!stderr.contains("touch"), "{flags:?}: {stderr}");
        assert_failure(
            output,
            1,
            "line 2: argument cannot be represented in shell syntax",
        );
        assert!(!directory.path().join("ran").exists());
    }
}

#[test]
fn removed_and_invalid_options_are_usage_errors() {
    for flags in [
        &["--json"][..],
        &["--check"],
        &["-n"],
        &["--dry-run"],
        &["-s", "loop"],
        &["--strategy", "matrix"],
        &["--exec=true"],
        &["--", "echo", "hi"],
        &["a.jsonl", "b.jsonl"],
        &["--jobs", "0"],
        &["--jobs", "x"],
    ] {
        assert_eq!(vai(flags, "").status.code(), Some(2), "{flags:?}");
    }
}

// Subcommands

#[test]
fn bare_vai_is_a_usage_error_and_lists_the_subcommands() {
    let output = output(bare(&[]), "");
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    for name in [
        "run", "submit", "ps", "wait", "cancel", "pause", "resume", "daemon",
    ] {
        assert!(stderr.contains(name), "{name}: {stderr}");
    }
}

#[test]
fn sweeps_are_not_implemented_yet() {
    assert_failure(
        output(
            bare(&["submit", "--sweep", "grid", "--max-running", "2"]),
            "",
        ),
        1,
        "`vai submit --sweep` is not implemented yet",
    );
}

#[test]
fn daemon_subcommand_arguments_are_checked() {
    for arguments in [
        &["submit"][..],
        &["submit", "echo"],
        &["submit", "--cpus", "0", "--", "true"],
        &["submit", "--threads", "0", "--", "true"],
        &["submit", "--max-running", "2", "--", "true"],
        &["submit", "--sweep", "a/b"],
        &["submit", "--sweep", "123"],
        &["submit", "--sweep", "grid", "--", "true"],
        &["resubmit"],
        &["resubmit", "--stale", "3"],
        &["show"],
        &["show", "grid.x"],
        &["wait"],
        &["wait", "1", "--timeout", "10w"],
        &["wait", "1", "--timeout", "m"],
        &["clean", "--older-than", "d"],
        &["clean", "grid.x"],
        &["cancel"],
        &["pause"],
        &["resume"],
        &["pause", "grid.x"],
        &["daemon", "launch"],
        &["daemon", "--cpus", "0"],
    ] {
        assert_eq!(
            output(bare(arguments), "").status.code(),
            Some(2),
            "{arguments:?}"
        );
    }
}

// Running

#[cfg(unix)]
#[test]
fn arguments_are_passed_without_a_shell() {
    assert_stdout(
        run(
            &[],
            &[sh(
                r#"printf '<%s>\n' "$@""#,
                &["argv", "--", "a;b", "two words", "$HOME", "*"],
            )],
        ),
        "<-->\n<a;b>\n<two words>\n<$HOME>\n<*>\n",
    );
}

#[cfg(unix)]
#[test]
fn commands_run_one_at_a_time_in_order_by_default() {
    assert_stdout(
        run(
            &[],
            &[sh("sleep 0.3; echo slow", &[]), argv(&["echo", "fast"])],
        ),
        "slow\nfast\n",
    );
}

#[cfg(unix)]
#[test]
fn standard_input_of_the_commands_is_closed() {
    // `cat` would otherwise read the rest of vai's own input.
    assert_stdout(
        run(&[], &[argv(&["cat"]), argv(&["echo", "after"])]),
        "after\n",
    );
}

#[cfg(unix)]
#[test]
fn exit_codes_and_signals_propagate() {
    assert_eq!(run(&[], &[sh("exit 7", &[])]).status.code(), Some(7));
    assert_eq!(
        run(&[], &[sh("kill -TERM $$", &[])]).status.code(),
        Some(128 + 15)
    );
}

#[cfg(unix)]
#[test]
fn stops_at_the_first_nonzero_status() {
    let directory = tempfile::tempdir().unwrap();

    let output = run_in(
        directory.path(),
        &[],
        &[sh("touch first; exit 2", &[]), sh("touch second", &[])],
    );

    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(directory.path().join("first").exists());
    assert!(!directory.path().join("second").exists());
}

#[cfg(unix)]
#[test]
fn keep_going_runs_every_command_and_exits_with_the_first_failure() {
    for jobs in ["1", "2"] {
        let directory = tempfile::tempdir().unwrap();

        let output = run_in(
            directory.path(),
            &["-j", jobs, "--keep-going"],
            &[
                sh("touch a; exit 3", &[]),
                sh("sleep 0.3; touch b; exit 5", &[]),
                sh("sleep 0.3; touch c", &[]),
            ],
        );

        assert_eq!(output.status.code(), Some(3), "{output:?}");
        for marker in ["a", "b", "c"] {
            assert!(directory.path().join(marker).exists(), "{marker}");
        }
    }
}

#[cfg(unix)]
#[test]
fn keep_going_continues_after_a_command_that_cannot_be_spawned() {
    let directory = tempfile::tempdir().unwrap();

    let output = run_in(
        directory.path(),
        &["--keep-going"],
        &[
            argv(&["/nonexistent/vai-test-program"]),
            argv(&["touch", "ran"]),
        ],
    );

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(directory.path().join("ran").exists());
}

#[test]
fn a_missing_program_is_reported() {
    for jobs in ["1", "2"] {
        assert_failure(
            run(&["-j", jobs], &[argv(&["vai-no-such-program"])]),
            1,
            "failed to execute `vai-no-such-program`",
        );
    }
}

#[cfg(unix)]
#[test]
fn jobs_runs_every_command_and_writes_one_log_each() {
    let directory = tempfile::tempdir().unwrap();
    let script = "echo out $0; echo err $0 >&2";

    let output = run_logged(
        directory.path(),
        &["--jobs", "2"],
        &[sh(script, &["wasm32"]), sh(script, &["x86_64"])],
    );

    assert!(output.status.success(), "{output:?}");
    let mut out = lines(&output.stdout);
    out.sort_unstable();
    assert_eq!(out, ["out wasm32", "out x86_64"]);
    let [run] = &run_dirs(directory.path())[..] else {
        panic!("expected one run directory");
    };
    let name = run.file_name().unwrap().to_str().unwrap();
    assert!(
        name.len() == 15
            && name.as_bytes()[8] == b'-'
            && name.chars().filter(char::is_ascii_digit).count() == 14,
        "{name}"
    );
    for (log, target) in [("1.log", "wasm32"), ("2.log", "x86_64")] {
        let text = fs::read_to_string(run.join(log)).unwrap();
        let mut lines = text.lines();
        assert_eq!(
            lines.next(),
            Some(format!("$ sh -c 'echo out $0; echo err $0 >&2' {target}").as_str())
        );
        let mut rest: Vec<_> = lines.collect();
        rest.sort_unstable();
        assert_eq!(rest, [format!("err {target}"), format!("out {target}")]);
    }
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains(&format!(
            "logs: {}/{name}/",
            directory.path().join("logs").display()
        )),
        "{stderr}"
    );
}

#[cfg(unix)]
#[test]
fn log_dir_flag_beats_the_environment_variable() {
    let directory = tempfile::tempdir().unwrap();
    let flag = directory.path().join("from-flag");
    let env = directory.path().join("from-env");

    let mut command = command(&["-j", "2", "--log-dir", flag.to_str().unwrap()]);
    command.env("VAI_LOG_DIR", &env);
    let output = output(command, &jsonl(&[argv(&["true"])]));

    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read_dir(&flag).unwrap().count(), 1);
    assert!(!env.exists());
}

#[cfg(unix)]
#[test]
fn one_job_writes_logs_from_the_flag_or_the_environment() {
    let directory = tempfile::tempdir().unwrap();
    let flag = directory.path().join("from-flag");
    let commands = [argv(&["echo", "hi"])];

    let from_flag = run(&["--log-dir", flag.to_str().unwrap()], &commands);
    let from_env = run_logged(directory.path(), &[], &commands);

    for (output, logs) in [(from_flag, flag), (from_env, directory.path().join("logs"))] {
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.starts_with("logs: "), "{stderr}");
        assert_eq!(String::from_utf8(output.stdout).unwrap(), "hi\n");
        let [run] = &fs::read_dir(&logs).unwrap().collect::<Vec<_>>()[..] else {
            panic!("expected one run directory in {}", logs.display());
        };
        let log = run.as_ref().unwrap().path().join("1.log");
        assert_eq!(fs::read_to_string(log).unwrap(), "$ echo hi\nhi\n");
    }
}

#[test]
fn empty_input_creates_no_log_directory() {
    let directory = tempfile::tempdir().unwrap();

    let output = run_logged(directory.path(), &["--progress"], &[]);

    assert_stdout(output, "");
    assert!(!directory.path().join("logs").exists());
}

#[cfg(unix)]
#[test]
fn without_a_log_dir_output_is_streamed_and_nothing_is_written() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path().join("home");
    fs::create_dir(&home).unwrap();

    let mut command = command(&["-j", "2"]);
    command
        .env("XDG_STATE_HOME", &home)
        .env("XDG_DATA_HOME", &home)
        .env("HOME", &home)
        .current_dir(directory.path());
    let output = output(command, &jsonl(&echoes(&["hi a", "hi b"])));

    assert!(output.status.success(), "{output:?}");
    let mut printed = lines(&output.stdout);
    printed.sort();
    assert_eq!(printed, ["hi a", "hi b"]);
    assert!(!lines(&output.stderr).iter().any(|l| l.starts_with("logs:")));
    assert_eq!(fs::read_dir(&home).unwrap().count(), 0);
    assert!(!directory.path().join("logs").exists());
}

#[cfg(unix)]
#[test]
fn jobs_keep_each_stream_on_its_own_stream() {
    let script = "echo out-$0; echo err-$0 >&2";

    let output = run(&["-j", "2"], &[sh(script, &["a"]), sh(script, &["b"])]);

    let mut out = lines(&output.stdout);
    out.sort_unstable();
    assert_eq!(out, ["out-a", "out-b"]);
    let err = lines(&output.stderr);
    assert!(err.contains(&"err-a".to_owned()), "{err:?}");
    assert!(err.contains(&"err-b".to_owned()), "{err:?}");
    assert!(!err.iter().any(|l| l.contains("out-")), "{err:?}");
}

#[cfg(unix)]
#[test]
fn jobs_never_split_a_line_across_commands() {
    let script = "i=0; while [ $i -lt 200 ]; do printf '%0500d\\n' $0; i=$((i+1)); done";
    let commands: Vec<_> = ["1", "2", "3", "4"]
        .iter()
        .map(|n| sh(script, &[n]))
        .collect();

    let output = run(&["-j", "4"], &commands);

    assert!(output.status.success(), "{output:?}");
    let out = lines(&output.stdout);
    assert_eq!(out.len(), 800);
    for line in out {
        assert_eq!(line.len(), 500, "{line}");
        assert!(line[..499].bytes().all(|b| b == b'0'), "{line}");
        assert!(matches!(line.as_bytes()[499], b'1'..=b'4'), "{line}");
    }
}

#[cfg(unix)]
#[test]
fn jobs_group_each_commands_output_until_it_finishes() {
    let script = "for i in 1 2 3; do echo $0-$i; sleep 0.1; done; echo $0-err >&2";

    let output = run(&["-j", "2"], &[sh(script, &["a"]), sh(script, &["b"])]);

    assert!(output.status.success(), "{output:?}");
    let out = lines(&output.stdout);
    assert!(
        out == ["a-1", "a-2", "a-3", "b-1", "b-2", "b-3"]
            || out == ["b-1", "b-2", "b-3", "a-1", "a-2", "a-3"],
        "{out:?}"
    );
    let mut err = lines(&output.stderr);
    err.sort();
    assert_eq!(err, ["a-err", "b-err"]);
}

#[cfg(unix)]
#[test]
fn jobs_hold_large_output_whole_and_contiguous() {
    let script = "head -c 5000000 /dev/zero | tr '\\0' $0 | fold -w 99";

    let output = run(&["-j", "2"], &[sh(script, &["a"]), sh(script, &["b"])]);

    assert!(output.status.success(), "{output:?}");
    let out = lines(&output.stdout);
    assert_eq!(out.iter().map(String::len).sum::<usize>(), 10_000_000);
    let (first, second) = out.split_at(out.len() / 2);
    for half in [first, second] {
        let letter = &half[0][..1];
        assert!(
            half.iter()
                .all(|line| line.bytes().all(|b| b == letter.as_bytes()[0]))
        );
    }
    assert_ne!(first[0], second[0]);
}

#[cfg(unix)]
#[test]
fn jobs_write_each_commands_stdout_then_its_stderr() {
    let directory = tempfile::tempdir().unwrap();
    let combined = directory.path().join("combined");
    let file = fs::File::create(&combined).unwrap();
    let script = "echo $0-err >&2; echo $0-out1; sleep 0.1; echo $0-out2";

    let mut command = command(&["-j", "2"]);
    command
        .stdin(Stdio::piped())
        .stdout(file.try_clone().unwrap())
        .stderr(file);
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(jsonl(&[sh(script, &["a"]), sh(script, &["b"])]).as_bytes())
        .unwrap();
    let status = child.wait().unwrap();

    assert!(status.success());
    let text = fs::read_to_string(combined).unwrap();
    let group = |name: &str| format!("{name}-out1\n{name}-out2\n{name}-err\n");
    assert!(
        text == group("a") + &group("b") || text == group("b") + &group("a"),
        "{text}"
    );
}

#[cfg(unix)]
#[test]
fn jobs_write_commands_in_the_order_they_finish() {
    let output = run(
        &["-j", "2"],
        &[sh("sleep 0.5; echo slow", &[]), sh("echo fast", &[])],
    );

    assert_stdout(output, "fast\nslow\n");
}

#[cfg(unix)]
#[test]
fn jobs_write_output_as_it_arrives_and_warn_once_without_temporary_files() {
    let directory = tempfile::tempdir().unwrap();
    let script = "echo out $0; echo err $0 >&2";

    let mut command = command(&["-j", "2"]);
    command.env("TMPDIR", directory.path().join("missing"));
    let output = output(
        command,
        &jsonl(&[sh(script, &["wasm32"]), sh(script, &["x86_64"])]),
    );

    assert!(output.status.success(), "{output:?}");
    let mut out = lines(&output.stdout);
    out.sort();
    assert_eq!(out, ["out wasm32", "out x86_64"]);
    let err = lines(&output.stderr);
    let warnings = err
        .iter()
        .filter(|line| line.starts_with("warning:"))
        .count();
    assert_eq!(warnings, 1, "{err:?}");
    assert!(err.contains(&"err wasm32".to_owned()), "{err:?}");
    assert!(err.contains(&"err x86_64".to_owned()), "{err:?}");
}

#[cfg(unix)]
#[test]
fn a_missing_final_newline_does_not_join_two_commands() {
    let output = run(
        &[],
        &[
            sh("printf a; printf x >&2", &[]),
            sh("printf b; printf y >&2", &[]),
        ],
    );

    assert_eq!(String::from_utf8(output.stderr.clone()).unwrap(), "x\ny\n");
    assert_stdout(output, "a\nb\n");
}

#[cfg(unix)]
#[test]
fn jobs_stop_when_a_failed_command_exits_while_its_output_is_still_open() {
    // The first command exits at once, but a background sleep keeps its
    // output open for three seconds. The second frees its worker after one.
    let directory = tempfile::tempdir().unwrap();

    let output = run_in(
        directory.path(),
        &["--jobs", "2"],
        &[
            sh("sleep 3 & exit 4", &[]),
            sh("sleep 1", &[]),
            sh("touch third", &[]),
        ],
    );

    assert_eq!(output.status.code(), Some(4), "{output:?}");
    assert!(!directory.path().join("third").exists());
}

#[cfg(unix)]
#[test]
fn jobs_summarise_failed_commands_on_stderr() {
    let script = "echo tail-$0; exit $0";

    let output = run(
        &["--jobs", "2", "--keep-going"],
        &[sh(script, &["0"]), sh(script, &["6"])],
    );

    assert_eq!(output.status.code(), Some(6), "{output:?}");
    let mut printed = lines(&output.stdout);
    printed.sort();
    assert_eq!(printed, ["tail-0", "tail-6"]);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!stderr.contains('\x1b'), "{stderr:?}");
    assert_eq!(
        lines(stderr.as_bytes()),
        ["✗ sh -c 'echo tail-$0; exit $0' 6 (exit status: 6)"]
    );
}

#[cfg(unix)]
#[test]
fn logs_hold_raw_unprefixed_lines() {
    let directory = tempfile::tempdir().unwrap();

    let output = run_logged(directory.path(), &["-j", "2"], &echoes(&["hi a", "hi b"]));

    assert!(output.status.success(), "{output:?}");
    let [run] = &run_dirs(directory.path())[..] else {
        panic!("expected one run directory");
    };
    assert_eq!(
        fs::read_to_string(run.join("1.log")).unwrap(),
        "$ echo 'hi a'\nhi a\n"
    );
}

#[cfg(unix)]
#[test]
fn a_long_line_is_split_on_screen_and_whole_in_the_log() {
    let directory = tempfile::tempdir().unwrap();
    let script = "head -c 200000 /dev/zero | tr '\\0' $0";

    let output = run_logged(directory.path(), &["-j", "2"], &[sh(script, &["a"])]);

    assert!(output.status.success(), "{output:?}");
    let out = lines(&output.stdout);
    assert_eq!(
        out.len(),
        4,
        "{:?}",
        out.iter().map(String::len).collect::<Vec<_>>()
    );
    let joined: String = out.concat();
    assert_eq!(joined, "a".repeat(200_000));
    let [run] = &run_dirs(directory.path())[..] else {
        panic!("expected one run directory");
    };
    let log = fs::read_to_string(run.join("1.log")).unwrap();
    let (_, body) = log.split_once('\n').unwrap();
    assert_eq!(body, "a".repeat(200_000));
}

#[cfg(unix)]
#[test]
fn progress_sends_output_to_the_logs_and_repeats_the_tail_of_failures() {
    let directory = tempfile::tempdir().unwrap();
    let script = "echo tail-$0; exit $0";

    let output = run_logged(
        directory.path(),
        &["--progress", "--keep-going"],
        &[sh(script, &["0"]), sh(script, &["6"])],
    );

    assert_eq!(output.status.code(), Some(6), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!stderr.contains('\x1b'), "{stderr:?}");
    let lines: Vec<_> = stderr.lines().collect();
    assert!(
        lines[0].starts_with("✓ sh -c 'echo tail-$0; exit $0' 0 "),
        "{stderr}"
    );
    assert!(
        lines[1].starts_with("✗ sh -c 'echo tail-$0; exit $0' 6  exit status: 6"),
        "{stderr}"
    );
    assert!(lines.contains(&"tail-6"), "{stderr}");
    assert!(!lines.contains(&"tail-0"), "{stderr}");
    let [run] = &run_dirs(directory.path())[..] else {
        panic!("expected one run directory");
    };
    assert_eq!(
        fs::read_to_string(run.join("1.log")).unwrap(),
        "$ sh -c 'echo tail-$0; exit $0' 0\ntail-0\n"
    );
}

#[cfg(unix)]
#[test]
fn progress_shows_only_the_last_lines_of_a_large_failed_log() {
    let directory = tempfile::tempdir().unwrap();
    let script = "i=0; while [ $i -lt 40000 ]; do echo line-$i; i=$((i+1)); done; exit $0";

    let output = run_logged(directory.path(), &["--progress"], &[sh(script, &["1"])]);

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    let lines: Vec<_> = stderr.lines().collect();
    assert!(lines.contains(&"line-39999"), "{stderr}");
    assert!(lines.contains(&"line-39990"), "{stderr}");
    assert!(!lines.contains(&"line-39989"), "{stderr}");
}

#[cfg(unix)]
#[test]
fn progress_without_a_log_dir_warns_and_discards_output() {
    let directory = tempfile::tempdir().unwrap();

    let output = run_in(
        directory.path(),
        &["--progress"],
        &[sh("echo secret; echo oops >&2; exit $0", &["3"])],
    );

    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(
        lines[0],
        "warning: no log directory set, command output is discarded; use --log-dir to keep it"
    );
    assert!(
        !lines.contains(&"secret") && !lines.contains(&"oops"),
        "{stderr}"
    );
    assert!(
        lines.last().unwrap().contains("rerun with --log-dir"),
        "{stderr}"
    );
    assert!(!directory.path().join("logs").exists());
}

#[test]
fn one_job_prints_exactly_what_several_jobs_print() {
    let commands = echoes(&["wasm32", "x86_64"]);
    let run = |jobs: &str| {
        let output = run(&["-j", jobs], &commands);
        assert!(output.status.success(), "{output:?}");
        output
    };

    let one = run("1");

    assert_eq!(
        String::from_utf8(one.stdout.clone()).unwrap(),
        "wasm32\nx86_64\n"
    );
    assert!(one.stderr.is_empty(), "{one:?}");
    let two = run("2");
    let mut lines: Vec<_> = two.stdout.split(|&b| b == b'\n').collect();
    lines.sort();
    let mut expected: Vec<_> = one.stdout.split(|&b| b == b'\n').collect();
    expected.sort();
    assert_eq!(lines, expected);
}

#[cfg(unix)]
mod signals {
    use super::*;
    use std::process::{Child, ExitStatus};
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    const WAIT: Duration = Duration::from_secs(15);

    /// Starts `vai --jobs 2` over two commands that run `script` with
    /// `a` or `b` as `$0` and `dir` as `$1`.
    fn spawn_vai(dir: &Path, script: &str, grace_ms: &str) -> Child {
        let dir = dir.to_str().unwrap();
        let mut child = command(&["--jobs", "2"])
            .env("VAI_GRACE_MS", grace_ms)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let input = jsonl(&[sh(script, &["a", dir]), sh(script, &["b", dir])]);
        // Dropping the pipe closes vai's input, so it starts running.
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child
    }

    fn fixture() -> (TempDir, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let pids = directory.path().join("pids");
        fs::create_dir(&pids).unwrap();
        (directory, pids)
    }

    fn signal(pid: u32, name: &str) {
        let status = Command::new("kill")
            .arg(format!("-{name}"))
            .arg(pid.to_string())
            .status()
            .unwrap();
        assert!(status.success());
    }

    fn alive(pid: u32) -> bool {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    }

    /// The pids the two commands wrote, once both have.
    fn recorded_pids(dir: &Path) -> Vec<u32> {
        let start = Instant::now();
        loop {
            let pids: Vec<u32> = ["a", "b"]
                .iter()
                .filter_map(|name| fs::read_to_string(dir.join(name)).ok())
                .filter_map(|text| text.trim().parse().ok())
                .collect();
            if pids.len() == 2 {
                return pids;
            }
            assert!(start.elapsed() < WAIT, "commands never recorded their pids");
            sleep(Duration::from_millis(20));
        }
    }

    fn wait_exit(child: &mut Child) -> ExitStatus {
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            assert!(start.elapsed() < WAIT, "vai did not exit");
            sleep(Duration::from_millis(20));
        }
    }

    /// The lines vai wrote to its stdout, sorted, once it has exited.
    fn stdout_lines(child: &mut Child) -> Vec<String> {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut text).unwrap();
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        lines.sort();
        lines
    }

    #[track_caller]
    fn assert_gone(pids: &[u32]) {
        let start = Instant::now();
        while pids.iter().any(|&pid| alive(pid)) {
            assert!(start.elapsed() < WAIT, "processes {pids:?} are still alive");
            sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn sigterm_terminates_running_commands_and_writes_their_output() {
        let (_directory, pids) = fixture();
        let mut vai = spawn_vai(
            &pids,
            "echo started-$0; echo $$ > \"$1/$0\"; exec sleep 60",
            "5000",
        );
        let children = recorded_pids(&pids);

        let start = Instant::now();
        signal(vai.id(), "TERM");

        assert_eq!(wait_exit(&mut vai).code(), Some(130));
        assert!(start.elapsed() < Duration::from_secs(4));
        assert_gone(&children);
        assert_eq!(stdout_lines(&mut vai), ["started-a", "started-b"]);
    }

    #[test]
    fn sighup_terminates_running_commands() {
        let (_directory, pids) = fixture();
        let mut vai = spawn_vai(&pids, "echo $$ > \"$1/$0\"; exec sleep 60", "5000");
        let children = recorded_pids(&pids);

        signal(vai.id(), "HUP");

        assert_eq!(wait_exit(&mut vai).code(), Some(130));
        assert_gone(&children);
    }

    #[test]
    fn grandchildren_are_terminated_too() {
        let (_directory, pids) = fixture();
        let mut vai = spawn_vai(&pids, "sleep 60 & echo $! > \"$1/$0\"; wait", "5000");
        let grandchildren = recorded_pids(&pids);

        signal(vai.id(), "TERM");

        assert_eq!(wait_exit(&mut vai).code(), Some(130));
        assert_gone(&grandchildren);
    }

    #[test]
    fn a_descendant_outliving_its_leader_is_still_killed() {
        let (_directory, pids) = fixture();
        // The leader exits on SIGTERM; its child ignores it and keeps the
        // output pipes open.
        let mut vai = spawn_vai(
            &pids,
            "sh -c 'trap \"\" TERM; echo $$ > \"$0/$1\"; while :; do sleep 1; done' \"$1\" \"$0\" & wait",
            "300",
        );
        let descendants = recorded_pids(&pids);

        signal(vai.id(), "TERM");

        assert_eq!(wait_exit(&mut vai).code(), Some(130));
        assert_gone(&descendants);
    }

    #[test]
    fn a_command_ignoring_sigterm_is_killed_after_the_grace_period() {
        let (_directory, pids) = fixture();
        let mut vai = spawn_vai(
            &pids,
            "trap '' TERM; echo $$ > \"$1/$0\"; while :; do sleep 1; done",
            "300",
        );
        let children = recorded_pids(&pids);

        let start = Instant::now();
        signal(vai.id(), "TERM");

        assert_eq!(wait_exit(&mut vai).code(), Some(130));
        assert!(start.elapsed() >= Duration::from_millis(300));
        assert_gone(&children);
    }

    #[test]
    fn a_second_signal_kills_at_once_and_still_writes_the_output() {
        let (_directory, pids) = fixture();
        let mut vai = spawn_vai(
            &pids,
            "trap '' TERM; echo started-$0; echo $$ > \"$1/$0\"; while :; do sleep 1; done",
            "60000",
        );
        let children = recorded_pids(&pids);

        let start = Instant::now();
        signal(vai.id(), "TERM");
        sleep(Duration::from_millis(200));
        signal(vai.id(), "TERM");

        assert_eq!(wait_exit(&mut vai).code(), Some(130));
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_gone(&children);
        assert_eq!(stdout_lines(&mut vai), ["started-a", "started-b"]);
    }
}
