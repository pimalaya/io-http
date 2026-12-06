---
cairn: delta
change: query-serializer
---

## ADDED Requirements

### Requirement: Query parameters are serialized or refused

Behind the `serde` feature, `rfc3986::query::http_query_serialize` SHALL flatten a struct into `(key, value)` pairs in field order, the keys being the serde field names: a scalar or a unit enum variant gives one pair, `None` and an empty sequence give none, a sequence gives one pair per element under its key, and a newtype is transparent. A value that is not such a struct, or a field that is not one of those, SHALL fail the whole call with `HttpQuerySerializeError::UnsupportedShape`, never give a shorter list. `http_query_field_serialize` SHALL apply the field rules to one value under a given key. `http_query_append` SHALL append the pairs to a URL percent-encoded, and SHALL leave the URL as it was when there is no pair or when the serialization fails.

#### Scenario: A page token beside a nested struct
- GIVEN a parameter struct holding a page token and a field that is itself a struct
- WHEN it is serialized
- THEN the call fails with `UnsupportedShape`, and no pair is returned

#### Scenario: Nothing set
- GIVEN a parameter struct whose options are all `None` and whose sequences are empty
- WHEN it is appended to `https://example.com/api/v1/colors`
- THEN the URL is unchanged, without a trailing `?`

## MODIFIED Requirements

## REMOVED Requirements
