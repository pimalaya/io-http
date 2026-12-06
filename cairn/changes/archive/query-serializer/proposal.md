---
cairn: change
id: query-serializer
status: landed
created: 2026-12-06
---

# One query serializer for the API crates

## Why

The coroutine-v2 audit of 2026-12-06 found five copies of one serde serializer, about 400 lines each, turning a flat parameter struct into URL query pairs: io-gmail (src/v1/query.rs), io-gcal (src/v3/query.rs), io-gpeople (src/v1/query.rs), io-gtasks (src/v1/query.rs) and io-msgraph (src/v1/query.rs). The copies drifted on a defect: io-gmail's `to_query_pairs` returns a `Result`, the four others end in `unwrap_or_default()`, so a parameter struct that cannot be flattened sends its request with no query at all (no page token, no sync token) and no error.

Owner ruling of 2026-12-06: one copy, in io-http, behind a cargo feature bringing serde as an optional dependency.

## What

A `serde` feature (`serde = ["dep:serde"]`, off by default) and the optional dependency `serde = { version = "1", default-features = false, features = ["alloc"] }`: without `alloc`, serde gives `Serializer::collect_str` no default body. A dev-dependency on serde with `derive` for the tests. The module is `rfc3986::query` (src/rfc3986/query.rs), beside `rfc3986::path`, which already builds URLs: the query is §3.4 of the same RFC. It needs neither `client` nor `std`.

| Item | Was (io-gmail) | Is |
|------|----------------|----|
| Struct to pairs | `to_query_pairs(&T) -> Result<Vec<(String, String)>, GmailQueryError>` | `http_query_serialize(&T) -> Result<Vec<(String, String)>, HttpQuerySerializeError>` |
| One field to pairs | `to_field_pairs(&'static str, &T) -> Result<Vec<(String, String)>, GmailQueryError>` | `http_query_field_serialize(&'static str, &T) -> Result<Vec<(String, String)>, HttpQuerySerializeError>` |
| Pairs onto a URL | none (io-gcal, io-gtasks: `append_query_pairs(&mut Url, &T)`) | `http_query_append(&mut Url, &T) -> Result<(), HttpQuerySerializeError>` |
| Flag predicate | `is_false(&bool) -> bool` | `http_query_is_false(&bool) -> bool` |
| Error | `struct GmailQueryError(String)` | `enum HttpQuerySerializeError { UnsupportedShape, Custom(String) }` |

The names follow `http_url_build` and `HttpUrlBuildError` of the sibling module: domain, target, verb, extension.

## The four other copies against io-gmail's

The two serializers proper (`QuerySerializer`, `StructQuery`, `FieldQuery`, `SeqQuery`) are the same in the five copies, the error type's name apart: every difference sits in the entry points, the error and the docs.

**io-msgraph.** `to_query_pairs` returns a `Vec` and swallows a failure into an empty one; no `to_field_pairs`, no `is_false`; the message starts lowercase (`query parameters must be ...`); the header speaks of OData options. The module is not gated behind `client` there.

**io-gcal.** `to_query_pairs` and `to_field_pairs` return a `Vec` and swallow; `append_query_pairs(&mut Url, &T)` is added, which leaves the URL untouched when nothing is serialized, where `query_pairs_mut()` alone appends a bare `?`; `is_false` and the capitalised message as io-gmail.

**io-gpeople.** `to_query_pairs` and `to_field_pairs` return a `Vec` and swallow; `to_field_mask(&[T]) -> String` is added, joining the names of unit variants with commas over `to_field_pairs("", ..)`; the error is named `QueryError`, without the domain prefix; the message starts lowercase; the doc of `to_field_pairs` also says a sequence gives one pair per element.

**io-gtasks.** `to_query_pairs` returns a `Vec` and swallows; `append_query_pairs` as io-gcal; no `to_field_pairs`; `is_false` and the capitalised message as io-gmail.

## What the shared copy keeps

- **The `Result`, everywhere** (io-gmail's): `http_query_serialize`, `http_query_field_serialize` and `http_query_append` fail on a value they cannot flatten. This is the defect the audit found, so the four swallowing copies lose.
- **`to_field_pairs`** (io-gmail, io-gcal, io-gpeople): kept, three crates call it.
- **`is_false`** (four copies): kept, prefixed, since every public item of io-http carries its domain.
- **`append_query_pairs`** (io-gcal, io-gtasks, not io-gmail): kept, failing instead of swallowing. It handles what io-gmail's call sites do not: `url.query_pairs_mut().extend_pairs(..)` with no pair leaves a bare `?` on the URL. `url` is already a dependency of io-http.
- **`to_field_mask`** (io-gpeople only): left out. A comma-joined field mask is one API's wire format with one consumer; io-gpeople keeps it, three lines over `http_query_field_serialize`.
- **The error**: an enum written by hand, as the other errors of the crate. `UnsupportedShape` is the one refusal of the serializer (a `String` built on each failure in the five copies), `Custom(String)` holds the message of a `Serialize` impl that failed on its own, which serde's `ser::Error::custom` requires an error to accept.
- **The message**: io-http's form, `HTTP serialize query failed: parameters must be a flat struct of scalars and sequences`, and `HTTP serialize query failed: <message>` for `Custom`. It starts with a capital as io-gmail's, io-gcal's and io-gtasks's; io-msgraph's and io-gpeople's lowercase start goes against the family rule for error messages.
- **The docs**: no API named (the copies say Gmail, Calendar, People, Tasks, OData); the sequence rule of io-gpeople's `to_field_pairs` doc is kept, being true of every copy.
- **Imports**: `core` before `alloc` (io-msgraph, io-gtasks, and io-http's own files), not io-gmail's order.

## Questions

1. `http_query_is_false` is a long name for a `skip_serializing_if` path. The prefix rule is strict, so it is prefixed; a consumer may alias it at import.
2. io-gmail builds its list URLs with `url.query_pairs_mut().extend_pairs(to_query_pairs(params)?)`, a bare `?` when no parameter is set. Moving it to `http_query_append` drops that `?` from the request line: right by io-gcal's and io-gtasks's tests, but a wire change in io-gmail to decide there.
3. `to_field_mask` staying in io-gpeople means it returns a `Result` there (or keeps an infallible signature over a mask of unit variants it knows cannot fail): 24 call sites, to decide in io-gpeople.

## Tests

tests/query.rs merges the tests of the five copies (io-gcal's and io-gtasks's tests/query.rs, the same file twice; `serializes_params_into_query_pairs` and `refuses_params_it_cannot_flatten` of io-gmail's tests/coroutines.rs; `serializes_params_into_query_pairs` and the serializer half of `joins_field_masks` of io-gpeople's; `query_pairs_rename_to_odata_options` of io-msgraph's): one `Params` struct carries the shapes of all five (camelCase and literal renames, a `$top` key, an `Option<bool>`, a slice of strings, a slice of renamed unit variants, a skipped flag). The refusals assert `Err(HttpQuerySerializeError::UnsupportedShape)` where io-gcal's and io-gtasks's asserted an empty list, which was the swallow.

## Consumers

Not edited here. Each API crate turns on `io-http/serde` in its `client` feature and deletes its query.rs and the tests of it; io-msgraph's `v1::query` is not behind `client` today while io-http is optional there.

| Crate | Old | New | Error handling |
|-------|-----|-----|----------------|
| io-gmail | `v1::query::{to_query_pairs, to_field_pairs, is_false, GmailQueryError}` | `io_http::rfc3986::query::{http_query_serialize, http_query_field_serialize, http_query_is_false, HttpQuerySerializeError}` | unchanged, every site already uses `?`; `From<GmailQueryError> for GmailSendError` (src/v1/send.rs:221) becomes `From<HttpQuerySerializeError>` |
| io-gcal | `v3::query::{append_query_pairs, to_query_pairs, to_field_pairs, is_false, GcalQueryError}` | `http_query_append`, `http_query_serialize`, `http_query_field_serialize`, `http_query_is_false`, `HttpQuerySerializeError` | every `append_query_pairs` and `to_field_pairs` site now fails |
| io-gpeople | `v1::query::{to_query_pairs, to_field_pairs, is_false, QueryError}`, `to_field_mask` | `http_query_serialize`, `http_query_field_serialize`, `http_query_is_false`, `HttpQuerySerializeError`; `to_field_mask` stays | every `to_query_pairs` and `to_field_pairs` site now fails |
| io-gtasks | `v1::query::{append_query_pairs, to_query_pairs, is_false, GtasksQueryError}` | `http_query_append`, `http_query_serialize`, `http_query_is_false`, `HttpQuerySerializeError` | every `append_query_pairs` site now fails |
| io-msgraph | `v1::query::{to_query_pairs, MsgraphQueryError}` | `http_query_serialize`, `HttpQuerySerializeError` | every `to_query_pairs` site now fails |
| Himalaya | `io_gmail::v1::query::to_query_pairs`, `io_msgraph::v1::query::to_query_pairs` | `io_http::rfc3986::query::http_query_serialize`, with `io-http/serde` | the three Graph sites now fail |

Call sites whose error handling changes (paths under each crate's src/, lines of the `coroutine-v2` checkouts on 2026-12-06):

- io-gcal, `append_query_pairs`: v3/rest/acl/list.rs:51, v3/rest/acl/watch.rs:36, v3/rest/calendar_list/list.rs:61, v3/rest/calendar_list/watch.rs:33, v3/rest/events/import.rs:87, v3/rest/events/insert.rs:78, v3/rest/events/instances.rs:63, v3/rest/events/list.rs:121, v3/rest/events/patch.rs:61, v3/rest/events/update.rs:61, v3/rest/events/watch.rs:38, v3/rest/settings/list.rs:45, v3/rest/settings/watch.rs:33.
- io-gcal, `to_field_pairs`: v3/rest/events/delete.rs:51, v3/rest/events/move.rs:45, v3/rest/events/quick_add.rs:46.
- io-gpeople, `to_query_pairs`: v1/rest/contact_groups/list.rs:73, v1/rest/other_contacts/list.rs:86, v1/rest/people/connections/list.rs:93, v1/rest/people/list_directory_people.rs:91, v1/rest/people/search_directory_people.rs:89.
- io-gpeople, `to_field_pairs`: v1/rest/people/create_contact.rs:41, v1/rest/people/delete_contact_photo.rs:57, v1/rest/people/get_batch_get.rs:64, v1/rest/people/get.rs:48, v1/rest/people/list_directory_people.rs:90, v1/rest/people/search_contacts.rs:56, v1/rest/people/search_directory_people.rs:88, v1/rest/people/update_contact.rs:63.
- io-gtasks, `append_query_pairs`: v1/rest/tasklists/list.rs:41, v1/rest/tasks/list.rs:77, v1/rest/tasks/move.rs:56.
- io-msgraph, `to_query_pairs`: v1/rest/users/calendars/list.rs:58, v1/rest/users/contact_folders/child_folders.rs:45, v1/rest/users/contact_folders/list.rs:57, v1/rest/users/contacts/list.rs:82, v1/rest/users/events/calendar_view.rs:51, v1/rest/users/events/instances.rs:48, v1/rest/users/events/list.rs:84, v1/rest/users/mail_folders/child_folders.rs:43, v1/rest/users/mail_folders/list.rs:59, v1/rest/users/messages/delta.rs:134, v1/rest/users/messages/list.rs:87, v1/rest/users/todo/lists/list.rs:57, v1/rest/users/todo/tasks/list.rs:76.
- Himalaya, `to_query_pairs` of io-msgraph: msgraph/mail_folders/child_folders.rs:76, msgraph/mail_folders/list.rs:78, msgraph/messages/list.rs:122. Its Gmail site (gmail/client.rs:156) already maps the error.

Sites that only rename: io-gmail's `to_query_pairs` (v1/rest/drafts/list.rs:63, history/list.rs:64, messages/list.rs:68, threads/list.rs:65) and `to_field_pairs` (v1/rest/drafts/get.rs:34, messages/get.rs:59, messages/import.rs:49, messages/insert.rs:37, threads/get.rs:38), and every `skip_serializing_if = "is_false"` attribute (io-gmail 3, io-gcal 12, io-gpeople 3, io-gtasks 3).
