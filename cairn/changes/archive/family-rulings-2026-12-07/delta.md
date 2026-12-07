---
cairn: delta
change: family-rulings-2026-12-07
---

## ADDED Requirements

### Requirement: The client module splits by concern

`client` SHALL hold the `HttpClient` and `HttpClientAsync` traits and `IO`, `client::error` SHALL hold `HttpClientError`, and `client::std` (`std` feature) SHALL hold `HttpClientStd`, `SseStream` and `HTTP_READ_TIMEOUT`. No module SHALL re-export another's items.

#### Scenario: An API crate's std client
- GIVEN an API crate wrapping the std client
- WHEN it imports `client::{HttpClient, error::HttpClientError, std::{HttpClientStd, HTTP_READ_TIMEOUT}}`
- THEN it builds, and `client::HttpClientStd` does not

## MODIFIED Requirements

## REMOVED Requirements
