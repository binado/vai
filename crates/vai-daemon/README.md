# vai-daemon

The [vai](https://github.com/binado/vai) job daemon: the job state, the scheduling
policy that starts queued jobs under a shared CPU budget (FIFO with backfill), the
job records and logs it keeps on disk, and the server that answers clients over a
Unix socket and recovers its jobs after a crash. The `vai` binary runs it as
`vai daemon`. Unix only.

## License

Licensed under the MIT License. See [LICENSE](LICENSE) for details.
