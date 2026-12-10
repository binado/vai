//! `vai run` and the argument checks of the other subcommands, with the real
//! binary and a daemon of its own.

mod common;

use std::fs;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::Home;
use serde_json::Value;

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

fn echoes(names: &[&str]) -> Vec<Argv> {
    names.iter().map(|name| argv(&["echo", name])).collect()
}

/// `vai run` over `commands` on standard input.
fn run(home: &Home, arguments: &[&str], commands: &[Argv]) -> Output {
    run_text(home, arguments, &jsonl(commands))
}

fn run_text(home: &Home, arguments: &[&str], input: &str) -> Output {
    let mut all = vec!["run"];
    all.extend_from_slice(arguments);
    home.with_input(&all, input)
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

#[track_caller]
fn assert_stdout(output: &Output, expected: &str) {
    assert!(output.status.success(), "{}", stderr(output));
    assert_eq!(stdout(output), expected);
}

#[track_caller]
fn assert_failure(output: &Output, code: i32, message: &str) {
    assert_eq!(output.status.code(), Some(code), "{}", stderr(output));
    assert!(stderr(output).contains(message), "{}", stderr(output));
}

// Input

#[test]
fn reads_commands_from_standard_input() {
    let home = Home::new();
    assert_stdout(&run(&home, &[], &echoes(&["a", "b"])), "a\nb\n");
}

#[test]
fn a_dash_reads_standard_input() {
    let home = Home::new();
    assert_stdout(&run(&home, &["-"], &echoes(&["a", "b"])), "a\nb\n");
}

#[test]
fn reads_commands_from_a_file() {
    let home = Home::new();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("commands.jsonl");
    fs::write(&path, jsonl(&echoes(&["a", "b"]))).unwrap();

    // Standard input is ignored when a file is given.
    let output = home.with_input(
        &["run", path.to_str().unwrap()],
        &jsonl(&echoes(&["stdin"])),
    );

    assert_stdout(&output, "a\nb\n");
}

#[test]
fn a_missing_file_is_an_error() {
    let home = Home::new();
    assert_failure(
        &run_text(&home, &["/nonexistent/vai-commands.jsonl"], ""),
        1,
        "failed to read `/nonexistent/vai-commands.jsonl`",
    );
}

#[test]
fn empty_input_runs_nothing_and_does_not_start_the_daemon() {
    let home = Home::new();
    assert_stdout(&run_text(&home, &[], "\n  \n"), "");
    assert!(!home.state().exists());
}

#[test]
fn blank_lines_are_skipped_but_counted() {
    let home = Home::new();
    let input = "\n[\"echo\",\"a\"]\n   \n\t\r\n[\"echo\",\"b\"]\n\n[\"echo\",1]\n";

    assert_failure(&run_text(&home, &[], input), 1, "line 7:");
    assert_stdout(
        &run_text(&home, &[], "\n[\"echo\",\"a\"]\n   \n\r\n[\"echo\",\"b\"]"),
        "a\nb\n",
    );
}

#[test]
fn crlf_line_endings_are_accepted() {
    let home = Home::new();
    assert_stdout(
        &run_text(&home, &[], "[\"echo\",\"a\"]\r\n[\"echo\",\"b\"]\r\n"),
        "a\nb\n",
    );
}

#[test]
fn a_bad_line_queues_nothing() {
    let home = Home::new();
    for (line, message) in [
        ("[]", "line 2: no program: the array is empty"),
        (
            "[\"echo\", \"a\"",
            "line 2: not a JSON array of strings: EOF while parsing a list",
        ),
        (
            "[\"echo\", 1]",
            "line 2: not a JSON array of strings: invalid type: integer `1`, expected a string at column 10",
        ),
        (
            "[\"echo\",\"a\\u0000b\"]",
            "line 2: argument cannot be represented in shell syntax",
        ),
    ] {
        let input = format!("[\"touch\",\"ran\"]\n{line}\n");
        assert_failure(&run_text(&home, &[], &input), 1, message);
    }
    assert!(!home.state().exists(), "nothing reached the daemon");
}

#[test]
fn every_line_must_be_an_array_of_strings() {
    let home = Home::new();
    for line in [
        r#"{"program":"echo"}"#,
        r#""echo a""#,
        r#"["echo",null]"#,
        r#"["echo",["a"]]"#,
        r#"["echo"]["a"]"#,
        "echo a",
    ] {
        assert_failure(
            &run_text(&home, &[], line),
            1,
            "line 1: not a JSON array of strings",
        );
    }
}

#[test]
fn a_newline_in_an_argument_stays_one_argument() {
    let home = Home::new();
    // `printf` writes the JSON escape `\n`, which vai decodes into a newline.
    let input = r#"["sh","-c","printf \"<%s>\" \"$0\"","a\nb"]"#;

    // vai ends the command's unterminated last line.
    assert_stdout(&run_text(&home, &[], input), "<a\nb>\n");
}

// Arguments

#[test]
fn flags_of_the_old_runner_are_usage_errors() {
    let home = Home::new();
    for flags in [
        &["-j", "2"][..],
        &["--jobs", "2"],
        &["--keep-going"],
        &["--progress"],
        &["--log-dir", "logs"],
        &["--json"],
        &["--", "echo", "hi"],
        &["a.jsonl", "b.jsonl"],
        &["--cpus", "0"],
        &["--threads", "x"],
    ] {
        assert_eq!(
            run_text(&home, flags, "").status.code(),
            Some(2),
            "{flags:?}"
        );
    }
}

#[test]
fn bare_vai_is_a_usage_error_and_lists_the_subcommands() {
    let home = Home::new();
    let output = home.with_input(&[], "");
    assert_eq!(output.status.code(), Some(2));
    for name in ["run", "add", "ps", "wait", "cancel", "daemon", "tui"] {
        assert!(
            stderr(&output).contains(name),
            "{name}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn the_old_names_are_hidden_aliases() {
    let home = Home::new();
    let help = home.with_input(&[], "");
    for old in ["submit", "resubmit"] {
        assert!(!stderr(&help).contains(old), "{}", stderr(&help));
    }
    let id = home.json(&["submit", "--json", "--", "true"])["id"]
        .as_u64()
        .unwrap();
    home.until("the job ends", || home.state_of(id) == "succeeded");
    let output = home.vai(&["resubmit", "--stale"]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn daemon_subcommand_arguments_are_checked() {
    let home = Home::new();
    for arguments in [
        &["add"][..],
        &["add", "echo"],
        &["add", "--cpus", "0", "--", "true"],
        &["add", "--threads", "0", "--", "true"],
        &["add", "--array", "x", "--max-running", "2"],
        &["add", "--array", "a/b"],
        &["add", "--array", "123"],
        &["add", "--array", "grid", "--", "true"],
        &["requeue"],
        &["requeue", "--stale", "3"],
        &["show"],
        &["show", "grid.x"],
        &["wait"],
        &["wait", "1", "--timeout", "10w"],
        &["wait", "1", "--timeout", "m"],
        &["clean", "--older-than", "d"],
        &["clean", "grid.x"],
        &["cancel"],
        &["daemon", "launch"],
        &["daemon", "--cpus", "0"],
    ] {
        assert_eq!(
            home.with_input(arguments, "").status.code(),
            Some(2),
            "{arguments:?}"
        );
    }
}

// Running

#[test]
fn arguments_are_passed_without_a_shell() {
    let home = Home::new();
    assert_stdout(
        &run(
            &home,
            &[],
            &[sh(
                r#"printf '<%s>\n' "$@""#,
                &["argv", "--", "a;b", "two words", "$HOME", "*"],
            )],
        ),
        "<-->\n<a;b>\n<two words>\n<$HOME>\n<*>\n",
    );
}

#[test]
fn output_comes_in_input_order_whichever_command_ends_first() {
    let home = Home::new();
    assert_stdout(
        &run(
            &home,
            &[],
            &[sh("sleep 0.3; echo slow", &[]), argv(&["echo", "fast"])],
        ),
        "slow\nfast\n",
    );
}

#[test]
fn each_commands_output_is_whole_stdout_then_stderr() {
    let home = Home::new();
    let output = run(
        &home,
        &[],
        &[
            sh("echo out1; echo err1 >&2; echo out1b", &[]),
            sh("echo out2; echo err2 >&2", &[]),
        ],
    );
    assert!(output.status.success());
    assert_eq!(stdout(&output), "out1\nout1b\nout2\n");
    assert_eq!(stderr(&output), "err1\nerr2\n");
}

#[test]
fn a_missing_final_newline_does_not_join_two_commands() {
    let home = Home::new();
    assert_stdout(
        &run(
            &home,
            &[],
            &[argv(&["printf", "a"]), argv(&["printf", "b"])],
        ),
        "a\nb\n",
    );
}

#[test]
fn standard_input_of_the_commands_is_not_vais() {
    let home = Home::new();
    // `cat` would otherwise wait for the rest of vai's own input.
    assert_stdout(
        &run(&home, &[], &[argv(&["cat"]), argv(&["echo", "after"])]),
        "after\n",
    );
}

#[test]
fn exit_codes_and_signals_propagate() {
    let home = Home::new();
    assert_eq!(run(&home, &[], &[sh("exit 7", &[])]).status.code(), Some(7));
    assert_eq!(
        run(&home, &[], &[sh("kill -TERM $$", &[])]).status.code(),
        Some(128 + 15)
    );
}

#[test]
fn every_command_runs_and_the_first_failure_in_input_order_sets_the_status() {
    let home = Home::new();
    let directory = tempfile::tempdir().unwrap();
    let marker = |name: &str| directory.path().join(name);
    let touch = |name: &str| format!("touch '{}'", marker(name).display());

    let output = run(
        &home,
        &[],
        &[
            sh(&format!("sleep 0.3; {}; exit 3", touch("a")), &[]),
            sh(&format!("{}; exit 5", touch("b")), &[]),
            sh(&touch("c"), &[]),
        ],
    );

    // The second command fails first in time, but the first in the input decides.
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    for name in ["a", "b", "c"] {
        assert!(marker(name).exists(), "{name}");
    }
    let report = stderr(&output);
    assert!(report.contains("✗ sh -c") && report.contains("(exit status: 3)"));
    assert!(report.contains("(exit status: 5)"));
    assert_eq!(report.lines().count(), 2, "{report}");
}

#[test]
fn a_missing_program_is_a_failure_with_status_1() {
    let home = Home::new();
    let output = run(
        &home,
        &[],
        &[argv(&["vai-no-such-program"]), argv(&["echo", "after"])],
    );
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stdout(&output), "after\n");
    assert!(stderr(&output).contains("✗ vai-no-such-program (failed)"));
}

#[test]
fn the_commands_share_the_daemons_budget() {
    let home = Home::new();
    let marker = tempfile::tempdir().unwrap().keep().join("b");
    let marker = marker.to_str().unwrap();
    // Each takes the whole budget of 4 CPUs, so they run one after the other:
    // with the default 1 CPU the second would create the marker while the
    // first sleeps.
    let output = run(
        &home,
        &["--cpus", "4"],
        &[
            sh(&format!("sleep 0.5; test ! -e {marker}"), &[]),
            sh(&format!("touch {marker}"), &[]),
        ],
    );
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn the_jobs_are_an_array_the_other_commands_can_see() {
    let home = Home::new();
    let output = run(
        &home,
        &["--label", "batch", "--session", "s1"],
        &echoes(&["a", "b"]),
    );
    assert!(output.status.success());

    let jobs = home.json(&["ps", "--all", "--json"]);
    let jobs = jobs.as_array().unwrap();
    assert_eq!(jobs.len(), 2);
    for (index, job) in jobs.iter().enumerate() {
        assert!(job["array"].as_str().unwrap().starts_with("run-"));
        assert_eq!(job["index"], index);
        assert_eq!(job["state"], "succeeded");
        assert_eq!(job["label"], "batch");
        assert_eq!(job["session"], "s1");
    }
    let name = jobs[0]["array"].as_str().unwrap();
    assert_eq!(home.ok(&["logs", &format!("{name}.1")]), "b\n");
}

// Interrupts

/// The ids of the jobs of the `run-` array, once `count` are running.
fn running(home: &Home, count: usize) {
    home.until("the jobs to run", || {
        let jobs: Value = home.json(&["ps", "--all", "--json"]);
        jobs.as_array()
            .unwrap()
            .iter()
            .filter(|job| job["state"] == "running")
            .count()
            == count
    });
}

fn spawn_run(home: &Home, commands: &[Argv]) -> std::process::Child {
    let mut child = home
        .command(&["run"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), jsonl(commands).as_bytes())
        .unwrap();
    child
}

fn interrupt(child: &std::process::Child) {
    let status = Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn an_interrupt_cancels_the_array_and_exits_130() {
    let home = Home::new();
    let child = spawn_run(
        &home,
        &[sh("echo started; sleep 30", &[]), sh("sleep 30", &[])],
    );
    running(&home, 2);

    interrupt(&child);
    let started = Instant::now();
    let output = child.wait_with_output().unwrap();

    assert_eq!(output.status.code(), Some(130), "{}", stderr(&output));
    assert!(started.elapsed() < Duration::from_secs(20));
    // What the commands wrote before they were stopped is still shown.
    assert_eq!(stdout(&output), "started\n");
    let jobs = home.json(&["ps", "--all", "--json"]);
    for job in jobs.as_array().unwrap() {
        assert_eq!(job["state"], "cancelled");
    }
}

#[test]
fn a_second_interrupt_exits_without_waiting_for_the_jobs() {
    let home = Home::new();
    // A job that ignores SIGTERM outlasts the daemon's grace for a while.
    let child = spawn_run(&home, &[sh("trap '' TERM; sleep 30", &[])]);
    running(&home, 1);

    interrupt(&child);
    std::thread::sleep(Duration::from_millis(300));
    interrupt(&child);
    let started = Instant::now();
    let output = child.wait_with_output().unwrap();

    assert_eq!(output.status.code(), Some(130));
    assert!(started.elapsed() < Duration::from_secs(3));
}
