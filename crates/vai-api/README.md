# vai-api

The API of the [vai](https://github.com/binado/vai) job daemon: the types it speaks
(job ids and states, targets such as `12`, `grid.3` and `grid`, thread settings, the
handshake, and the requests and responses sent over its socket as JSON Lines) and,
with the default `client` feature, an async [`Client`](https://docs.rs/vai-api) built on
tokio. The `vai` CLI and `vai mcp` are thin layers over it, and so can be your own
program.

```rust,ignore
use vai_api::{Argv, Client, SubmitOptions, Target};

let client = Client::from_env()?;                       // the daemon of this user
let argv = Argv::new(vec!["python".into(), "fit.py".into()])?;
let id = client.submit(argv, SubmitOptions::new().label("fit")).await?;
let waited = client.wait(vec![Target::Job(id)], None).await?;
```

Every request starts the daemon if none listens, by running `vai daemon --detach`
(`Client::with_program` says which `vai`). `submit` records provenance (the git
checkout and an allowlist of the environment) unless `SubmitOptions::no_provenance`.
Without the `client` feature the crate does no I/O and has no async runtime.

## License

Licensed under the MIT License. See [LICENSE](LICENSE) for details.
