---
cairn: tasks
change: family-rulings-2026-12-07
---

# Tasks

- [x] Baseline at 3b6785f: 340 tests passed and 1 ignored (196 in src, 136 in tests/, 8 doc tests), guard 68 hits
- [x] src/client.rs split into client.rs (traits, `IO`), client/error.rs, client/std.rs; no re-export; examples, tests and src/coroutine.rs follow
- [x] Looked for a runtime-free connect part: none, so no client/connect.rs and no `connect` feature
- [x] src/scan.rs replaced by memchr at its four calls (src/rfc9112/chunk.rs twice for CRLF and once for `;`, src/sse/frame.rs for CR or LF and for `:`); `memchr` added to `client`
- [x] src/script.rs and tests/script/mod.rs merged into tests/scripted/mod.rs; 189 public-API tests moved to tests/, 5 private-item tests kept in src, the 2 tests of src/scan.rs gone with it, 1 test added for the CRLF search (`trailer_line_ends_at_a_crlf_never_at_a_bare_lf`)
- [x] Module headers and item order: guard at 0
- [x] Gate: tests, clippy, no-default and single-feature checks, docs, verify.sh, guard
- [x] Spec folded (std-client.md), log written, CHANGELOG, change archived

## Left

- The fuzz crate does not build, before this change too: fuzz/Cargo.lock pins io-free 45a7cce, which lacks the `ReadBufferNone` src/layer.rs uses since read-buffer-none. Moving that pin is a family re-lock, left to the owner.
