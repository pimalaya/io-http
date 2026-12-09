---
cairn: spec
capability: packaging
status: current
---

# Packaging

Which cargo feature builds what. `client` gates the coroutines, the layer and the client traits, `std` the blocking client on pimalaya-stream; below `client`, `connect` and `url` each build alone.

### Requirement: CONNECT builds without a URL parser

The `connect` feature SHALL build `http11_connect`, `http11_headers_read` and the response types they use with io-free as the only dependency added to the always-on ones, without `url` and without std. The `url` feature SHALL gate what holds a parsed URL (`HttpRequest`, its HTTP/1.0 and HTTP/1.1 serialisers, `http_url_build`); `client` SHALL imply `connect` and `url`, and `serde` SHALL imply `url`. Every feature set SHALL build, none included.

#### Scenario: A host opening tunnels
- GIVEN a crate depending on io-http with `default-features = false, features = ["connect"]`
- WHEN it builds
- THEN neither `url` nor its dependencies are in its graph, and `http11_connect` is there
