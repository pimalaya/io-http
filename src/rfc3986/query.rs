//! # URL query
//!
//! URL query pairs from a parameter struct ([RFC 3986 §3.4]).
//!
//! A no_std serde serializer flattening a struct of scalars, options
//! and sequences into `(key, value)` string pairs, which `url` encodes.
//! Keys are the serde field names; `None` and an empty sequence give
//! nothing, and a sequence gives one pair per element under its key.
//!
//! [RFC 3986 §3.4]: https://www.rfc-editor.org/rfc/rfc3986#section-3.4

use core::{error::Error, fmt};

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use serde::{
    Serialize, Serializer,
    ser::{Error as SerError, Impossible, SerializeSeq, SerializeStruct},
};
use url::Url;

/// Failure causes when serializing a value into query pairs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HttpQuerySerializeError {
    /// The value is not a flat struct of scalars, options and
    /// sequences, or one of its fields is not one of those.
    UnsupportedShape,
    /// A `Serialize` impl of the value failed with this message.
    Custom(String),
}

impl fmt::Display for HttpQuerySerializeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedShape => f.write_str(
                "HTTP serialize query failed: parameters must be a flat struct of scalars and sequences",
            ),
            Self::Custom(message) => write!(f, "HTTP serialize query failed: {message}"),
        }
    }
}

impl Error for HttpQuerySerializeError {}

impl SerError for HttpQuerySerializeError {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self::Custom(msg.to_string())
    }
}

/// Serializes `value` into URL query `(key, value)` pairs, not yet
/// percent-encoded.
///
/// Refs: <https://www.rfc-editor.org/rfc/rfc3986#section-3.4>
pub fn http_query_serialize<T>(value: &T) -> Result<Vec<(String, String)>, HttpQuerySerializeError>
where
    T: Serialize + ?Sized,
{
    value.serialize(QuerySerializer)
}

/// Serializes one field `value` into URL query pairs under `key`.
///
/// Same rules as a struct field of [`http_query_serialize`]: `None`
/// gives nothing, a sequence one pair per element and a unit enum
/// variant its serde name.
pub fn http_query_field_serialize<T>(
    key: &'static str,
    value: &T,
) -> Result<Vec<(String, String)>, HttpQuerySerializeError>
where
    T: Serialize + ?Sized,
{
    let mut pairs = Vec::new();
    let field = FieldQuery {
        key,
        pairs: &mut pairs,
    };

    value.serialize(field)?;
    Ok(pairs)
}

/// Appends the query pairs of `params` to `url`, percent-encoded.
///
/// Parameters serializing to nothing leave the URL untouched, without
/// a bare `?`; a failure leaves it untouched too.
pub fn http_query_append<T>(url: &mut Url, params: &T) -> Result<(), HttpQuerySerializeError>
where
    T: Serialize + ?Sized,
{
    let pairs = http_query_serialize(params)?;

    if !pairs.is_empty() {
        url.query_pairs_mut().extend_pairs(pairs);
    }

    Ok(())
}

/// Predicate for `#[serde(skip_serializing_if = ...)]` on a bool flag
/// that only appears in the query when set.
pub fn http_query_is_false(value: &bool) -> bool {
    !*value
}

/// Top-level serializer: only a struct maps to query pairs.
struct QuerySerializer;

impl Serializer for QuerySerializer {
    type Ok = Vec<(String, String)>;
    type Error = HttpQuerySerializeError;
    type SerializeSeq = Impossible<Self::Ok, Self::Error>;
    type SerializeTuple = Impossible<Self::Ok, Self::Error>;
    type SerializeTupleStruct = Impossible<Self::Ok, Self::Error>;
    type SerializeTupleVariant = Impossible<Self::Ok, Self::Error>;
    type SerializeMap = Impossible<Self::Ok, Self::Error>;
    type SerializeStruct = StructQuery;
    type SerializeStructVariant = Impossible<Self::Ok, Self::Error>;

    fn serialize_struct(
        self,
        _name: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Ok(StructQuery {
            pairs: Vec::with_capacity(len),
        })
    }

    fn serialize_newtype_struct<T>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error>
    where
        T: Serialize + ?Sized,
    {
        value.serialize(self)
    }

    fn serialize_bool(self, _: bool) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_i8(self, _: i8) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_i16(self, _: i16) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_i32(self, _: i32) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_i64(self, _: i64) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_u8(self, _: u8) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_u16(self, _: u16) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_u32(self, _: u32) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_u64(self, _: u64) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_f32(self, _: f32) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_f64(self, _: f64) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_char(self, _: char) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_str(self, _: &str) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_bytes(self, _: &[u8]) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_some<T>(self, _: &T) -> Result<Self::Ok, Self::Error>
    where
        T: Serialize + ?Sized,
    {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_newtype_variant<T>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<Self::Ok, Self::Error>
    where
        T: Serialize + ?Sized,
    {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
}

/// Collects one field at a time into query pairs.
struct StructQuery {
    pairs: Vec<(String, String)>,
}

impl SerializeStruct for StructQuery {
    type Ok = Vec<(String, String)>;
    type Error = HttpQuerySerializeError;

    fn serialize_field<T>(&mut self, key: &'static str, value: &T) -> Result<(), Self::Error>
    where
        T: Serialize + ?Sized,
    {
        value.serialize(FieldQuery {
            key,
            pairs: &mut self.pairs,
        })
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(self.pairs)
    }
}

/// Serializes a single field value under a fixed key, pushing one pair
/// per scalar and one per sequence element (skipping `None`).
struct FieldQuery<'a> {
    key: &'static str,
    pairs: &'a mut Vec<(String, String)>,
}

impl FieldQuery<'_> {
    fn push(self, value: String) -> Result<(), HttpQuerySerializeError> {
        self.pairs.push((self.key.to_string(), value));
        Ok(())
    }
}

impl<'a> Serializer for FieldQuery<'a> {
    type Ok = ();
    type Error = HttpQuerySerializeError;
    type SerializeSeq = SeqQuery<'a>;
    type SerializeTuple = Impossible<(), HttpQuerySerializeError>;
    type SerializeTupleStruct = Impossible<(), HttpQuerySerializeError>;
    type SerializeTupleVariant = Impossible<(), HttpQuerySerializeError>;
    type SerializeMap = Impossible<(), HttpQuerySerializeError>;
    type SerializeStruct = Impossible<(), HttpQuerySerializeError>;
    type SerializeStructVariant = Impossible<(), HttpQuerySerializeError>;

    fn serialize_bool(self, v: bool) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_i8(self, v: i8) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_i16(self, v: i16) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_i32(self, v: i32) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_i64(self, v: i64) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_u8(self, v: u8) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_u16(self, v: u16) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_u32(self, v: u32) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_u64(self, v: u64) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_f32(self, v: f32) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_f64(self, v: f64) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_char(self, v: char) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_str(self, v: &str) -> Result<Self::Ok, Self::Error> {
        self.push(v.to_string())
    }
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<Self::Ok, Self::Error> {
        self.push(variant.to_string())
    }
    fn serialize_none(self) -> Result<Self::Ok, Self::Error> {
        Ok(())
    }
    fn serialize_some<T>(self, value: &T) -> Result<Self::Ok, Self::Error>
    where
        T: Serialize + ?Sized,
    {
        value.serialize(self)
    }
    fn serialize_newtype_struct<T>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<Self::Ok, Self::Error>
    where
        T: Serialize + ?Sized,
    {
        value.serialize(self)
    }
    fn serialize_seq(self, _: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Ok(SeqQuery {
            key: self.key,
            pairs: self.pairs,
        })
    }

    fn serialize_bytes(self, _: &[u8]) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_unit(self) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_unit_struct(self, _: &'static str) -> Result<Self::Ok, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_newtype_variant<T>(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: &T,
    ) -> Result<Self::Ok, Self::Error>
    where
        T: Serialize + ?Sized,
    {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_tuple(self, _: usize) -> Result<Self::SerializeTuple, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_map(self, _: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        _: &'static str,
        _: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Err(HttpQuerySerializeError::UnsupportedShape)
    }
}

/// Serializes each sequence element as a repeated-key pair.
struct SeqQuery<'a> {
    key: &'static str,
    pairs: &'a mut Vec<(String, String)>,
}

impl SerializeSeq for SeqQuery<'_> {
    type Ok = ();
    type Error = HttpQuerySerializeError;

    fn serialize_element<T>(&mut self, value: &T) -> Result<(), Self::Error>
    where
        T: Serialize + ?Sized,
    {
        value.serialize(FieldQuery {
            key: self.key,
            pairs: self.pairs,
        })
    }

    fn end(self) -> Result<Self::Ok, Self::Error> {
        Ok(())
    }
}
