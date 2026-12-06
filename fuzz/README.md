# Fuzzing

Coverage-guided fuzzing of the response parsers with [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) (libFuzzer).

The `response` target feeds arbitrary bytes, split into arbitrary reads and followed by EOF, to `http11_send`, `http10_send` and `Http11ChunksReadStream`, each run by a pump over io-free's network vocabulary, with fuzzed head and body limits. Its oracle is that whatever a server sends, the coroutines answer or fail, never panic, never keep asking for reads after EOF, and never return a body (or a chunk piece) larger than their limit.

The same reads are fed to `SseFrameParser`, the two limits serving as its line and event limits, and no event may exceed a limit.

Each parser then gets the same bytes in one read, and must return the same response, events or failure as with the split reads. The chunk decoder hands chunk data over as it comes, so its pieces follow the reads: it must return the same bytes and the same end, the bytes of a body ending on a failure being a prefix of one another (a split read hands over the start of a chunk whose terminator then fails).

Each read is also parsed as a challenge list by `HttpChallenge::parse_all`, which must not panic nor return a scheme or a parameter without a name.

cargo-fuzz needs a nightly toolchain, which the `fuzz` devShell of the repository flake carries along with cargo-fuzz itself. Bound a run with the libFuzzer flags after the `--` separator:

```sh
nix develop .#fuzz --command bash -c "cargo fuzz run response -- -max_total_time=60"
```

New interesting inputs land in `fuzz/corpus/response/` and crashes in `fuzz/artifacts/response/` (both gitignored), from where a crash is replayed with `cargo fuzz run response fuzz/artifacts/response/<file>`.
