---
cairn: log
change: coroutine-v2
landed: 2026-12-05
---

# io-http on io-free, and the HTTP layer

io-http left its own coroutine model (`HttpCoroutine`, `HttpYield`, `HttpSendYield`, `http_try!`) for io-free: every exchange is an `async fn` over io-free's network requests, the response framed in the host's read buffer, a 3xx returned as a response (`HttpRedirect::from_response` tells where it points). The exchange request `HttpSend` and the streaming requests `HttpStreamOpen`, `HttpStreamRead`, `HttpStreamClose` form the `Http` vocabulary, answered by `HttpLayer` (one connection per origin, probed before reuse with a zero-timeout read, an idempotent request lost with a reused connection sent again once, `HttpSendError::Connect` apart from a failure under way, dropped exchanges' connections closed at the next call) or by a host's own HTTP stack. The SSE parser has no I/O (`feed`, `next_frame`), the well-known probe asks `HttpSend`, the `HttpClient`/`HttpClientAsync` pair has one `run` over `Http`, and `HttpClientStd` answers with the layer over pimalaya-stream's `NetHost` with a read deadline (`HTTP_READ_TIMEOUT`) also bounding the connect, the TLS handshake and writes. The TLS features went: the application picks a provider on pimalaya-stream.

The fresh review of 2026-12-05 (two reviewers) added nine fixes before landing: a 101 never reusable, a chunk the size of a buffer that never grows completing, HTTP/1.0 with Transfer-Encoding and Transfer-Encoding beside Content-Length never reusable, redirects from 301, 302, 303, 307 and 308 only, the request body written in `WRITE_CHUNK` pieces, dropped exchanges closing their connections, the zero-timeout probe, the idempotent retry, and `Connect` for a connection that could not open.

Capabilities moved: exchange, chunked, layer, sse, std-client, messages. The spec was written as current when the cairn was created (log 2026-12-05-cairn); folding added what it lacked: std-client gained its own requirement "The std client has a read deadline" (the `Connect` and `Net` split of a timeout, and the scenarios of a silent TLS server and of a server that stops reading), and the trait pair's `send` giving a redirect; sse gained "The SSE parser has no I/O".

Verified by the change's tasks: the 227 tests of master kept under their names on scripted hosts; new tests for the layer (reuse, server close, refused reuse, bytes past a response, origins and profiles, redirect, interruption, streams, retry, dropped sends), a real `NetHost` in tests/layer.rs and tests/client.rs, and the allocation guards of tests/alloc.rs; each review fix starting from a regression test seen failing on the code before it (fix 5 a guard passing before and after); the fuzz target's corpus replayed, 1.4 million runs clean.

Left open, outside this change: the nine API crates' ports onto `Yields<HttpSend>`, and the review findings listed for the owner in the archived tasks.md.
