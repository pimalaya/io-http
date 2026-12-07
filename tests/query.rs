//! # Query serializer
//!
//! Tests for the query serializer of RFC 3986: what reaches the URL,
//! and what is refused.

#![cfg(feature = "serde")]

use std::collections::BTreeMap;

use io_http::rfc3986::query::{
    HttpQuerySerializeError, http_query_append, http_query_field_serialize, http_query_is_false,
    http_query_serialize,
};
use serde::{Serialize, Serializer, ser::Error as SerError};
use url::Url;

type Map = BTreeMap<String, u32>;

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Params<'a> {
    text: Option<&'a str>,
    #[serde(rename = "iCalUID")]
    ical_uid: Option<&'a str>,
    page_token: Option<&'a str>,
    #[serde(rename = "$top")]
    top: Option<u32>,
    ratio: Option<f32>,
    letter: Option<char>,
    include_hidden: Option<bool>,
    ordering: Option<Ordering>,
    tags: &'a [&'a str],
    sources: &'a [Source],
    #[serde(skip_serializing_if = "http_query_is_false")]
    flag: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum Ordering {
    StartTime,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Source {
    Contact,
    DomainProfile,
}

#[derive(Debug, Default, Serialize)]
struct Nested {
    inner: Inner,
}

#[derive(Debug, Default, Serialize)]
struct Inner {
    value: u32,
}

#[derive(Debug, Serialize)]
struct One<T> {
    field: T,
}

#[derive(Debug, Serialize)]
struct UnitStruct;

#[derive(Debug, Serialize)]
struct NewtypeStruct(u32);

#[derive(Debug, Serialize)]
struct NewtypeParams(One<u32>);

#[derive(Debug, Serialize)]
struct TupleStruct(u32, u32);

#[derive(Debug, Serialize)]
enum Shape {
    Unit,
    Newtype(u32),
    Tuple(u32, u32),
    Struct { value: u32 },
}

#[derive(Debug, Serialize)]
struct Widths {
    small: i8,
    short: i16,
    int: i32,
    long: i64,
    byte: u8,
    ushort: u16,
    uint: u32,
    ulong: u64,
    float: f32,
    double: f64,
}

/// A value that insists on serializing as raw bytes, which no query
/// parameter ever is.
#[derive(Debug)]
struct Bytes;

impl Serialize for Bytes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(b"raw")
    }
}

/// A value whose own `Serialize` impl fails.
#[derive(Debug)]
struct Failing;

impl Serialize for Failing {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(S::Error::custom("boom"))
    }
}

fn pair(key: &str, value: &str) -> (String, String) {
    (String::from(key), String::from(value))
}

/// Asserts that a value cannot be flattened into query pairs at all.
fn rejects<T: Serialize>(value: T) {
    assert_eq!(
        http_query_serialize(&value),
        Err(HttpQuerySerializeError::UnsupportedShape)
    );
}

/// Asserts that a value cannot be flattened as a field, neither on its
/// own nor inside a params struct, which it fails whole.
fn rejects_as_field<T: Serialize>(value: T) {
    assert_eq!(
        http_query_field_serialize("field", &value),
        Err(HttpQuerySerializeError::UnsupportedShape)
    );
    rejects(One { field: value });
}

#[test]
fn flattens_every_supported_shape() {
    let params = Params {
        text: Some("hello"),
        ical_uid: Some("uid@example.org"),
        page_token: Some("page-2"),
        top: Some(7),
        ratio: Some(0.5),
        letter: Some('x'),
        include_hidden: Some(true),
        ordering: Some(Ordering::StartTime),
        tags: &["a", "b"],
        sources: &[Source::Contact, Source::DomainProfile],
        flag: true,
    };

    let pairs = http_query_serialize(&params).unwrap();

    assert_eq!(
        pairs,
        vec![
            pair("text", "hello"),
            pair("iCalUID", "uid@example.org"),
            pair("pageToken", "page-2"),
            pair("$top", "7"),
            pair("ratio", "0.5"),
            pair("letter", "x"),
            pair("includeHidden", "true"),
            pair("ordering", "startTime"),
            pair("tags", "a"),
            pair("tags", "b"),
            pair("sources", "CONTACT"),
            pair("sources", "DOMAIN_PROFILE"),
            pair("flag", "true"),
        ]
    );
}

#[test]
fn drops_what_the_caller_left_unset() {
    let pairs = http_query_serialize(&Params::default()).unwrap();

    assert!(pairs.is_empty(), "got: {pairs:?}");
}

#[test]
fn keeps_the_set_fields_around_the_unset_ones() {
    let params = Params {
        text: Some("is:unread"),
        page_token: None,
        top: Some(10),
        tags: &["INBOX", "UNREAD"],
        flag: false,
        ..Default::default()
    };

    let pairs = http_query_serialize(&params).unwrap();

    assert_eq!(
        pairs,
        vec![
            pair("text", "is:unread"),
            pair("$top", "10"),
            pair("tags", "INBOX"),
            pair("tags", "UNREAD"),
        ]
    );
}

#[test]
fn repeats_the_key_of_a_sequence() {
    let params = Params {
        tags: &["one", "two", "three"],
        ..Default::default()
    };

    let pairs = http_query_serialize(&params).unwrap();

    assert_eq!(pairs.len(), 3);
    assert!(pairs.iter().all(|(key, _)| key == "tags"));
}

#[test]
fn refuses_anything_that_is_not_a_struct() {
    rejects(true);
    rejects(1i8);
    rejects(1i16);
    rejects(1i32);
    rejects(1i64);
    rejects(1u8);
    rejects(1u16);
    rejects(1u32);
    rejects(1u64);
    rejects(1.5f32);
    rejects(1.5f64);
    rejects('x');
    rejects("bare");
    rejects(Option::<u32>::None);
    rejects(Some(1u32));
    rejects(());
    rejects(UnitStruct);
    rejects(Shape::Unit);
    rejects(Shape::Newtype(1));
    rejects(vec![1u32]);
    rejects((1u32, 2u32));
    rejects(TupleStruct(1, 2));
    rejects(Shape::Tuple(1, 2));
    rejects([(String::from("a"), 1u32)].into_iter().collect::<Map>());
    rejects(Shape::Struct { value: 1 });
    rejects(Bytes);
}

#[test]
fn stringifies_every_number_width() {
    let widths = Widths {
        small: -1,
        short: -2,
        int: -3,
        long: -4,
        byte: 1,
        ushort: 2,
        uint: 3,
        ulong: 4,
        float: 0.5,
        double: 1.25,
    };

    let pairs = http_query_serialize(&widths).unwrap();
    let values: Vec<&str> = pairs.iter().map(|(_, value)| value.as_str()).collect();

    assert_eq!(
        values,
        vec!["-1", "-2", "-3", "-4", "1", "2", "3", "4", "0.5", "1.25"]
    );
}

#[test]
fn refuses_a_field_that_is_not_a_scalar_or_a_sequence() {
    rejects_as_field(());
    rejects_as_field(UnitStruct);
    rejects_as_field(Shape::Newtype(1));
    rejects_as_field((1u32, 2u32));
    rejects_as_field(TupleStruct(1, 2));
    rejects_as_field(Shape::Tuple(1, 2));
    rejects_as_field([(String::from("a"), 1u32)].into_iter().collect::<Map>());
    rejects_as_field(Inner::default());
    rejects_as_field(Shape::Struct { value: 1 });
    rejects_as_field(Bytes);
    rejects(Nested::default());
}

#[test]
fn keeps_no_pair_of_a_struct_it_refuses() {
    #[derive(Serialize)]
    struct Mixed {
        page_token: &'static str,
        nested: Inner,
    }

    let params = Mixed {
        page_token: "page-2",
        nested: Inner::default(),
    };

    assert_eq!(
        http_query_serialize(&params),
        Err(HttpQuerySerializeError::UnsupportedShape)
    );
}

#[test]
fn names_what_it_refused() {
    let err = http_query_serialize(&One { field: Failing }).unwrap_err();

    assert_eq!(err, HttpQuerySerializeError::Custom(String::from("boom")));
    assert_eq!(err.to_string(), "HTTP serialize query failed: boom");

    let err = http_query_serialize("bare").unwrap_err();

    assert_eq!(
        err.to_string(),
        "HTTP serialize query failed: parameters must be a flat struct of scalars and sequences"
    );
}

#[test]
fn unwraps_the_newtypes_on_the_way_to_the_wire() {
    let pairs = http_query_serialize(&One {
        field: NewtypeStruct(7),
    });
    assert_eq!(pairs, Ok(vec![pair("field", "7")]));

    let pairs = http_query_serialize(&NewtypeParams(One { field: 7u32 }));
    assert_eq!(pairs, Ok(vec![pair("field", "7")]));
}

#[test]
fn serializes_one_field_under_its_key() {
    let pairs = http_query_field_serialize("format", &Some(Ordering::StartTime));
    assert_eq!(pairs, Ok(vec![pair("format", "startTime")]));

    let pairs = http_query_field_serialize("format", &Option::<Ordering>::None);
    assert_eq!(pairs, Ok(vec![]));

    let sources: &[Source] = &[Source::Contact, Source::DomainProfile];
    let pairs = http_query_field_serialize("sources", sources);
    assert_eq!(
        pairs,
        Ok(vec![
            pair("sources", "CONTACT"),
            pair("sources", "DOMAIN_PROFILE")
        ])
    );

    let sources: &[Source] = &[];
    let pairs = http_query_field_serialize("sources", sources);
    assert_eq!(pairs, Ok(vec![]));
}

#[test]
fn appends_nothing_when_there_is_nothing_to_append() {
    let mut url = Url::parse("https://example.com/api/v1/colors").unwrap();

    http_query_append(&mut url, &Params::default()).unwrap();

    assert_eq!(url.as_str(), "https://example.com/api/v1/colors");
    assert!(url.query().is_none());
}

#[test]
fn appends_the_pairs_percent_encoded() {
    let mut url = Url::parse("https://example.com/api/v1/events").unwrap();
    let params = Params {
        text: Some("a b&c=d"),
        tags: &["x/y"],
        ..Default::default()
    };

    http_query_append(&mut url, &params).unwrap();

    assert_eq!(
        url.as_str(),
        "https://example.com/api/v1/events?text=a+b%26c%3Dd&tags=x%2Fy"
    );
}

#[test]
fn keeps_the_pairs_a_url_already_carries() {
    let mut url = Url::parse("https://example.com/api/v1/events?alt=json").unwrap();
    let params = Params {
        top: Some(1),
        ..Default::default()
    };

    http_query_append(&mut url, &params).unwrap();

    assert_eq!(url.query(), Some("alt=json&%24top=1"));
}

#[test]
fn leaves_the_url_untouched_when_it_refuses() {
    let mut url = Url::parse("https://example.com/api/v1/events?alt=json").unwrap();

    let res = http_query_append(&mut url, &Nested::default());

    assert_eq!(res, Err(HttpQuerySerializeError::UnsupportedShape));
    assert_eq!(url.as_str(), "https://example.com/api/v1/events?alt=json");
}

#[test]
fn only_skips_a_false_flag() {
    assert!(http_query_is_false(&false));
    assert!(!http_query_is_false(&true));
}
