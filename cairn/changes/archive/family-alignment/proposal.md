---
cairn: change
id: family-alignment
status: landed
created: 2026-12-06
---

# One API shape across the io-free family: io-http's part

## Why

The cross-crate review of 2026-12-06 gathered the drifts between the io-free ports in io-free's cairn/changes/family-alignment/proposal.md, and the owner ruled on them the same day (its section "Owner rulings, 2026-12-06"). io-http is the base of io-oauth, io-jmap, io-gmail and io-msgraph: what they need in common lands here first, so that they align on it instead of copying it.

## What

The rulings applied here, by their number in io-free's proposal:

- 3, the profile: `HttpYield::set_profile` stamps the profile of an exchange (`Send`, `StreamOpen`); `HttpClientStd::send_http10` takes `HttpSendParams` and connects with their profile, the one place hard-coding profile 0; the `HttpClient` pair's docs say the host stamps it.
- 3a, the read deadline: `HttpClientStd` sets its `read_timeout` with pimalaya-stream's `NetHost::set_read_timeout` (beside the connect and write timeouts) instead of rewriting each read; the `run` docs say the coroutines read with no deadline of their own.
- 6, a network failure told apart: `coroutine::http_send_error`, the one walk of a source chain the API crates' errors call, refusals filtered out, and `HttpClientError::http_send_error`.
- 7, redirects for implementors: the `HttpClient` pair's docs and the layer spec say a host hands a 3xx back unchanged and never follows it, answering `HttpRedirectDecide` to decide one.
- 7b, a host may decide a redirect: the request `HttpRedirectDecide` (`HttpRedirectDecideParams { status, method, from, to, same_origin, proposed }`, output `HttpRedirectDecision { Stop, FollowWithoutAuth, FollowWithAuth }`) in the `Http` vocabulary, `HttpLayer::answer` replying `proposed`; `http_redirect_follow`, the helper the API crates call on a response; `http_well_known` asking it, five hops at most.
- 8, URL redaction: every URL io-http prints goes through `HttpUrlLog`; the two that did not (the invalid base URL of `HttpUrlBuildError` and `HttpWellKnownError`) now do.
- 9, the std client: `HttpClientStd::close_connections`, a redacting `Debug`, `http/1.1` offered by default by `HttpClientStd` and `HttpLayer` from one source (`HttpClientStd::default_alpn` returns the layer's default).
- 10, the feature gate: the `client` module, the trait pair, `HttpClientError` and `IO`, under the `client` feature, buildable without std or pimalaya-stream's `net`; `HttpClientStd`, `SseStream` and `HTTP_READ_TIMEOUT` under `std`.
- 13, the scripted host: src/script.rs keeps its shape; nothing added (see tasks.md).

### Why `HttpRedirectDecide` sits in the `Http` vocabulary

Every trait pair of the API crates runs over `Http` (`JmapClient::run`, `Oauth20Client::run` and the others), so a request of that vocabulary reaches every host with no new vocabulary per crate; a host already delegating to `HttpLayer::answer` sees no change, the layer replying the proposal; and a host matching `HttpYield` arm by arm gets a compile error naming the new request instead of a silent default. As its own request type, a coroutine needing it still bounds its vocabulary precisely, `Yields<HttpSend> + Yields<HttpRedirectDecide>`. The cost is a breaking change for hosts matching every arm and for vocabularies forwarding the `Http` requests, which must yield it.

### Consumers moved

Every API crate asking `HttpSend` (io-jmap, io-webdav, io-msgraph, io-gmail, io-gcal, io-gpeople, io-gtasks, io-oauth, io-pim-discovery): their Http-level test hosts and any host matching `HttpYield` arm by arm add the `RedirectDecide` arm. io-jmap's `jmap_session_get` and io-oauth's discoveries move onto `http_redirect_follow`; io-oauth wraps `HttpClientStd`. Capabilities: layer, std-client, messages.
