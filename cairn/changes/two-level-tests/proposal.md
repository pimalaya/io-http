---
cairn: change
id: two-level-tests
status: active
created: 2026-12-14
---

# Two levels of tests: unit tests in src/, integration tests on real things in tests/

## Why

GUIDELINES tests-002 (ruled 2026-12-14) and the family rulings 1 to 9 (io-free cairn/changes/family-two-level-tests) leave a crate two levels of tests. Unit tests live in src/, touch no network and drive a coroutine by hand. Integration tests live in tests/ and run production code through the public interface against real implementations: the test accounts, a real server in a local container (Stalwart, Radicale, maddy, 3proxy), the OS (a loopback socket to a real peer, a tempdir). A hand-written peer or host module is a fake. A test installing a process-global instrument stays in tests/, alone in its binary, driving by hand (ruling 9). A failure policy of a host or session is a pure decision a unit test covers. Integration gaps are to be filled (ruling 8).

io-http runs every test from tests/: 350 tests in 12 binaries (3 ignored, tests/proxy.rs), plus 6 pure unit tests in src/ (src/rfc3986/redact.rs 1, src/rfc9112/connect.rs 1, src/rfc9110/response.rs 4, counted only). This revision replaces the first inventory of 2026-12-14, written before rulings 2, 5, 6, 8 and 9 and before the correction on hand drivers: tests/scripted/mod.rs is a hand driver, tests/scripted/net.rs is the only fake. It changes no code.

## Hand driver or fake

- tests/scripted/mod.rs (405 lines, `#![allow(dead_code)]`, declared by every binary but proxy, messages and query): `script` (lines 109 to 165, each request checked against the next `Step`), `exchange`, `exchange_fixed`, `exchange_with` (168 to 203), `run`, `run_with` (206 to 309, every write taken, reads copied into `answer.spare`), `host` (312 to 386), `Step`, `Run`, `HostOptions`, `describe`, `show`. Each resumes a `Pump::<Net, _, _>` from the test and answers each yield in process with a canned reply: no socket, no peer, no catalogue. A HAND DRIVER: its tests are H (their place is family Q6).
- tests/scripted/net.rs (142 lines): `NetScripted`, a net module implementing `Serve<Net, V>` and `ServeAsync<Net, V>` that stands in for the host inside the `app!`/`app_async!` catalogues of tests/client.rs (lines 36 to 46) and tests/sse.rs `mod client` (line 345). A FAKE: it goes, with the tests that need it rewritten (F) or reclassified onto a fake-free target (D, U, P).
- In-file drivers, all hand drivers: tests/coroutine.rs `relay`, `follow` (`Pump` over `Http`), `well_known::probe`, `well_known::deciding`; tests/layer.rs `send_all`, `send_twice_lost_by`, `send_dropped_at_its_read`; tests/alloc.rs `receive`, `through_layer`; tests/proxy.rs `tunnel` (a `Pump` over `Net` answered from a real `std::net::TcpStream`, a host loop against a real peer).

## Summary

| Category | Count | Target |
|---|---|---|
| D, duplicate | 27 | delete, the covering test named |
| U, unit | 132 | a pure unit test of the named function; 112 of them (tests/messages.rs 58, tests/query.rs 16, tests/sse.rs parser 27, tests/coroutine.rs 10, tests/rfc9112.rs `redirect_only_from_redirect_statuses`) are already pure and only move to src/ |
| H, hand driver in tests/ | 144 | drives a coroutine by hand (tests/scripted/mod.rs, or in-file `Pump` loops); place open, family Q6 |
| P, policy | 29 | pure decisions of `HttpLayer`, P1 to P4 below (27 drive by hand today, 2 run on the fake) |
| G, global instrument | 8 | tests/alloc.rs 7 and tests/log.rs 1 stay in tests/, alone in their binaries; both drive by hand today, no rewrite |
| F, fake module | 7 | tests/client.rs 1 and tests/sse.rs `mod client` 6, on `NetScripted`: rewrite by hand |
| C, coroutine by hand needed | 0 | none: no test reaches a coroutine through an app pipeline |
| O, orchestration | 0 | io-http is a library |
| I, integration | 3 | tests/proxy.rs on 3proxy in Docker |
| K, keep otherwise | 0 | none |

19 tests run on the fake today (tests/client.rs 7, tests/sse.rs `mod client` 12): F 7, D 7, U 3, P 2. Once those are rewritten or moved, tests/scripted/net.rs goes.

Per test binary:

| File | Tests | D | U | H | P | G | F | I |
|---|---|---|---|---|---|---|---|---|
| tests/alloc.rs | 7 | 0 | 0 | 0 | 0 | 7 | 0 | 0 |
| tests/client.rs | 7 | 1 | 3 | 0 | 2 | 0 | 1 | 0 |
| tests/connect.rs | 20 | 0 | 6 | 14 | 0 | 0 | 0 | 0 |
| tests/coroutine.rs | 30 | 2 | 11 | 17 | 0 | 0 | 0 | 0 |
| tests/layer.rs | 35 | 1 | 1 | 6 | 27 | 0 | 0 | 0 |
| tests/log.rs | 1 | 0 | 0 | 0 | 0 | 1 | 0 | 0 |
| tests/messages.rs | 58 | 0 | 58 | 0 | 0 | 0 | 0 | 0 |
| tests/proxy.rs | 3 | 0 | 0 | 0 | 0 | 0 | 0 | 3 |
| tests/query.rs | 16 | 0 | 16 | 0 | 0 | 0 | 0 | 0 |
| tests/rfc1945.rs | 28 | 8 | 0 | 20 | 0 | 0 | 0 | 0 |
| tests/rfc9112.rs | 106 | 9 | 10 | 87 | 0 | 0 | 0 | 0 |
| tests/sse.rs | 39 | 6 | 27 | 0 | 0 | 0 | 6 | 0 |
| Total | 350 | 27 | 132 | 144 | 29 | 8 | 7 | 3 |

Changes from the first inventory: old C 158 became H 144, G 7 (tests/alloc.rs 6, tests/log.rs 1) and F 7; old U `request_body_copied_once` became G (it needs the counting allocator); old L 3 became I. D, P and the other U rows are unchanged.

After the change: tests/ holds tests/alloc.rs and tests/log.rs (G, each with its own copy of the driver if family Q6 moves the rest), tests/proxy.rs (I), the integration tests the gaps below add, and the H tests if family Q6 keeps them there. src/ holds the 6 + 132 U tests, the pure tables of P1 to P4, the 7 F rewrites, and the H tests if family Q6 moves them.

## Test code in production

None. No `#[cfg(test)]` item outside a test module (the one hit, src/rfc9112/connect.rs:195, opens `mod tests`), no seam, no test-only constructor, variant or constant in src/. Text pointing at test code:

- src/layer.rs:48 (1 line), "tests/client.rs runs this shape on a scripted catalogue."; goes with the fake, needs nothing else.
- src/lib.rs:10 (1 line), "in-memory tests" among the runtimes a host may be; harmless, reworded with the rest.
- cairn/spec/packaging.md:22, requirement "No host in the crate": "Its tests SHALL run the commands on test catalogues over scripted modules, never on io-net-std, which depends on io-http." It mandates the fake; a delta replaces it by the two levels (and keeps "never on io-net-std" if Q2 keeps the cycle rule).

## Test code in tests/ that is a fake

- tests/scripted/net.rs, lines 1 to 142 (`NetScripted` and its `Serve`/`ServeAsync` impls, `Module`, `Slot`), plus `pub mod net;` at tests/scripted/mod.rs:16. Used by tests/client.rs:36-46 (`blocking`, `futures` catalogues) and tests/sse.rs:345-349 (`client::blocking`) with its `app` and `open` helpers (tests/sse.rs:365-387).

No fake peer on a socket: tests/proxy.sh starts real 3proxy and an alpine/socat banner target (see Q1).

## Policies to extract (P)

The 29 P tests pin `HttpLayer`'s decisions through whole exchanges (27 by hand on `script`, 2 on the fake). The decisions sit in small private helpers of src/layer.rs (`is_lost`, `is_out_of_step`, `is_safe`, the match arms of `exchange`, `probe`, `checkin`, `discard`, `reclaim`); extracting them makes each a pure function a table-driven unit test covers.

- P1 `fn http_layer_after_error(err: &Http11SendError, reused: bool, seen: bool, method: &str) -> HttpLayerNext` with `enum HttpLayerNext { Reopen, Resend, Fail }`: out of step on a reused connection reopens for any method; lost (EOF, reset, failed write) on a reused connection before any response byte resends a safe method once; anything else fails. Covers the 13 keep-alive race tests and the out-of-step case of tests/client.rs.
- P2 `fn http_layer_probe_verdict(unread: bool, read: Option<Result<(), NetError>>) -> Result<bool, NetError>`: bytes or the end of stream already there find the connection closed; with the probe read on, `TimedOut` finds it alive, `Interrupted` fails, anything else finds it closed. Covers the reuse, reopen, stale-bytes and probe-off tests.
- P3 the pool bookkeeping of `HttpLayer` (`idle`, `streams`, `busy`, `stale`) as pure methods returning the handles to close: `checkout(&HttpOrigin) -> Option<HttpConnection>`, `checkin(HttpConnection, keep_alive: bool) -> Option<Handle>`, `stream_close(body_done: bool) -> keep or close`, `reclaim() -> Vec<Handle>` (busy handles of dropped runs become stale), `close_all() -> Vec<Handle>`. Covers one connection per origin and profile, keep-alive refusal, dropped runs and `close`.
- P4 `fn http_layer_discard(err: &Http11SendError) -> HttpDiscard` with `enum HttpDiscard { CloseNow, LeaveStale }`: an interrupted exchange leaves its handle stale, any other failure closes it now.

`HttpLayer`'s async methods then only sequence the requests a decision names; the 6 H tests of tests/layer.rs keep that sequencing pinned (Q5).

## Integration gaps (ruling 8)

Behaviours no test covers against a real implementation today:

- G1, an HTTP/1.1 exchange over a real socket: `HttpLayer::send` against Radicale in a local container (sized bodies, keep-alive reuse of one connection across requests, `Connection: close` honoured), and `http10_send` against the same server. Today only scripted reads cover `http11_send` and `http10_send`.
- G2, a server really closing an idle connection: the keep-alive race (P1 resend, P2 probe) against a container whose keep-alive timeout is short (Radicale behind its WSGI server, or Stalwart's HTTP listener), not only canned EOFs.
- G3, TLS and ALPN on `https`: an exchange with `http/1.1` offered over rustls, against Stalwart's HTTPS listener in a container (self-signed certificate trusted by the test) or a test account's public endpoint (Fastmail's `/.well-known/caldav`, no credentials needed).
- G4, the well-known probe on a real redirect: `http_well_known` for `caldav` and `carddav` against Radicale or Stalwart (both answer `/.well-known/` with a redirect), and against Fastmail's public well-known URIs.
- G5, chunked bodies and SSE on a real stream: `Http11ChunksReadStream` and `SseStream::open`/`read` against Stalwart's JMAP event source (`text/event-stream`, chunked) with a container test user.
- G6, the generated commands: `HttpRun`/`HttpRunAsync` (`io_free::run_traits!`) on a real catalogue over sockets. io-net-std depends on io-http, so a dev-dependency on it builds two io-http copies whose types do not meet: this gap is covered in io-net-std's own integration tests, or by a host written in tests/ (Q2).
- G7, `CONNECT` then TLS through the tunnel: tests/proxy.rs stops at the banner of a plain target; a tunnel to a TLS server (Stalwart in the same Docker network) would pin the bytes left past the head being handed to the TLS layer.

Each needs a std host: tests/proxy.rs already holds one (a `TcpStream` answering `Net` yields, plain TCP); TLS adds rustls as a dev-dependency (Q2).

## Owner questions

- Q1, tests/proxy.rs. The peer under test is real 3proxy (ruling 2 names it), but the tunnel's target is an alpine/socat container printing a fixed banner, and the host loop (`tunnel`, about 45 lines) is written in the test over a `std::net::TcpStream`. Kept as I as proposed, or must the target be a real server (Stalwart, Radicale; G7) for socat's banner not to count as a hand-written peer?
- Q2, the integration host. io-net-std cannot be a dev-dependency (two io-http copies). For G1 to G5 and G7, is a small std host in tests/ (copied per binary, `TcpStream` plus rustls, as tests/proxy.rs does for TCP) accepted as "production code through the public interface", or do these integration tests belong to io-net-std's tests/ (which hosts io-http on real sockets) and io-http keeps only tests/proxy.rs?
- Q3, `send_runs_as_a_send_future`. Pinning that an `HttpRunAsync` future is `Send` needs a catalogue type with a net module. In a src/ unit test that module would be a stub never run, which is a fake under tests-002. Assert `Send` on `HttpLayer::send` and `http_layer` futures instead (no catalogue), move the check to io-net-std (G6), or allow a never-run stub in a test module?
- Q4, `SseStream` shape (old Q7). `SseStream::open` and `read` take `&mut HttpLayer` and `Io<V: NetIo>` directly, so their F rewrites answer network requests through the layer. Over the `Http` vocabulary (`HttpStreamOpen`, `HttpStreamRead`, `HttpStreamClose`) they would be driven with canned `HttpStreamHead` and pieces, as `http_well_known` is. Worth the API change, or rewrite them over `NetIo` as they are?
- Q5, sequencing left to H (old Q6). Once P1 to P4 are pure, the order the layer asks requests in (close the lost connection before reconnecting, a write sent once, nothing connected before validation) stays pinned only by the 6 H tests of tests/layer.rs. Keep those 6, add one per decision branch that asks a request (resend, reopen, probe off), or keep the pure tables only?
- Family Q6 (not decided here): the 144 H tests and the G binaries' driver. If H moves to src/, tests/scripted/mod.rs (405 lines) becomes a test module (copied per module or once per crate) and tests/alloc.rs and tests/log.rs each keep their own copy of the parts they use (`Run`, `HostOptions`, `exchange`, `exchange_with`, `run_with`, about 170 lines).

Answered since the first inventory: old Q1 (hand driver per module or shared) is family Q6; old Q4 (global allocator and logger) is ruling 9, both stay in tests/ alone; old Q3 (live target) is ruling 8, see the gaps.

## Classification

Category letters as in the summary. "Fed by hand" means the test answers the coroutine's network requests itself: reads with the bytes given, writes taken and checked, a failure or a timeout as the answer named. An H row's target is where it lands if family Q6 moves it to src/; if Q6 keeps it in tests/, only its helper changes.

### tests/alloc.rs

Allocation counts under a thread-local counting `#[global_allocator]` (ruling 9): the binary stays in tests/, alone. Every test drives by hand already, through tests/scripted/mod.rs `exchange`/`exchange_with` and the in-file `receive` and `through_layer` (about 25 lines); no fake. Left to do: its own copy of the driver once tests/scripted/ goes (family Q6), and no compiled-in net.rs. 7 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `content_length_body_held_once` | G | Counts what http11_send allocates for a sized body read over many reads. | `http11_send` (src/rfc9112/send.rs), response fed in reads by hand, under the counting allocator |
| `one_chunk_body_held_once` | G | Same for a one-chunk chunked body. | `http11_send`, chunked response fed by hand, counting allocator |
| `request_body_copied_once` | G | Measures `HttpRequest::to_http_11_vec` alone, no exchange; needs the counting allocator, so it stays in this binary (old U). | `HttpRequest::to_http_11_vec` (src/rfc9112/request.rs), counting allocator |
| `head_read_byte_by_byte_not_parsed_at_each_read` | G | Bounds allocations of the head reader over one-byte reads. | `http11_send`, 1-byte reads fed by hand, counting allocator |
| `layer_body_held_once` | G | Peak memory of a body through the layer, sized and chunked. | `http_layer` over `http_send`, 16 KiB reads fed by hand, counting allocator |
| `streamed_body_never_held_whole` | G | Peak memory of a streamed body through the layer. | `http_layer` over `http_stream_open`/`http_stream_read`, reads fed by hand, counting allocator |
| `request_written_in_chunks_never_copied_whole` | G | Writes stay under `NET_WRITE_CHUNK` and the body is never copied whole. | `http11_send`, writes taken and dropped by hand, counting allocator |

### tests/client.rs

The `HttpRun`/`HttpRunAsync` commands on `app!`/`app_async!` catalogues (lines 36 to 46) whose net module is tests/scripted/net.rs `NetScripted`: a FAKE (a net module standing in for the host inside a catalogue). Every test here runs on it; only one needs a rewrite of its own (F), the others' targets need no fake. 7 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `send_keeps_the_connection_from_command_to_command` | U | Reuse across two commands is the layer's reuse (layer.rs send_reuses_the_connection_of_its_origin); what is left is the ALPN offered on `https`. | `HttpOrigin::endpoint` (src/layer.rs) offers `http/1.1` for `https` |
| `http10_send_opens_and_closes_a_connection_of_its_own` | F | The `http10_send` command connects with its params' profile, sends, closes, beside the layer. | rewrite by hand: the body of the `http10_send` command (src/client.rs), extracted as an `async fn` over `NetIo`, driven by hand with `script`: connect with the params' profile, write, read, close |
| `refused_and_lost_connections_differ` | D | Connect refused vs lost mid-exchange is the layer's error mapping. | layer.rs refused_connection_fails_with_connect and a_refusal_is_told_from_a_failure_of_the_exchange |
| `connections_close_opens_a_fresh_connection_next` | P | `HttpLayer::close` drops every idle connection so the next send connects. | pool state of `HttpLayer` (see policy P3); runs on the fake today |
| `idle_connection_a_dropped_run_left_out_of_step_is_reopened` | P | An out-of-step refusal on a reused connection reopens for any method, POST included. | `http_layer_after_error` (policy P1), case `NetOutOfStep`; runs on the fake today |
| `send_runs_as_a_send_future` | U | Pins that `HttpRunAsync` futures are `Send`; a compile-time property, the run itself adds nothing. | a static `Send` assertion on the future type in src/client.rs tests (needs a catalogue type, whose net module would be a fake never run: see Q3) |
| `http10_send_refuses_another_scheme_before_connecting` | U | Scheme refusal before connect, wrapped in `HttpClientError::Send`. | `http_endpoint` (src/layer.rs) refusing `ftp`, plus the `From<HttpSendError>` of `HttpClientError` |

### tests/connect.rs

The `CONNECT` handshake (`http11_connect`). The H tests drive it by hand through tests/scripted/mod.rs `script` and `run` (hand driver, no fake). 20 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `request_authority_form_no_auth` | U | Pins the bytes of the CONNECT request. | `http_connect_request` + `http_authority` (src/rfc9112/connect.rs) |
| `request_includes_basic_auth` | U | Pins the Proxy-Authorization line. | `http_connect_request` with credentials |
| `established_on_2xx` | H | A 2xx head opens the tunnel. | `http11_connect`, head fed by hand |
| `accepts_http10_and_bare_200` | H | An HTTP/1.0 or reason-less 200 opens it too. | `http11_connect`, heads fed by hand |
| `refused_on_non_2xx` | H | A non-2xx status gives `Refused(status)`. | `http11_connect`, 407 and others fed by hand |
| `interim_responses_are_skipped` | H | 1xx heads are skipped, the final status decides. | `http11_connect`, interim then final head fed by hand |
| `malformed_status_line` | H | The head reader's parse error is kept as the source. | `http11_connect`, garbage fed by hand |
| `status_line_outside_the_grammar_is_malformed` | H | A status line outside `HTTP/1.x NNN` is malformed. | `http11_connect`, bad status lines fed by hand |
| `empty_username_is_sent` | U | The `:password` pair of an empty user-id. | `http_connect_request` with an empty username |
| `ipv6_host_is_bracketed` | U | IPv6 hosts are bracketed in the authority. | `http_authority` (src/rfc9112/connect.rs) |
| `host_outside_the_grammar_is_rejected` | U | Injection and malformed hosts refused before any write. | `http_authority` / `is_reg_name` (src/rfc9112/connect.rs) |
| `eof_in_head_returns_eof` | H | EOF mid-head fails with `Eof`. | `http11_connect`, partial head then end of stream |
| `bytes_past_the_head_stay_unread` | H | The tunnel bytes after the head stay in the host buffer. | `http11_connect`, head plus extra bytes fed by hand, buffer checked |
| `length_of_a_2xx_is_ignored` | H | A Content-Length on a 2xx is not read as a body. | `http11_connect`, head with length fed by hand |
| `status_is_read_from_the_head_only` | H | The status never comes from the tunnel bytes. | `http11_connect`, split reads fed by hand |
| `endless_head_is_too_large` | H | An endless head fails past 64 KiB. | `http11_connect`, endless reads fed by hand |
| `head_bound_is_exact` | H | 64 KiB passes, one byte more fails. | `http11_connect`, exact-size heads fed by hand |
| `failed_read_returns_net_error` | H | A read failure ends the handshake with its error. | `http11_connect`, read answered with a reset |
| `failed_write_returns_net_error` | H | A write failure ends it before any read. | `http11_connect`, write answered with a failure |
| `error_message_says_its_level_once` | U | Display and source of `Http11ConnectError`. | `Http11ConnectError` Display/source (src/rfc9112/connect.rs) |

### tests/coroutine.rs

The `Http` vocabulary. The 17 top-level tests: 12 drive io-free's `Pump` by hand through in-file helpers (`relay`, `follow`, about 40 lines), 5 are pure. `mod well_known`: 6 pure, 7 run `http_well_known` through the layer by hand, with tests/scripted/mod.rs `script` and the in-file `probe` and `deciding` hosts (about 50 lines); no fake. 30 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `a_layer_forwards_the_http_requests_as_they_are` | H | Already driven by hand (Pump over `Http` then `Outer`); only moves. | `HttpYield::forward` (src/coroutine.rs), every request relayed |
| `a_host_fails_an_exchange_with_its_own_error` | H | Already driven by hand; a host's `answer.fail` reaches the caller. | `http_send` (src/coroutine.rs), answered with a failure |
| `is_refused_tells_a_refusal_from_a_failure` | U | Pure predicate over error values. | `HttpSendError::is_refused` (src/coroutine.rs) |
| `redirect_follow_asks_then_keeps_the_credentials_with_auth` | H | Already driven by hand. | `http_redirect_follow` (src/coroutine.rs), decision `FollowWithAuth` |
| `redirect_follow_without_auth_drops_only_the_credentials` | H | Already driven by hand. | `http_redirect_follow`, decision `FollowWithoutAuth` |
| `redirect_follow_stopped_by_the_host_gives_nothing` | H | Already driven by hand. | `http_redirect_follow`, decision `Stop` |
| `redirect_follow_on_a_propfind_asks_and_keeps_its_body` | H | Already driven by hand. | `http_redirect_follow`, PROPFIND |
| `redirect_follow_on_every_safe_method_asks` | H | Already driven by hand. | `http_redirect_follow`, every safe method |
| `redirect_follow_on_an_unsafe_method_never_asks` | H | Already driven by hand. | `http_redirect_follow`, unsafe methods complete without asking |
| `redirect_follow_leaving_https_never_asks` | H | Already driven by hand. | `http_redirect_follow`, https to http |
| `redirect_follow_onto_https_asks` | H | Already driven by hand. | `http_redirect_follow`, http to https |
| `redirect_follow_on_a_post_never_asks` | H | Already driven by hand. | `http_redirect_follow`, POST 303 |
| `redirect_follow_on_another_response_never_asks` | H | Already driven by hand. | `http_redirect_follow`, 200/300/304/404 |
| `redirect_decide_params_debug_redacts_the_urls` | U | Debug output of a value. | `HttpRedirectDecideParams` Debug (src/coroutine.rs) |
| `set_profile_stamps_the_exchanges_only` | U | Pure method on request values. | `HttpYield::set_profile` (src/coroutine.rs) |
| `http_send_error_finds_a_failure_never_a_refusal` | U | Pure walk of an error chain. | `http_send_error` (src/coroutine.rs) |
| `no_error_message_repeats_its_source` | U | Display/source of every error type (GUIDELINES crate-009); no network, the scripted module unused. | one test per error file (src/coroutine.rs, src/rfc9112/send.rs, src/rfc1945/send.rs, src/rfc9112/read_headers.rs, chunk.rs, chunk_stream.rs, src/rfc8615/well_known.rs, src/client/error.rs), or one in src/lib.rs |
| `well_known::prepare_request_sets_well_known_path` | U | Pure request builder. | `http_well_known_request` (src/rfc8615/well_known.rs) |
| `well_known::prepare_request_preserves_scheme_and_host` | U | Pure request builder. | `http_well_known_request` |
| `well_known::prepare_request_preserves_port` | U | Pure request builder. | `http_well_known_request` |
| `well_known::prepare_request_rejects_invalid_url` | U | Pure request builder. | `http_well_known_request` |
| `well_known::invalid_base_url_error_hides_its_password` | U | Display/Debug of the builder's error. | `HttpWellKnownError::InvalidBaseUrl` |
| `well_known::redirect_surfaces_redirect_url` | H | Runs the probe by hand through the layer (`script`); the probe only asks `HttpSend`, so it could be driven over `Http` without the layer. | `http_well_known` driven by hand over `Http`, `HttpSend` answered with a 301 `HttpResponse` |
| `well_known::non_redirect_completes_without_redirect_url` | H | Same, a 200. | `http_well_known` over `Http`, answered with a 200 |
| `well_known::parse_error_propagates_as_send_failure` | H | The exchange's error comes back wrapped. | `http_well_known` over `Http`, `HttpSend` answered with `Err(HttpSendError::Send(InvalidContentLength))` |
| `well_known::debug_redacts_the_redirect_userinfo_and_query` | U | Debug of the probe's output, built directly. | `HttpWellKnownOutput` Debug (src/rfc8615/well_known.rs) |
| `well_known::layer_answers_the_probe_with_its_proposal` | D | The layer answering a decide with the proposal, and the probe proposing `Stop`. | layer.rs redirect_decide_answered_with_the_proposal + coroutine.rs well_known::redirect_surfaces_redirect_url |
| `well_known::host_following_with_auth_sends_the_credentials` | H | The probe asks its host and sends the next request with the credentials. | `http_well_known` over `Http`: `RedirectDecide` answered `FollowWithAuth`, next `HttpSend` params checked |
| `well_known::host_following_without_auth_drops_the_credentials` | D | Credential dropping is `http_redirect_follow`'s; the probe's wiring is the case above. | coroutine.rs redirect_follow_without_auth_drops_only_the_credentials + coroutine.rs well_known::host_following_with_auth_sends_the_credentials |
| `well_known::redirects_bounded_whatever_the_host_decides` | H | At most `HTTP_WELL_KNOWN_MAX_REDIRECTS` follows. | `http_well_known` over `Http`, every redirect followed by hand |

### tests/layer.rs

`HttpLayer` and `http_layer`: reuse, probe, keep-alive race resend, drops, closes. Every test drives by hand through tests/scripted/mod.rs `script` and the in-file `send_all`, `send_twice_lost_by` and `send_dropped_at_its_read` (its own `Pump`, about 60 lines together); no fake. The P tests pin failure policies, which tests-002 wants as pure decisions whatever the driver. 35 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `send_reuses_the_connection_of_its_origin` | P | Idle connection of the origin found alive and reused. | P3 pool `checkout` + P2 probe verdict |
| `send_reopens_a_connection_the_server_closed` | P | Probe finds the end of stream, connection reopened. | P2 `http_layer_probe_verdict` (EOF gives closed) |
| `send_reopens_a_connection_the_server_refused_to_keep` | P | `Connection: close` response is not kept. | P3 `checkin` decision |
| `send_never_reads_bytes_left_past_a_response` | P | Unread bytes on an idle connection make it closed. | P2 probe verdict (peeked bytes give closed) |
| `send_keeps_one_connection_per_origin_and_profile` | P | Pool keyed by scheme, host, port and profile. | `HttpOrigin::new` equality (U) + P3 pool lookup |
| `redirect_comes_back_as_its_response` | H | The layer never follows a 3xx. | `HttpLayer::send` driven by hand: one connect, one write, a 302 read, 302 returned |
| `invalid_request_opens_no_connection` | H | Validation before any connect. | `HttpLayer::send` driven by hand: completes without yielding |
| `url_scheme_is_checked_before_connecting` | U | Scheme refusal is `HttpOrigin::new`. | `HttpOrigin::new` (src/layer.rs) refusing `ftp` |
| `failed_exchange_closes_its_connection` | P | A failed exchange closes its connection. | P4 `http_layer_discard` (close vs leave stale) |
| `interrupted_exchange_closes_its_connection_at_the_next` | P | An interrupted exchange leaves its handle stale, closed at the next call. | P4 (`Interrupted` gives stale) + P3 `reclaim` |
| `stream_reads_the_body_in_pieces_then_keeps_the_connection` | P | A stream read whole is checked in. | P3 `checkin`; the piecewise read itself is chunk_stream's C tests |
| `stream_closed_early_closes_its_connection` | P | A stream closed before its end closes the connection. | P3 `stream_close` decision (body not done gives close) |
| `reuse_probe_asks_a_zero_timeout` | H | The probe asks a read with `HTTP_LAYER_PROBE_TIMEOUT`. | `probe` (src/layer.rs) driven by hand: one `read_timeout(ZERO)` asked |
| `dropped_send_closes_its_connection_at_the_next` | P | A run dropped mid-exchange leaves its handle busy, closed at the next call. | P3 `reclaim` (busy handles become stale) |
| `dropped_send_closes_its_connection_at_close` | P | Same, at `close`. | P3 `close` drains busy, idle and streams |
| `reused_connection_lost_before_the_response_is_retried` | P | Keep-alive race: EOF on a reused connection, GET resent. | P1 `http_layer_after_error` |
| `reused_connection_reset_before_the_response_is_retried` | P | Same with a reset. | P1 |
| `reused_connection_failing_the_write_is_retried` | P | Same with a failed write. | P1 |
| `stream_on_a_lost_reused_connection_is_retried` | P | Same for `stream_open`. | P1 |
| `post_on_a_lost_reused_connection_is_not_retried` | P | Unsafe method never resent. | P1 |
| `propfind_on_a_lost_reused_connection_is_retried` | P | PROPFIND resent with its body. | P1 (the body going twice is `http11_send_head`'s, covered by rfc9112 C tests) |
| `webdav_safe_methods_on_a_lost_reused_connection_are_retried` | P | PROPFIND and REPORT resent. | P1 over `HTTP_SAFE_METHODS` |
| `every_safe_method_on_a_lost_reused_connection_is_retried` | P | Every safe method resent. | P1 over `HTTP_SAFE_METHODS` |
| `put_and_delete_on_a_lost_reused_connection_fail_with_the_network_error` | P | Writes fail with their network error, written once. | P1 + `http_send_error` (U) |
| `methods_left_out_on_a_lost_reused_connection_are_not_retried` | P | WebDAV writes, LOCK, PATCH, lowercase methods not resent. | P1 `is_safe` |
| `reused_connection_lost_after_the_first_response_byte_is_not_retried` | P | Once a response byte came, never resent. | P1 (`seen` set) |
| `fresh_connection_lost_is_not_retried` | P | A fresh connection lost is never resent. | P1 (`reused` false) |
| `retry_lost_too_is_not_retried_again` | P | At most one resend. | P1 (after a reopen `reused` is false) |
| `without_the_probe_a_closed_connection_is_found_by_its_request` | P | `probe = false`: the closed connection is found by the request, resent. | P2 with `read` off + P1 |
| `refused_connection_fails_with_connect` | H | A refused connect maps to `HttpSendError::Connect`. | `HttpLayer::send` driven by hand, connect answered with a failure |
| `reconnect_after_the_probe_fails_with_connect` | P | Probe finds closed, reconnect refused: `Connect`. | P2 + `connect` error mapping |
| `retry_failing_to_connect_fails_with_connect` | P | Resend's reconnect refused: `Connect`. | P1 + `connect` error mapping |
| `a_refusal_is_told_from_a_failure_of_the_exchange` | D | `is_refused` over each error kind; the errors' production is covered by the layer cases above. | coroutine.rs is_refused_tells_a_refusal_from_a_failure + layer.rs invalid_request_opens_no_connection, url_scheme_is_checked_before_connecting, refused_connection_fails_with_connect |
| `redirect_decide_answered_with_the_proposal` | H | `HttpLayer::answer` replies the proposal without any network request. | `HttpLayer::answer` with `RedirectDecide`, completes without yielding |
| `redirect_followed_as_proposed_through_the_layer` | H | A coroutine following its own proposal reuses the origin's connection with its credentials. | `http_layer` over `http_send` + `http_redirect_follow`, driven by hand (reuse is P3, credentials coroutine.rs redirect_follow_*) |

### tests/log.rs

A capturing `log::set_logger` (ruling 9): the binary stays in tests/, alone. It drives `http11_send` by hand through tests/scripted/mod.rs `exchange`; no fake. Left to do: its own copy of the driver once tests/scripted/ goes (family Q6). 1 test.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `no_credential_in_logs` | G | No secret of a request or response reaches a log line of an exchange. | `http11_send` driven by hand under a capturing logger (stays here, ruling 9) |

### tests/messages.rs

Pure tests of the request, response, auth, path and redaction types, no network. 58 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `challenge::single_challenge_with_params` | U | Already pure (no network): single challenge with params. | test module of src/rfc9110/challenge.rs |
| `challenge::multiple_challenges_share_the_comma_separator` | U | Already pure (no network): multiple challenges share the comma separator. | test module of src/rfc9110/challenge.rs |
| `challenge::token68_blobs_are_not_parameters` | U | Already pure (no network): token68 blobs are not parameters. | test module of src/rfc9110/challenge.rs |
| `challenge::quoted_space_past_first_parameter_stays_in_challenge` | U | Already pure (no network): quoted space past first parameter stays in challenge. | test module of src/rfc9110/challenge.rs |
| `challenge::blanks_around_equal_sign_stay_in_challenge` | U | Already pure (no network): blanks around equal sign stay in challenge. | test module of src/rfc9110/challenge.rs |
| `challenge::quoted_escapes_resolve` | U | Already pure (no network): quoted escapes resolve. | test module of src/rfc9110/challenge.rs |
| `request::get_method_and_empty_body` | U | Already pure (no network): get method and empty body. | test module of src/rfc9110/request.rs |
| `request::header_appended` | U | Already pure (no network): header appended. | test module of src/rfc9110/request.rs |
| `request::body_replaces` | U | Already pure (no network): body replaces. | test module of src/rfc9110/request.rs |
| `request::debug_redacts_sensitive_headers` | U | Already pure (no network): debug redacts sensitive headers. | test module of src/rfc9110/request.rs |
| `request::debug_redacts_url_userinfo_and_query_values` | U | Already pure (no network): debug redacts url userinfo and query values. | test module of src/rfc9110/request.rs |
| `request::debug_keeps_url_without_secrets` | U | Already pure (no network): debug keeps url without secrets. | test module of src/rfc9110/request.rs |
| `response::header_case_insensitive` | U | Already pure (no network): header case insensitive. | test module of src/rfc9110/response.rs |
| `response::header_missing_returns_none` | U | Already pure (no network): header missing returns none. | test module of src/rfc9110/response.rs |
| `response::header_returns_first_match` | U | Already pure (no network): header returns first match. | test module of src/rfc9110/response.rs |
| `response::debug_redacts_sensitive_headers_and_body` | U | Already pure (no network): debug redacts sensitive headers and body. | test module of src/rfc9110/response.rs |
| `response::debug_redacts_the_location_userinfo_and_query` | U | Already pure (no network): debug redacts the location userinfo and query. | test module of src/rfc9110/response.rs |
| `send::debug_redacts_the_redirect_userinfo_and_query` | U | Already pure (no network): debug redacts the redirect userinfo and query. | test module of src/rfc9110/send.rs |
| `status::success_range` | U | Already pure (no network): success range. | test module of src/rfc9110/status.rs |
| `status::redirection_range` | U | Already pure (no network): redirection range. | test module of src/rfc9110/status.rs |
| `http11_request::host_generated_from_url` | U | Already pure (no network): host generated from url. | test module of src/rfc9112/request.rs |
| `http11_request::host_keeps_non_default_port` | U | Already pure (no network): host keeps non default port. | test module of src/rfc9112/request.rs |
| `http11_request::host_omits_default_port` | U | Already pure (no network): host omits default port. | test module of src/rfc9112/request.rs |
| `http11_request::host_not_duplicated_when_set_by_caller` | U | Already pure (no network): host not duplicated when set by caller. | test module of src/rfc9112/request.rs |
| `http11_request::no_char_adds_a_line_to_the_head` | U | Already pure (no network): no char adds a line to the head. | test module of src/rfc9112/request.rs |
| `bearer::to_authorization_rfc_example` | U | Already pure (no network): to authorization rfc example. | test module of src/rfc6750/bearer.rs |
| `bearer::to_authorization_has_bearer_prefix` | U | Already pure (no network): to authorization has bearer prefix. | test module of src/rfc6750/bearer.rs |
| `bearer::from_authorization_roundtrip` | U | Already pure (no network): from authorization roundtrip. | test module of src/rfc6750/bearer.rs |
| `bearer::from_authorization_missing_prefix` | U | Already pure (no network): from authorization missing prefix. | test module of src/rfc6750/bearer.rs |
| `bearer::from_authorization_jwt_shaped_token` | U | Already pure (no network): from authorization jwt shaped token. | test module of src/rfc6750/bearer.rs |
| `bearer::debug_redacts_token` | U | Already pure (no network): debug redacts token. | test module of src/rfc6750/bearer.rs |
| `basic::to_authorization_rfc_test_vector` | U | Already pure (no network): to authorization rfc test vector. | test module of src/rfc7617/basic.rs |
| `basic::to_authorization_has_basic_prefix` | U | Already pure (no network): to authorization has basic prefix. | test module of src/rfc7617/basic.rs |
| `basic::to_authorization_is_sized_exactly` | U | Already pure (no network): to authorization is sized exactly. | test module of src/rfc7617/basic.rs |
| `basic::write_authorization_fills_its_room` | U | Already pure (no network): write authorization fills its room. | test module of src/rfc7617/basic.rs |
| `basic::username_with_colon_is_refused` | U | Already pure (no network): username with colon is refused. | test module of src/rfc7617/basic.rs |
| `basic::to_authorization_empty_password` | U | Already pure (no network): to authorization empty password. | test module of src/rfc7617/basic.rs |
| `basic::from_authorization_roundtrip` | U | Already pure (no network): from authorization roundtrip. | test module of src/rfc7617/basic.rs |
| `basic::from_authorization_colon_in_password` | U | Already pure (no network): from authorization colon in password. | test module of src/rfc7617/basic.rs |
| `basic::from_authorization_missing_prefix` | U | Already pure (no network): from authorization missing prefix. | test module of src/rfc7617/basic.rs |
| `basic::from_authorization_invalid_base64` | U | Already pure (no network): from authorization invalid base64. | test module of src/rfc7617/basic.rs |
| `basic::from_authorization_lenient_padding` | U | Already pure (no network): from authorization lenient padding. | test module of src/rfc7617/basic.rs |
| `basic::from_authorization_missing_colon` | U | Already pure (no network): from authorization missing colon. | test module of src/rfc7617/basic.rs |
| `basic::debug_redacts_password` | U | Already pure (no network): debug redacts password. | test module of src/rfc7617/basic.rs |
| `path::segments_appended_to_base_path` | U | Already pure (no network): segments appended to base path. | test module of src/rfc3986/path.rs |
| `path::trailing_slash_of_base_not_doubled` | U | Already pure (no network): trailing slash of base not doubled. | test module of src/rfc3986/path.rs |
| `path::base_query_kept` | U | Already pure (no network): base query kept. | test module of src/rfc3986/path.rs |
| `path::no_segment_keeps_base` | U | Already pure (no network): no segment keeps base. | test module of src/rfc3986/path.rs |
| `path::separators_in_segment_are_encoded` | U | Already pure (no network): separators in segment are encoded. | test module of src/rfc3986/path.rs |
| `path::segment_the_url_would_drop_or_resolve_errors` | U | Already pure (no network): segment the url would drop or resolve errors. | test module of src/rfc3986/path.rs |
| `path::base_without_path_errors` | U | Already pure (no network): base without path errors. | test module of src/rfc3986/path.rs |
| `path::invalid_base_url_error_hides_its_password` | U | Already pure (no network): invalid base url error hides its password. | test module of src/rfc3986/path.rs |
| `redact::userinfo_query_values_and_fragment_redacted` | U | Already pure (no network): userinfo query values and fragment redacted. | test module of src/rfc3986/redact.rs |
| `redact::url_without_secrets_kept` | U | Already pure (no network): url without secrets kept. | test module of src/rfc3986/redact.rs |
| `redact::absolute_url_redacted_whole_without_url` | U | Already pure (no network): absolute url redacted whole without url. | test module of src/rfc3986/redact.rs |
| `redact::path_reference_keeps_its_path` | U | Already pure (no network): path reference keeps its path. | test module of src/rfc3986/redact.rs |
| `redact::other_references_redacted_whole` | U | Already pure (no network): other references redacted whole. | test module of src/rfc3986/redact.rs |
| `redact::control_characters_of_a_reference_escaped` | U | Already pure (no network): control characters of a reference escaped. | test module of src/rfc3986/redact.rs |

### tests/proxy.rs

Ignored by default; CI job proxy-tests runs tests/proxy.sh (Docker: 3proxy plus an alpine/socat banner target on loopback) then `cargo test --test proxy -- --ignored`. 3 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `no_auth` | I | Real 3proxy in Docker plus a socat echo target on loopback, run by CI job proxy-tests; a real proxy in a local container. | keep (ruling 2 names 3proxy); see Q1 on its target and its host loop |
| `auth` | I | Same, authenticated port. | same |
| `wrong_credentials` | I | Same, 407 on wrong credentials. | same |

### tests/query.rs

Pure tests of the serde query serializer (`serde` feature), no network. 16 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `flattens_every_supported_shape` | U | Already pure (serde feature): flattens every supported shape. | test module of src/rfc3986/query.rs |
| `drops_what_the_caller_left_unset` | U | Already pure (serde feature): drops what the caller left unset. | test module of src/rfc3986/query.rs |
| `keeps_the_set_fields_around_the_unset_ones` | U | Already pure (serde feature): keeps the set fields around the unset ones. | test module of src/rfc3986/query.rs |
| `repeats_the_key_of_a_sequence` | U | Already pure (serde feature): repeats the key of a sequence. | test module of src/rfc3986/query.rs |
| `refuses_anything_that_is_not_a_struct` | U | Already pure (serde feature): refuses anything that is not a struct. | test module of src/rfc3986/query.rs |
| `stringifies_every_number_width` | U | Already pure (serde feature): stringifies every number width. | test module of src/rfc3986/query.rs |
| `refuses_a_field_that_is_not_a_scalar_or_a_sequence` | U | Already pure (serde feature): refuses a field that is not a scalar or a sequence. | test module of src/rfc3986/query.rs |
| `keeps_no_pair_of_a_struct_it_refuses` | U | Already pure (serde feature): keeps no pair of a struct it refuses. | test module of src/rfc3986/query.rs |
| `names_what_it_refused` | U | Already pure (serde feature): names what it refused. | test module of src/rfc3986/query.rs |
| `unwraps_the_newtypes_on_the_way_to_the_wire` | U | Already pure (serde feature): unwraps the newtypes on the way to the wire. | test module of src/rfc3986/query.rs |
| `serializes_one_field_under_its_key` | U | Already pure (serde feature): serializes one field under its key. | test module of src/rfc3986/query.rs |
| `appends_nothing_when_there_is_nothing_to_append` | U | Already pure (serde feature): appends nothing when there is nothing to append. | test module of src/rfc3986/query.rs |
| `appends_the_pairs_percent_encoded` | U | Already pure (serde feature): appends the pairs percent encoded. | test module of src/rfc3986/query.rs |
| `keeps_the_pairs_a_url_already_carries` | U | Already pure (serde feature): keeps the pairs a url already carries. | test module of src/rfc3986/query.rs |
| `leaves_the_url_untouched_when_it_refuses` | U | Already pure (serde feature): leaves the url untouched when it refuses. | test module of src/rfc3986/query.rs |
| `only_skips_a_false_flag` | U | Already pure (serde feature): only skips a false flag. | test module of src/rfc3986/query.rs |

### tests/rfc1945.rs

The HTTP/1.0 exchange (`http10_send`). The H tests drive it by hand through tests/scripted/mod.rs `exchange` and `run`; no fake. 28 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `http10_200_ok` | D | Status of a 1.0 response. | rfc1945.rs send::body_length_completes (asserts version, status, body, request bytes) |
| `http10_version` | D | Version of a 1.0 response. | rfc1945.rs send::body_length_completes |
| `body_content_length` | H | Drives the HTTP/1.0 exchange through the hand driver: body content length. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `body_read_to_eof` | H | Drives the HTTP/1.0 exchange through the hand driver: body read to eof. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `body_empty_on_204` | H | Drives the HTTP/1.0 exchange through the hand driver: body empty on 204. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `body_empty_on_304` | H | Drives the HTTP/1.0 exchange through the hand driver: body empty on 304. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `keep_alive_false_by_default` | H | Drives the HTTP/1.0 exchange through the hand driver: keep alive false by default. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `keep_alive_true_on_connection_keep_alive` | H | Drives the HTTP/1.0 exchange through the hand driver: keep alive true on connection keep alive. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `redirect_301_emits_redirect_yield` | D | `HttpRedirect::from_response` is version-agnostic. | rfc9112.rs redirect_301_emits_redirect_yield (U on `HttpRedirect::from_response`) |
| `redirect_same_origin` | D | Same function. | rfc9112.rs redirect_same_origin |
| `redirect_cross_origin_different_host` | D | Same function. | rfc9112.rs redirect_cross_origin_different_host |
| `redirect_without_location_falls_through_to_ok` | D | Same function. | rfc9112.rs redirect_without_location_falls_through_to_ok |
| `err_on_malformed_headers` | H | Drives the HTTP/1.0 exchange through the hand driver: err on malformed headers. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `err_on_headers_over_limit` | H | Drives the HTTP/1.0 exchange through the hand driver: err on headers over limit. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `err_on_content_length_over_limit` | H | Drives the HTTP/1.0 exchange through the hand driver: err on content length over limit. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `err_on_read_to_eof_body_over_limit` | H | Drives the HTTP/1.0 exchange through the hand driver: err on read to eof body over limit. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `err_on_eof_before_content_length` | H | Drives the HTTP/1.0 exchange through the hand driver: err on eof before content length. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `body_empty_on_head` | H | Drives the HTTP/1.0 exchange through the hand driver: body empty on head. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `keep_alive_false_after_read_to_eof` | H | Drives the HTTP/1.0 exchange through the hand driver: keep alive false after read to eof. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `err_on_conflicting_content_length` | H | Drives the HTTP/1.0 exchange through the hand driver: err on conflicting content length. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `err_on_endless_interim_responses` | H | Drives the HTTP/1.0 exchange through the hand driver: err on endless interim responses. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `err_on_request_head_not_valid` | H | Drives the HTTP/1.0 exchange through the hand driver: err on request head not valid. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `switching_protocols_never_reusable` | H | Drives the HTTP/1.0 exchange through the hand driver: switching protocols never reusable. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `transfer_encoding_never_reusable` | H | Drives the HTTP/1.0 exchange through the hand driver: transfer encoding never reusable. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `send::body_length_completes` | H | Drives the HTTP/1.0 exchange through the hand driver: body length completes. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |
| `send::body_eof_completes` | D | Read-to-EOF body over two reads. | rfc1945.rs body_read_to_eof (keep it, fed in two reads) |
| `send::keep_alive_when_server_says_so` | D | `Connection: keep-alive` on 1.0. | rfc1945.rs keep_alive_true_on_connection_keep_alive |
| `send::invalid_content_length_errors` | H | Drives the HTTP/1.0 exchange through the hand driver: invalid content length errors. | `http10_send` (src/rfc1945/send.rs), reads fed by hand |

### tests/rfc9112.rs

The HTTP/1.1 exchange, the head reader and both chunked decoders. The H tests drive them by hand through tests/scripted/mod.rs `exchange`, `exchange_fixed`, `script` and `run`; no fake (`redirect_only_from_redirect_statuses` is already pure). 106 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `http10_response_version_and_connection` | H | Drives the HTTP/1.1 exchange through the hand driver: http10 response version and connection. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `body_content_length` | H | Drives the HTTP/1.1 exchange through the hand driver: body content length. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `body_chunked` | H | Drives the HTTP/1.1 exchange through the hand driver: body chunked. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `body_read_to_eof` | H | Drives the HTTP/1.1 exchange through the hand driver: body read to eof. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `body_empty_on_204` | H | Drives the HTTP/1.1 exchange through the hand driver: body empty on 204. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `body_empty_on_304` | H | Drives the HTTP/1.1 exchange through the hand driver: body empty on 304. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `body_chunked_ignored_on_http10_response` | H | Drives the HTTP/1.1 exchange through the hand driver: body chunked ignored on http10 response. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `keep_alive_true_by_default_on_http11` | H | Drives the HTTP/1.1 exchange through the hand driver: keep alive true by default on http11. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `keep_alive_false_on_connection_close` | H | Drives the HTTP/1.1 exchange through the hand driver: keep alive false on connection close. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `redirect_301_emits_redirect_yield` | U | The exchange returns the 301 like any response; the redirect is `HttpRedirect::from_response`. | `HttpRedirect::from_response` (src/rfc9110/send.rs) |
| `redirect_same_origin` | U | Same function. | `HttpRedirect::from_response` |
| `redirect_cross_origin_different_host` | U | Same function. | `HttpRedirect::from_response` |
| `redirect_cross_origin_different_scheme` | U | Same function. | `HttpRedirect::from_response` |
| `redirect_without_location_falls_through_to_ok` | U | Same function. | `HttpRedirect::from_response` |
| `err_on_malformed_headers` | H | Drives the HTTP/1.1 exchange through the hand driver: err on malformed headers. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `chunks_wiki_ru` | D | Same vector. | rfc9112.rs chunk::wiki_ru_multi_chunk |
| `chunks_wiki_fr` | H | Multi-chunk vector with CRLF in data. | `http11_chunks_read` (src/rfc9112/chunk.rs), body fed by hand |
| `chunks_github_frewsxcv` | D | Same vector. | rfc9112.rs chunk::github_frewsxcv_test_vector |
| `chunks_single` | D | Same case. | rfc9112.rs chunk::single_chunk |
| `chunks_empty_body` | D | Same case. | rfc9112.rs chunk::empty_body |
| `chunks_extension_ignored` | D | Same case. | rfc9112.rs chunk::ignored_extension |
| `chunks_size_hex` | H | Hex chunk size. | `http11_chunks_read`, body fed by hand |
| `err_on_max_usize_chunk_size` | H | Drives the HTTP/1.1 exchange through the hand driver: err on max usize chunk size. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_chunked_body_over_limit` | H | Drives the HTTP/1.1 exchange through the hand driver: err on chunked body over limit. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_headers_over_limit` | H | Drives the HTTP/1.1 exchange through the hand driver: err on headers over limit. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_content_length_over_limit` | H | Drives the HTTP/1.1 exchange through the hand driver: err on content length over limit. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_content_length_overflow` | H | Drives the HTTP/1.1 exchange through the hand driver: err on content length overflow. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_read_to_eof_body_over_limit` | H | Drives the HTTP/1.1 exchange through the hand driver: err on read to eof body over limit. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_eof_before_content_length` | H | Drives the HTTP/1.1 exchange through the hand driver: err on eof before content length. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_eof_before_last_chunk` | H | Drives the HTTP/1.1 exchange through the hand driver: err on eof before last chunk. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `chunks_trailers_consumed` | H | Trailers consumed, next bytes left. | `http11_chunks_read`, body fed by hand |
| `err_on_chunk_data_without_crlf` | H | Missing chunk terminator. | `http11_chunks_read` |
| `chunks_trailers_at_limit` | H | Trailer section at its bound, both decoders. | `http11_chunks_read` and `Http11ChunksReadStream::next` |
| `err_on_trailers_over_limit` | H | Trailer section over its bound, both decoders. | `http11_chunks_read` and `Http11ChunksReadStream::next` |
| `chunk_stream_trailers_consumed` | H | Streaming decoder consumes trailers. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `err_on_chunk_stream_data_without_crlf` | H | Streaming decoder, missing terminator. | `Http11ChunksReadStream::next` |
| `interim_responses_skipped` | H | Drives the HTTP/1.1 exchange through the hand driver: interim responses skipped. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `body_empty_on_head` | H | Drives the HTTP/1.1 exchange through the hand driver: body empty on head. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `body_chunked_as_final_transfer_coding` | H | Drives the HTTP/1.1 exchange through the hand driver: body chunked as final transfer coding. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `body_chunked_across_transfer_encoding_lines` | H | Drives the HTTP/1.1 exchange through the hand driver: body chunked across transfer encoding lines. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_final_transfer_coding_not_chunked` | H | Drives the HTTP/1.1 exchange through the hand driver: err on final transfer coding not chunked. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `switching_protocols_ends_at_head` | H | Drives the HTTP/1.1 exchange through the hand driver: switching protocols ends at head. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_endless_interim_responses` | H | Drives the HTTP/1.1 exchange through the hand driver: err on endless interim responses. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `interim_responses_at_limit` | H | Drives the HTTP/1.1 exchange through the hand driver: interim responses at limit. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_endless_trailers` | H | Drives the HTTP/1.1 exchange through the hand driver: err on endless trailers. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_endless_chunk_stream_trailers` | H | Streaming decoder, endless trailers. | `Http11ChunksReadStream::next` |
| `body_content_length_on_lone_identity_transfer_coding` | H | Drives the HTTP/1.1 exchange through the hand driver: body content length on lone identity transfer coding. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_header_value_with_line_break_or_nul` | H | Validation refuses before any write; keeps the "writes nothing" pin for `http11_send`. | `http11_send`, completes without a write |
| `err_on_header_name_not_token` | U | Header-name validation. | `HttpRequest::validate` (src/rfc9110/request.rs) |
| `err_on_method_not_token` | U | Method validation. | `HttpRequest::validate` |
| `err_on_request_transfer_encoding` | U | Request Transfer-Encoding refused. | `HttpRequest::validate` |
| `request_head_of_tokens_is_written` | U | Serialiser keeps token chars and field values. | `HttpRequest::to_http_11_vec` (src/rfc9112/request.rs) |
| `err_on_final_transfer_coding_identity_after_another` | H | Drives the HTTP/1.1 exchange through the hand driver: err on final transfer coding identity after another. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `keep_alive_false_after_read_to_eof` | H | Drives the HTTP/1.1 exchange through the hand driver: keep alive false after read to eof. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `keep_alive_false_on_close_among_connection_options` | H | Drives the HTTP/1.1 exchange through the hand driver: keep alive false on close among connection options. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `keep_alive_on_http10_needs_keep_alive_option` | H | Drives the HTTP/1.1 exchange through the hand driver: keep alive on http10 needs keep alive option. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `err_on_conflicting_content_length` | H | Drives the HTTP/1.1 exchange through the hand driver: err on conflicting content length. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `body_content_length_repeated` | H | Drives the HTTP/1.1 exchange through the hand driver: body content length repeated. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `head_with_more_than_64_headers` | H | Drives the HTTP/1.1 exchange through the hand driver: head with more than 64 headers. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `same_outcome_however_the_response_is_split` | H | Drives the HTTP/1.1 exchange through the hand driver: same outcome however the response is split. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `switching_protocols_never_reusable` | H | Drives the HTTP/1.1 exchange through the hand driver: switching protocols never reusable. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `http10_transfer_encoding_never_reusable` | H | Drives the HTTP/1.1 exchange through the hand driver: http10 transfer encoding never reusable. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `transfer_encoding_beside_content_length_never_reusable` | H | Drives the HTTP/1.1 exchange through the hand driver: transfer encoding beside content length never reusable. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `redirect_only_from_redirect_statuses` | U | Already pure (no exchange); only moves. | `HttpRedirect::from_response` |
| `chunk_the_size_of_the_buffer_completes` | H | Drives the HTTP/1.1 exchange through the hand driver: chunk the size of the buffer completes. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `streamed_chunk_the_size_of_the_buffer_completes` | H | Chunk as large as a fixed buffer, streaming decoder. | `Http11ChunksReadStream::next`, fixed-size buffer answered by hand |
| `chunk::single_chunk` | H | Whole-body chunked decoder: single chunk. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::empty_body` | H | Whole-body chunked decoder: empty body. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::ignored_extension` | H | Whole-body chunked decoder: ignored extension. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::invalid_chunk_size` | H | Whole-body chunked decoder: invalid chunk size. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::signed_chunk_size_errors` | H | Whole-body chunked decoder: signed chunk size errors. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::max_usize_chunk_size_errors` | H | Whole-body chunked decoder: max usize chunk size errors. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::chunk_over_body_limit_errors` | H | Whole-body chunked decoder: chunk over body limit errors. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::chunk_line_over_limit_errors` | H | Whole-body chunked decoder: chunk line over limit errors. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::incomplete_chunk_size_then_resume` | H | Whole-body chunked decoder: incomplete chunk size then resume. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::incomplete_chunk_data_then_resume` | H | Whole-body chunked decoder: incomplete chunk data then resume. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::wiki_ru_multi_chunk` | H | Whole-body chunked decoder: wiki ru multi chunk. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::github_frewsxcv_test_vector` | H | Whole-body chunked decoder: github frewsxcv test vector. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::chunk_as_large_as_a_fixed_buffer_completes` | H | Whole-body chunked decoder: chunk as large as a fixed buffer completes. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk::trailer_line_ends_at_a_crlf_never_at_a_bare_lf` | H | Whole-body chunked decoder: trailer line ends at a crlf never at a bare lf. | `http11_chunks_read` (src/rfc9112/chunk.rs) |
| `chunk_stream::single_chunk` | H | Streaming chunked decoder: single chunk. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::two_chunks_yielded_separately` | H | Streaming chunked decoder: two chunks yielded separately. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::empty_body` | H | Streaming chunked decoder: empty body. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::ignored_extension` | H | Streaming chunked decoder: ignored extension. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::invalid_chunk_size` | H | Streaming chunked decoder: invalid chunk size. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::max_usize_chunk_size_errors` | H | Streaming chunked decoder: max usize chunk size errors. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::chunk_over_limit_errors` | H | Streaming chunked decoder: chunk over limit errors. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::chunk_line_over_limit_errors` | H | Streaming chunked decoder: chunk line over limit errors. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::incomplete_chunk_size_then_resume` | H | Streaming chunked decoder: incomplete chunk size then resume. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::remaining_bytes_after_terminator` | H | Streaming chunked decoder: remaining bytes after terminator. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::chunk_larger_than_a_read_comes_in_pieces` | H | Streaming chunked decoder: chunk larger than a read comes in pieces. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `chunk_stream::chunk_filling_a_fixed_buffer_comes_in_pieces` | H | Streaming chunked decoder: chunk filling a fixed buffer comes in pieces. | `Http11ChunksReadStream::next` (src/rfc9112/chunk_stream.rs) |
| `read_headers::parses_complete_head` | H | Response head reader: parses complete head. | `http11_headers_read` (src/rfc9112/read_headers.rs) |
| `read_headers::incomplete_head_wants_read` | H | Response head reader: incomplete head wants read. | `http11_headers_read` (src/rfc9112/read_headers.rs) |
| `read_headers::eof_returns_eof_error` | H | Response head reader: eof returns eof error. | `http11_headers_read` (src/rfc9112/read_headers.rs) |
| `read_headers::http10_keep_alive_defaults_false` | H | Response head reader: http10 keep alive defaults false. | `http11_headers_read` (src/rfc9112/read_headers.rs) |
| `read_headers::http11_keep_alive_defaults_true` | H | Response head reader: http11 keep alive defaults true. | `http11_headers_read` (src/rfc9112/read_headers.rs) |
| `read_headers::connection_close_overrides_default` | H | Response head reader: connection close overrides default. | `http11_headers_read` (src/rfc9112/read_headers.rs) |
| `read_headers::partial_head_over_limit_errors` | H | Response head reader: partial head over limit errors. | `http11_headers_read` (src/rfc9112/read_headers.rs) |
| `read_headers::complete_head_over_limit_errors` | H | Response head reader: complete head over limit errors. | `http11_headers_read` (src/rfc9112/read_headers.rs) |
| `send::body_chunks_completes` | D | Chunked body and request bytes. | rfc9112.rs body_chunked + messages.rs http11_request::host_generated_from_url |
| `send::body_length_completes` | D | Sized body. | rfc9112.rs body_content_length |
| `send::body_eof_completes` | D | Read-to-EOF body. | rfc9112.rs body_read_to_eof (fed in two reads) |
| `send::invalid_content_length_errors` | H | Drives the HTTP/1.1 exchange through the hand driver: invalid content length errors. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |
| `send::redirect_yields_wants_redirect` | D | Redirect and keep-alive. | rfc9112.rs redirect_same_origin + keep_alive_true_by_default_on_http11 |
| `send::body_comes_out_of_the_buffer_and_the_next_response_stays` | H | Drives the HTTP/1.1 exchange through the hand driver: body comes out of the buffer and the next response stays. | `http11_send` (src/rfc9112/send.rs), reads fed by hand |

### tests/sse.rs

27 pure parser tests, and `mod client`: 12 tests of `SseStream` on an `app!` catalogue (line 345) whose net module is the FAKE tests/scripted/net.rs `NetScripted`. Its 6 F tests are rewritten by hand: `SseStream::open` and `read` take `&mut HttpLayer` and an `Io<V: NetIo>`, so `script` drives them with no catalogue (or over the `Http` vocabulary, Q4). 39 tests.

| Test | Cat | Reason | Target |
|---|---|---|---|
| `single_data_event` | U | Already pure parser test: single data event. | `SseFrameParser` (src/sse/frame.rs) |
| `multi_line_data_joined_by_newline` | U | Already pure parser test: multi line data joined by newline. | `SseFrameParser` (src/sse/frame.rs) |
| `event_and_id_fields` | U | Already pure parser test: event and id fields. | `SseFrameParser` (src/sse/frame.rs) |
| `retry_parsed_when_integer` | U | Already pure parser test: retry parsed when integer. | `SseFrameParser` (src/sse/frame.rs) |
| `retry_ignored_when_non_integer` | U | Already pure parser test: retry ignored when non integer. | `SseFrameParser` (src/sse/frame.rs) |
| `comment_lines_ignored` | U | Already pure parser test: comment lines ignored. | `SseFrameParser` (src/sse/frame.rs) |
| `empty_event_no_dispatch` | U | Already pure parser test: empty event no dispatch. | `SseFrameParser` (src/sse/frame.rs) |
| `id_persists_across_events` | U | Already pure parser test: id persists across events. | `SseFrameParser` (src/sse/frame.rs) |
| `id_with_null_is_ignored` | U | Already pure parser test: id with null is ignored. | `SseFrameParser` (src/sse/frame.rs) |
| `crlf_line_separator` | U | Already pure parser test: crlf line separator. | `SseFrameParser` (src/sse/frame.rs) |
| `bare_cr_line_separator` | U | Already pure parser test: bare cr line separator. | `SseFrameParser` (src/sse/frame.rs) |
| `bom_stripped_at_stream_start` | U | Already pure parser test: bom stripped at stream start. | `SseFrameParser` (src/sse/frame.rs) |
| `bom_split_across_resumes_stripped` | U | Already pure parser test: bom split across resumes stripped. | `SseFrameParser` (src/sse/frame.rs) |
| `bom_after_first_line_kept` | U | Already pure parser test: bom after first line kept. | `SseFrameParser` (src/sse/frame.rs) |
| `field_value_leading_space_stripped` | U | Already pure parser test: field value leading space stripped. | `SseFrameParser` (src/sse/frame.rs) |
| `field_no_value` | U | Already pure parser test: field no value. | `SseFrameParser` (src/sse/frame.rs) |
| `incomplete_then_resumed` | U | Already pure parser test: incomplete then resumed. | `SseFrameParser` (src/sse/frame.rs) |
| `byte_by_byte_matches_whole` | U | Already pure parser test: byte by byte matches whole. | `SseFrameParser` (src/sse/frame.rs) |
| `partial_line_over_default_limit_errors` | U | Already pure parser test: partial line over default limit errors. | `SseFrameParser` (src/sse/frame.rs) |
| `unfinished_event_over_default_limit_errors` | U | Already pure parser test: unfinished event over default limit errors. | `SseFrameParser` (src/sse/frame.rs) |
| `line_at_limit_passes` | U | Already pure parser test: line at limit passes. | `SseFrameParser` (src/sse/frame.rs) |
| `line_over_limit_errors_whole_or_split` | U | Already pure parser test: line over limit errors whole or split. | `SseFrameParser` (src/sse/frame.rs) |
| `event_at_limit_passes` | U | Already pure parser test: event at limit passes. | `SseFrameParser` (src/sse/frame.rs) |
| `event_over_limit_errors_again_on_resume` | U | Already pure parser test: event over limit errors again on resume. | `SseFrameParser` (src/sse/frame.rs) |
| `empty_data_lines_over_limit_errors` | U | Already pure parser test: empty data lines over limit errors. | `SseFrameParser` (src/sse/frame.rs) |
| `unknown_field_ignored` | U | Already pure parser test: unknown field ignored. | `SseFrameParser` (src/sse/frame.rs) |
| `event_resets_after_dispatch` | U | Already pure parser test: event resets after dispatch. | `SseFrameParser` (src/sse/frame.rs) |
| `client::writes_request_and_parses_headers` | F | Opening an event stream writes the request and keeps the head. | rewrite by hand: `SseStream::open` (src/client/sse.rs) driven by hand over `NetIo` with a lent `HttpLayer` |
| `client::skips_interim_response` | D | Interim heads are the head reader's. | rfc9112.rs interim_responses_skipped |
| `client::rejects_invalid_request_before_writing` | D | Validation before connect is the layer's. | layer.rs invalid_request_opens_no_connection |
| `client::rejects_non_chunked_response` | F | A non-chunked head is refused and its stream closed. | rewrite by hand: `SseStream::open`, a sized 200 fed by hand, close asked |
| `client::rejects_compressed_chunked_response` | F | `gzip, chunked` is refused, connection closed. | rewrite by hand: `SseStream::open`, head fed by hand, close asked |
| `client::single_event_frame` | F | One event read through the stream. | rewrite by hand: `SseStream::read` driven by hand |
| `client::multiple_events_across_chunks` | F | The read loop goes on across body pieces. | rewrite by hand: `SseStream::read` driven by hand |
| `client::one_event_split_across_two_chunks` | D | An event split across feeds is the parser's. | sse.rs incomplete_then_resumed |
| `client::event_with_id_and_type` | D | Field parsing is the parser's. | sse.rs event_and_id_fields |
| `client::comment_lines_are_skipped` | D | Comment lines are the parser's. | sse.rs comment_lines_ignored |
| `client::err_on_line_over_limit` | F | A parser error ends the stream (`done`). | rewrite by hand: `SseStream::read`, then a further read gives `None` |
| `client::close_closes_the_connection_of_an_unfinished_stream` | D | Closing an unfinished stream is the layer's. | layer.rs stream_closed_early_closes_its_connection |
