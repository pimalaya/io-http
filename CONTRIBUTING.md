# Contributing guide

Thank you for investing your time in contributing to I/O HTTP.

Whether you are a human or an AI agent, read these in order before touching the code:

1. the [Pimalaya README](https://github.com/pimalaya) for what the project is and how its repositories stack;
2. the [Pimalaya CONTRIBUTING](https://github.com/pimalaya/.github/blob/master/CONTRIBUTING.md) guide, which chains to the shared architecture and guidelines;
3. the inline header documentation, starting with src/lib.rs (or src/main.rs): it is the architecture document of this crate;
4. the docs/ folder for the development history and living plans.

Everything below documents only what differs from the Pimalaya standards.

## Feature matrix

io-http builds no host and has no `std` feature: the commands run on the application's catalogue, whose net module picks the TLS provider. Below `client`, `connect` and `url` build alone; the tests run on two levels (GUIDELINES tests-002): unit tests in src/, the coroutines driven by hand in tests/ on the one hand driver (tests/scripted/mod.rs), and tests/proxy.rs against 3proxy in Docker; never on io-net-std, which depends on io-http.

```sh
cargo build --no-default-features                    # vocabulary only
cargo build --no-default-features --features connect # head reader and CONNECT, no URL parser
cargo build                                          # coroutines, layer and commands
```

## Examples

Two examples pump the coroutines themselves (`std_http10`, `tokio_http11`); `std_http11` and `tokio_client` run the commands on a catalogue whose net module they write, blocking with rustls and on tokio with tokio-rustls:

```sh
URL=http://example.com/ cargo run --example std_http10
URL=https://example.com/ cargo run --example tokio_http11
URL=https://example.com/ cargo run --example tokio_client
URL=https://example.com/ cargo run --example std_http11
```
