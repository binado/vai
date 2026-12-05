# vai-proto

The types shared by the [vai](https://github.com/binado/vai) job daemon and its
clients: job ids and states, targets (`12`, `grid.3`, `grid`), thread settings
(`auto|N|off`), the connection handshake, and the requests sent over the daemon's
socket as JSON Lines.

It does no I/O and has no async runtime, so any client can use it. The daemon itself
is still being built.

## License

Licensed under the MIT License. See [LICENSE](LICENSE) for details.
