//! The client against a fake daemon that answers what the test says, to
//! check what it sends and how it takes what comes back.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use vai_api::{
    Argv, Client, Error, Handshake, JobId, PROTOCOL_VERSION, Paths, Request, RequestError,
    Response, SubmitOptions, Target,
};

fn argv(words: &[&str]) -> Argv {
    Argv::new(words.iter().map(|word| (*word).to_owned()).collect()).unwrap()
}

/// A state directory with a socket nobody listens on yet.
struct Fake {
    dir: TempDir,
}

impl Fake {
    fn new() -> Self {
        // Short, so the socket path fits in `sun_path`.
        Self {
            dir: tempfile::Builder::new().tempdir_in("/tmp").unwrap(),
        }
    }

    fn paths(&self) -> Paths {
        Paths::new(self.dir.path().to_owned())
    }

    fn client(&self) -> Client {
        // Never run: the fake answers before a client would start anything.
        Client::new(self.paths()).with_program("/nonexistent/vai")
    }

    /// Answers the first request of one connection with `answer`, after
    /// `handshake`, and returns what it received.
    fn serve(&self, handshake: Handshake, answer: Option<Response>) -> Arc<Mutex<Vec<Request>>> {
        let listener = UnixListener::bind(self.paths().socket()).unwrap();
        let received = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&received);
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let (reader, mut writer) = stream.into_split();
                let line = serde_json::to_string(&handshake).unwrap() + "\n";
                writer.write_all(line.as_bytes()).await.unwrap();
                let mut lines = BufReader::new(reader).lines();
                let Ok(Some(line)) = lines.next_line().await else {
                    continue;
                };
                seen.lock()
                    .unwrap()
                    .push(serde_json::from_str(&line).unwrap());
                if let Some(answer) = &answer {
                    let line = serde_json::to_string(answer).unwrap() + "\n";
                    writer.write_all(line.as_bytes()).await.unwrap();
                }
            }
        });
        received
    }
}

fn handshake() -> Handshake {
    Handshake::new(env!("CARGO_PKG_VERSION"))
}

#[tokio::test]
async fn no_daemon_is_not_running() {
    let fake = Fake::new();
    assert!(!fake.client().is_running().await.unwrap());
}

#[tokio::test]
async fn a_daemon_that_answers_is_running() {
    let fake = Fake::new();
    fake.serve(handshake(), None);
    assert!(fake.client().is_running().await.unwrap());
}

#[tokio::test]
async fn a_daemon_of_another_protocol_is_a_version_error() {
    let fake = Fake::new();
    let other: Handshake = serde_json::from_value(serde_json::json!({
        "daemon_version": "0.0.1",
        "protocol": PROTOCOL_VERSION + 1,
    }))
    .unwrap();
    fake.serve(other, None);
    let error = fake.client().show(Target::Job(JobId::new(1))).await;
    assert!(matches!(error, Err(Error::Version(_))), "{error:?}");
}

#[tokio::test]
async fn a_refusal_is_an_error() {
    let fake = Fake::new();
    let target = Target::Job(JobId::new(7));
    let refusal = RequestError::UnknownTarget {
        target: target.clone(),
    };
    fake.serve(handshake(), Some(refusal.clone().into()));
    let error = fake.client().show(target).await;
    assert!(
        matches!(error, Err(Error::Refused(ref got)) if *got == refusal),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_connection_closed_before_the_answer_is_daemon_gone() {
    let fake = Fake::new();
    fake.serve(handshake(), None);
    let error = fake.client().show(Target::Job(JobId::new(1))).await;
    assert!(matches!(error, Err(Error::DaemonGone)), "{error:?}");
}

#[tokio::test]
async fn an_answer_of_the_wrong_kind_is_a_protocol_error() {
    let fake = Fake::new();
    fake.serve(handshake(), Some(Response::ShuttingDown));
    let error = fake.client().show(Target::Job(JobId::new(1))).await;
    assert!(matches!(error, Err(Error::Protocol(_))), "{error:?}");
}

#[tokio::test]
async fn submit_sends_the_process_as_it_is_with_its_provenance() {
    let fake = Fake::new();
    let received = fake.serve(handshake(), Some(Response::Submitted { id: JobId::new(3) }));
    let cwd = PathBuf::from("/tmp");
    let options = SubmitOptions::new()
        .cwd(&cwd)
        .env(
            [("PATH", "/bin"), ("SECRET", "x")]
                .map(|(k, v)| (k.into(), v.into()))
                .into(),
        )
        .cpus(2.try_into().unwrap())
        .label("fit")
        .session("s");
    let id = fake
        .client()
        .submit(argv(&["true"]), options)
        .await
        .unwrap();
    assert_eq!(id, JobId::new(3));

    let received = received.lock().unwrap();
    let [Request::Submit(submit)] = received.as_slice() else {
        panic!("{received:?}");
    };
    assert_eq!(submit.cwd, cwd);
    assert_eq!(submit.cpus.get(), 2);
    assert_eq!(submit.label.as_deref(), Some("fit"));
    assert_eq!(submit.session.as_deref(), Some("s"));
    // The job gets the whole environment; the provenance keeps the allowlisted part.
    assert_eq!(submit.env.len(), 2);
    let provenance = submit.provenance.as_ref().expect("captured by default");
    assert_eq!(provenance.env().len(), 1);
    assert_eq!(provenance.env()["PATH"], "/bin");
}

#[tokio::test]
async fn no_provenance_sends_none() {
    let fake = Fake::new();
    let received = fake.serve(handshake(), Some(Response::Submitted { id: JobId::new(1) }));
    let options = SubmitOptions::new().no_provenance();
    fake.client()
        .submit(argv(&["true"]), options)
        .await
        .unwrap();
    let received = received.lock().unwrap();
    let [Request::Submit(submit)] = received.as_slice() else {
        panic!("{received:?}");
    };
    assert_eq!(submit.provenance, None);
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

#[tokio::test]
async fn the_provenance_records_the_checkout_and_whether_it_is_dirty() {
    let fake = Fake::new();
    let received = fake.serve(handshake(), Some(Response::Submitted { id: JobId::new(1) }));
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    std::fs::write(repo.path().join("a"), "one\n").unwrap();
    git(repo.path(), &["add", "a"]);
    git(repo.path(), &["commit", "-q", "-m", "first"]);

    let options = || SubmitOptions::new().cwd(repo.path());
    let client = fake.client();
    client.submit(argv(&["true"]), options()).await.unwrap();
    std::fs::write(repo.path().join("a"), "two\n").unwrap();
    client.submit(argv(&["true"]), options()).await.unwrap();

    let received = received.lock().unwrap();
    let checkouts: Vec<_> = received
        .iter()
        .map(|request| match request {
            Request::Submit(submit) => submit
                .provenance
                .as_ref()
                .and_then(|provenance| provenance.checkout_at_submission())
                .cloned()
                .expect("a checkout"),
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(!checkouts[0].is_dirty());
    assert!(checkouts[1].is_dirty());
    assert_eq!(checkouts[0].commit(), checkouts[1].commit());
    assert!(checkouts[1].diff().unwrap().contains("+two"));
}
