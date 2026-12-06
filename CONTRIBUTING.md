# Contributing guide

Thank you for investing your time in contributing to I/O HTTP.

Whether you are a human or an AI agent, read these in order before touching the code:

1. the [Pimalaya README](https://github.com/pimalaya) for what the project is and how its repositories stack;
2. the [Pimalaya CONTRIBUTING](https://github.com/pimalaya/.github/blob/master/CONTRIBUTING.md) guide, which chains to the shared architecture and guidelines;
3. the inline header documentation, starting with src/lib.rs (or src/main.rs): it is the architecture document of this crate;
4. the docs/ folder for the development history and living plans.

Everything below documents only what differs from the Pimalaya standards.

## Feature matrix

io-http follows the standard three-layer split. It picks no TLS provider: an application enables one on pimalaya-stream (`rustls-ring`, `rustls-aws` or `native-tls`), and the dev-dependencies enable `rustls-ring` for the tests and examples.

```sh
cargo build --no-default-features                    # vocabulary only, no std leak
cargo build --no-default-features --features client  # coroutines and the layer, no_std
cargo build                                          # std client on pimalaya-stream
```

## Examples

Three examples pump the coroutines themselves, the last one answering the layer with tokio sockets; `std_http11` uses the std client:

```sh
URL=http://example.com/ cargo run --example std_http10
URL=https://example.com/ cargo run --example tokio_http11
URL=https://example.com/ cargo run --example tokio_client
URL=https://example.com/ cargo run --example std_http11
```
