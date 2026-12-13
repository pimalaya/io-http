---
cairn: spec
capability: packaging
status: current
---

# Packaging

Which cargo feature builds what. `client` gates the coroutines, the layer and the commands; below `client`, `connect` and `url` each build alone. No feature builds a host.

### Requirement: CONNECT builds without a URL parser

The `connect` feature SHALL build `http11_connect`, `http11_headers_read` and the response types they use with io-free and io-net as the only dependencies added to the always-on ones, without `url` and without std. The `url` feature SHALL gate what holds a parsed URL (`HttpRequest`, its HTTP/1.0 and HTTP/1.1 serialisers, `http_url_build`); `client` SHALL imply `connect` and `url`, and `serde` SHALL imply `url`. Every feature set SHALL build, none included.

#### Scenario: A host opening tunnels
- GIVEN a crate depending on io-http with `default-features = false, features = ["connect"]`
- WHEN it builds
- THEN neither `url` nor its dependencies are in its graph, and `http11_connect` is there

### Requirement: No host in the crate

io-http SHALL have no `std` feature and no dependency building a host (sockets, TLS, proxy): the crate SHALL stay no_std whatever its features, and its defaults SHALL be `["client"]`. Its tests SHALL run the commands on test catalogues over scripted modules, never on io-net-std, which depends on io-http.

#### Scenario: An application on io-net-std
- GIVEN an application whose catalogue names io-net-std as its net module
- WHEN it builds with io-http
- THEN one io-http is in its graph, io-net-std's `CONNECT` and the commands sharing it
