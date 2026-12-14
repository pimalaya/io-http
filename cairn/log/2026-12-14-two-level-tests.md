---
cairn: log
change: two-level-tests
landed: 2026-12-14
---

# Two levels of tests

io-http follows GUIDELINES tests-002 and the family rulings of 2026-12-14 (io-free cairn/changes/family-two-level-tests): the inventory of cairn/changes/two-level-tests is carried out but for the rows bound to the owner questions Q1 to Q5, so the change stays active.

## What moved

- Pure tests moved to the test modules of their files: tests/messages.rs (57 with the defaults, 58 counting the `not(url)` one) and tests/query.rs (16) are gone, their tests in src/rfc9110/{challenge,request,response,send,status}.rs, src/rfc9112/request.rs, src/rfc6750/bearer.rs, src/rfc7617/basic.rs, src/rfc3986/{path,redact,query}.rs under the same names; the 27 SSE parser tests in src/sse/frame.rs; 11 of tests/coroutine.rs in src/coroutine.rs and src/rfc8615/well_known.rs (`debug_redacts_the_redirect_userinfo_and_query` now on an `HttpWellKnownOutput` built directly).
- Driven tests whose behaviour is a pure function became unit tests of it: the redirect tests of tests/rfc9112.rs on `HttpRedirect::from_response` (src/rfc9110/send.rs: `redirect_301_emits_redirect_yield` is `redirect_points_to_its_location`, `redirect_without_location_falls_through_to_ok` is `redirect_without_location_is_none`, the others keep their names), the three `err_on_*` request tests on `HttpRequest::validate` (`validate_refuses_a_header_name_not_token`, `validate_refuses_a_method_not_token`, `validate_refuses_a_request_transfer_encoding`), `request_head_of_tokens_is_written` on `to_http_11_vec`, six tests of tests/connect.rs on `http_authority`, `http_connect_request` and `Http11ConnectError` (same names).
- The layer's failure policies are pure decisions in src/layer.rs, behaviour unchanged (the driven tests passed against the refactor before they went): `http_layer_after_error` (reopen, resend or fail), `http_layer_probe_verdict`, `http_layer_discard`, and the pool bookkeeping `take_idle`, `keep`, `end_stream`, `leave_stale`, `retire`, `retire_busy`; `exchange`, `probe`, `checkin`, `discard`, `stream_close`, `close` and `reclaim` call them. 14 table-driven unit tests cover them, with 3 on `HttpOrigin` (equality, scheme refusal, endpoint and ALPN).
- The `http10_send` command's body is `http10_exchange`, a private `async fn` over `NetIo` in src/client.rs, unit tested by hand.
- The fake net module tests/scripted/net.rs is detached from the shared hand driver (tests/scripted/mod.rs, which no longer declares it): tests/client.rs alone declares it, for `send_runs_as_a_send_future`, until Q3 is ruled. tests/sse.rs drives `SseStream` by hand on the shared driver instead of a catalogue over the fake.
- Inline-qualified paths replaced by `use` and the bare name (crate-004): `io_free::run_traits!` in src/client.rs, `io_free::app!`/`app_async!` in the docs of src/client.rs and src/layer.rs, examples/std_http11.rs, examples/tokio_client.rs and tests/client.rs, `io_net::NetError` and `io_http::...::HttpAuthBearer` in doc examples, `alloc::format!`, `alloc::vec!`, `core::fmt`, `log::set_logger` and `io_net::Net` in tests.
- spec/packaging.md "No host in the crate" states the two levels in place of "test catalogues over scripted modules".

## Counts per binary

Before, all features (default in brackets where it differs): unittests 6, alloc 7, client 7, connect 20, coroutine 30, layer 35, log 1, messages 57, proxy 0 (3 ignored), query 16 [0], rfc1945 28, rfc9112 106, sse 39; 352 run [336].

After, all features: unittests 152 [136 default, 35 none, 46 `connect`, 61 `url`], alloc 7, client 1, connect 14, coroutine 17, layer 8, log 1, proxy 0 (3 ignored), rfc1945 20, rfc9112 87, sse 6; 313 run [297]. Doctests unchanged (8, 2 ignored).

## Tests that went, and what covers them

D rows (27):

- tests/rfc1945.rs: `http10_200_ok`, `http10_version` by `send::body_length_completes`; the four redirect tests by the `HttpRedirect::from_response` tests of src/rfc9110/send.rs; `send::body_eof_completes` by `body_read_to_eof`, now fed in two reads and asserting no keep-alive; `send::keep_alive_when_server_says_so` by `keep_alive_true_on_connection_keep_alive`.
- tests/rfc9112.rs: `chunks_wiki_ru`, `chunks_github_frewsxcv`, `chunks_single`, `chunks_empty_body`, `chunks_extension_ignored` by `chunk::wiki_ru_multi_chunk`, `chunk::github_frewsxcv_test_vector`, `chunk::single_chunk`, `chunk::empty_body`, `chunk::ignored_extension`; `send::body_chunks_completes` by `body_chunked` and `host_generated_from_url` (src/rfc9112/request.rs); `send::body_length_completes` by `body_content_length`; `send::body_eof_completes` by `body_read_to_eof`, now fed in two reads; `send::redirect_yields_wants_redirect` by `redirect_same_origin` (src/rfc9110/send.rs) and `keep_alive_true_by_default_on_http11`.
- tests/sse.rs: `client::skips_interim_response` by tests/rfc9112.rs `interim_responses_skipped`; `client::rejects_invalid_request_before_writing` by tests/layer.rs `invalid_request_opens_no_connection`; `client::one_event_split_across_two_chunks`, `client::event_with_id_and_type`, `client::comment_lines_are_skipped` by the parser's `incomplete_then_resumed`, `event_and_id_fields`, `comment_lines_ignored`; `client::close_closes_the_connection_of_an_unfinished_stream` by `end_stream_cuts_a_body_not_read_whole_and_keeps_one_read_whole`.
- tests/coroutine.rs: `well_known::layer_answers_the_probe_with_its_proposal` by tests/layer.rs `redirect_decide_answered_with_the_proposal` and `well_known::redirect_surfaces_redirect_url`; `well_known::host_following_without_auth_drops_the_credentials` by `redirect_follow_without_auth_drops_only_the_credentials` and `well_known::host_following_with_auth_sends_the_credentials`.
- tests/layer.rs: `a_refusal_is_told_from_a_failure_of_the_exchange` by `is_refused_tells_a_refusal_from_a_failure` (src/coroutine.rs), `invalid_request_opens_no_connection`, `refused_connection_fails_with_connect` and `origin_refuses_a_scheme_other_than_http_and_https`.
- tests/client.rs: `refused_and_lost_connections_differ` by tests/layer.rs `refused_connection_fails_with_connect` and `is_refused_tells_a_refusal_from_a_failure`.

P rows replaced by the tables of src/layer.rs (27; 2 more kept, see below):

- `send_reuses_the_connection_of_its_origin`: `take_idle_lends_the_connection_of_its_origin_only`, `probe_verdict_finds_alive_only_what_is_silent`.
- `send_reopens_a_connection_the_server_closed`, `send_never_reads_bytes_left_past_a_response`: `probe_verdict_finds_alive_only_what_is_silent`.
- `send_reopens_a_connection_the_server_refused_to_keep`: `keep_keeps_one_connection_per_origin_while_the_server_allows_it`.
- `send_keeps_one_connection_per_origin_and_profile`: `origin_tells_scheme_host_port_and_profile_apart`, `take_idle_lends_the_connection_of_its_origin_only`.
- `failed_exchange_closes_its_connection`: `discard_leaves_an_interrupted_connection_stale_and_closes_the_others`.
- `interrupted_exchange_closes_its_connection_at_the_next`: the same, and `leave_stale_takes_the_handle_back_to_close_it_later`.
- `stream_reads_the_body_in_pieces_then_keeps_the_connection`, `stream_closed_early_closes_its_connection`: `end_stream_cuts_a_body_not_read_whole_and_keeps_one_read_whole` (the piecewise read stays with the `chunk_stream` tests of tests/rfc9112.rs).
- `dropped_send_closes_its_connection_at_the_next`: `retire_busy_leaves_the_handles_of_dropped_exchanges_to_close`.
- `dropped_send_closes_its_connection_at_close`, tests/client.rs `connections_close_opens_a_fresh_connection_next`: `retire_leaves_every_idle_and_stream_connection_to_close`, `retire_busy_leaves_the_handles_of_dropped_exchanges_to_close`.
- `reused_connection_reset_before_the_response_is_retried`, `reused_connection_failing_the_write_is_retried`, `stream_on_a_lost_reused_connection_is_retried`, `propfind_on_a_lost_reused_connection_is_retried`, `webdav_safe_methods_on_a_lost_reused_connection_are_retried`, `every_safe_method_on_a_lost_reused_connection_is_retried`: `after_error_resends_a_safe_request_lost_with_a_reused_connection`.
- `post_on_a_lost_reused_connection_is_not_retried`, `methods_left_out_on_a_lost_reused_connection_are_not_retried`: `after_error_fails_a_write_lost_with_a_reused_connection`.
- `put_and_delete_on_a_lost_reused_connection_fail_with_the_network_error`: the same, and `http_send_error_finds_a_failure_never_a_refusal`.
- `reused_connection_lost_after_the_first_response_byte_is_not_retried`: `after_error_fails_once_a_byte_of_the_response_came`.
- `fresh_connection_lost_is_not_retried`, `retry_lost_too_is_not_retried_again`: `after_error_fails_on_a_new_connection`.
- `reconnect_after_the_probe_fails_with_connect`, `retry_failing_to_connect_fails_with_connect`: the probe and resend tables, and `refused_connection_fails_with_connect`.
- tests/client.rs `idle_connection_a_dropped_run_left_out_of_step_is_reopened`: `after_error_reopens_a_reused_connection_out_of_step_for_any_method`, `retire_busy_leaves_the_handles_of_dropped_exchanges_to_close`.

U rows rewritten under another name: tests/layer.rs `url_scheme_is_checked_before_connecting` is `origin_refuses_a_scheme_other_than_http_and_https`; tests/client.rs `send_keeps_the_connection_from_command_to_command` is `endpoint_is_tcp_for_http_and_tls_offering_the_alpn_for_https`, `http10_send_refuses_another_scheme_before_connecting` is `http10_exchange_refuses_another_scheme_before_connecting`.

F rows rewritten by hand: tests/client.rs `http10_send_opens_and_closes_a_connection_of_its_own` is `http10_exchange_opens_and_closes_a_connection_of_its_own` (src/client.rs); tests/sse.rs `client::writes_request_and_parses_headers`, `rejects_non_chunked_response`, `rejects_compressed_chunked_response`, `single_event_frame`, `multiple_events_across_chunks`, `err_on_line_over_limit` are `opening_writes_the_request_and_keeps_the_head`, `opening_refuses_a_sized_response`, `opening_refuses_a_compressed_chunked_response_and_closes_it`, `reading_gives_the_event_then_nothing`, `reading_goes_on_across_body_pieces`, `reading_a_line_over_the_limit_ends_the_stream`.

## Left for the owner

- Q3: `send_runs_as_a_send_future` stays in tests/client.rs with the fake net module it needs.
- Q4: the SSE tests drive `SseStream` over `NetIo`, the API as it is.
- Q5: tests/layer.rs keeps its 6 H tests and the 2 P tests of the resend and probe-off branches (`reused_connection_lost_before_the_response_is_retried`, `without_the_probe_a_closed_connection_is_found_by_its_request`) beside the tables; the reopen branch is pinned by the P1 table only.
- Q1, Q2: tests/proxy.rs unchanged; the integration gaps G1 to G7 need the std host Q2 rules and new containers (Radicale, Stalwart), none written.

Capabilities moved: packaging (test levels only). No behaviour changed.
