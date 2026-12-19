//! The JSON form of an Operation's input, read strictly (design §11).
//!
//! - `Id`: a UUID in text; `[Id]`: an array of them.
//! - `Money`, `Money+`: `{"minor": "1234", "currency": "BRL"}`, the minor
//!   amount a canonical decimal string.
//! - `Qty`, `Qty+`: a canonical decimal string.
//! - `Int`: a JSON integer with |n| ≤ [`MAX_JSON_INT`].
//! - `Text`, `Bool`: native.
//!
//! A canonical decimal string is digits with an optional leading `-`: no
//! `+`, no leading zero, no spaces, no exponent. A repeated key, an unknown
//! field, a `null`, or a missing required field is refused; an optional
//! field (`x?:`) may be missing.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};

use crate::money::{Currency, Money, MoneyDelta, Qty, QtyDelta};
use crate::run::{InputError, InputField, InputKind, InputValue, InputValues, Value, check_field};

/// Largest integer a JSON number carries exactly (2^53 − 1).
pub const MAX_JSON_INT: i64 = (1 << 53) - 1;

/// Why a body is not a valid input.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    /// Not JSON, or not an object.
    #[error("the body is not a JSON object")]
    Malformed,
    /// A key appears twice in an object.
    #[error("key `{key}` appears twice")]
    Duplicate {
        /// The key.
        key: String,
    },
    /// A field the Operation does not declare.
    #[error("unknown field `{field}`")]
    Unknown {
        /// The field.
        field: String,
    },
    /// A field breaks its declaration (missing, null, of the wrong form,
    /// out of range, above its maximum).
    #[error(transparent)]
    Field(#[from] InputError),
}

/// A JSON value read without merging repeated keys.
#[derive(Debug)]
enum Strict {
    Null,
    Bool(bool),
    Int(i128),
    /// A number with a fraction or an exponent.
    Float,
    Text(String),
    Array(Vec<Strict>),
    Object(BTreeMap<String, Strict>),
    /// An object with a repeated key (refused when found).
    Repeated(String),
}

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Strict;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_unit<E>(self) -> Result<Strict, E> {
        Ok(Strict::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<Strict, E> {
        Ok(Strict::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Strict, E> {
        Ok(Strict::Int(i128::from(v)))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Strict, E> {
        Ok(Strict::Int(i128::from(v)))
    }
    fn visit_f64<E>(self, _: f64) -> Result<Strict, E> {
        Ok(Strict::Float)
    }
    fn visit_str<E>(self, v: &str) -> Result<Strict, E> {
        Ok(Strict::Text(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Strict, E> {
        Ok(Strict::Text(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element::<Strict>()? {
            items.push(item);
        }
        Ok(Strict::Array(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
        let mut out = BTreeMap::new();
        let mut repeated = None;
        while let Some((key, value)) = map.next_entry::<String, Strict>()? {
            if let Strict::Repeated(inner) = &value {
                repeated.get_or_insert_with(|| inner.clone());
            }
            if out.contains_key(&key) {
                repeated.get_or_insert_with(|| key.clone());
            }
            out.insert(key, value);
        }
        if let Some(key) = repeated {
            return Ok(Strict::Repeated(key));
        }
        Ok(Strict::Object(out))
    }
}

/// Reads `bytes` as one JSON object, strictly (a repeated key anywhere is
/// refused), for other strict readers (e.g. the parts of a token).
pub fn parse_object(bytes: &[u8]) -> Result<serde_json::Map<String, serde_json::Value>, WireError> {
    let parsed: Strict = serde_json::from_slice(bytes).map_err(|_| WireError::Malformed)?;
    match to_json(parsed)? {
        serde_json::Value::Object(map) => Ok(map),
        _ => Err(WireError::Malformed),
    }
}

fn to_json(value: Strict) -> Result<serde_json::Value, WireError> {
    Ok(match value {
        Strict::Null => serde_json::Value::Null,
        Strict::Bool(b) => serde_json::Value::Bool(b),
        Strict::Int(n) => match i64::try_from(n) {
            Ok(n) => serde_json::Value::from(n),
            Err(_) => serde_json::Value::from(u64::try_from(n).map_err(|_| WireError::Malformed)?),
        },
        Strict::Float => return Err(WireError::Malformed),
        Strict::Text(text) => serde_json::Value::String(text),
        Strict::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(to_json).collect::<Result<_, _>>()?)
        }
        Strict::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(k, v)| Ok((k, to_json(v)?)))
                .collect::<Result<_, WireError>>()?,
        ),
        Strict::Repeated(key) => return Err(WireError::Duplicate { key }),
    })
}

/// Reads `body` as the input of an Operation with `fields`, strictly, and
/// checks every field against its declaration.
pub fn decode_input(body: &[u8], fields: &[InputField]) -> Result<InputValues, WireError> {
    let parsed: Strict = serde_json::from_slice(body).map_err(|_| WireError::Malformed)?;
    let mut object = match parsed {
        Strict::Object(object) => object,
        Strict::Repeated(key) => return Err(WireError::Duplicate { key }),
        _ => return Err(WireError::Malformed),
    };
    let mut values = InputValues::new();
    for field in fields {
        let value = match object.remove(field.name) {
            None if field.optional => InputValue::Absent,
            None => return Err(InputError::Shape { field: field.name }.into()),
            Some(raw) => decode_field(field, raw)?,
        };
        check_field(field, &value)?;
        values.insert(field.name, value);
    }
    if let Some(field) = object.into_keys().next() {
        return Err(WireError::Unknown { field });
    }
    Ok(values)
}

fn decode_field(field: &InputField, raw: Strict) -> Result<InputValue, WireError> {
    let shape = || WireError::Field(InputError::Shape { field: field.name });
    match (field.kind, raw) {
        (_, Strict::Repeated(key)) => Err(WireError::Duplicate { key }),
        (InputKind::Id, Strict::Text(text)) => {
            Ok(InputValue::Id(parse_uuid(&text).ok_or_else(shape)?))
        }
        (InputKind::Ids { .. }, Strict::Array(items)) => {
            let ids = items
                .into_iter()
                .map(|item| match item {
                    Strict::Text(text) => parse_uuid(&text),
                    _ => None,
                })
                .collect::<Option<Vec<u128>>>()
                .ok_or_else(shape)?;
            // Each id once.
            let unique: std::collections::BTreeSet<&u128> = ids.iter().collect();
            if unique.len() != ids.len() {
                return Err(shape());
            }
            Ok(InputValue::Ids(ids))
        }
        // NUL is no text (the database refuses it too).
        (InputKind::Text { .. }, Strict::Text(text)) if !text.contains('\0') => {
            Ok(InputValue::Value(Value::Text(text)))
        }
        (InputKind::Bool, Strict::Bool(b)) => Ok(InputValue::Value(Value::Bool(b))),
        (InputKind::Int, Strict::Int(n))
            if n.unsigned_abs() <= MAX_JSON_INT.unsigned_abs() as u128 =>
        {
            let n = i64::try_from(n).map_err(|_| shape())?;
            Ok(InputValue::Value(Value::Int(n)))
        }
        (InputKind::Qty, Strict::Text(text)) => Ok(InputValue::Value(Value::Qty(Qty(canonical(
            &text,
        )
        .ok_or_else(shape)?)))),
        (InputKind::QtyDelta, Strict::Text(text)) => {
            let n = canonical(&text)
                .and_then(|n| i64::try_from(n).ok())
                .ok_or_else(shape)?;
            Ok(InputValue::QtyDelta(QtyDelta::new(n).map_err(|_| shape())?))
        }
        (InputKind::Money(_), Strict::Object(object)) => {
            let (minor, currency) = money_parts(object).ok_or_else(shape)?;
            Ok(InputValue::Value(Value::Money(Money { minor, currency })))
        }
        (InputKind::MoneyDelta(_), Strict::Object(object)) => {
            let (minor, currency) = money_parts(object).ok_or_else(shape)?;
            let minor = i64::try_from(minor).map_err(|_| shape())?;
            Ok(InputValue::MoneyDelta(
                MoneyDelta::new(minor, currency).map_err(|_| shape())?,
            ))
        }
        _ => Err(shape()),
    }
}

/// `{"minor": "<canonical>", "currency": "<ISO 4217>"}`, nothing else.
fn money_parts(mut object: BTreeMap<String, Strict>) -> Option<(i128, Currency)> {
    let minor = match object.remove("minor")? {
        Strict::Text(text) => canonical(&text)?,
        _ => return None,
    };
    let currency = match object.remove("currency")? {
        Strict::Text(code) => Currency::from_code(&code)?,
        _ => return None,
    };
    object.is_empty().then_some((minor, currency))
}

/// A canonical decimal: an optional `-`, then `0` or digits not starting
/// with `0` (and never `-0`).
pub fn canonical(text: &str) -> Option<i128> {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let well_formed = !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'))
        && !(text.starts_with('-') && digits == "0");
    if !well_formed {
        return None;
    }
    text.parse().ok()
}

/// A UUID in its text form (`8-4-4-4-12` hex digits).
pub fn parse_uuid(text: &str) -> Option<u128> {
    let groups: Vec<&str> = text.split('-').collect();
    let lengths: Vec<usize> = groups.iter().map(|g| g.len()).collect();
    if lengths != [8, 4, 4, 4, 12] {
        return None;
    }
    let hex: String = groups.concat();
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u128::from_str_radix(&hex, 16).ok()
}

/// The text form of a UUID.
pub fn uuid_text(id: u128) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        id >> 96,
        (id >> 80) & 0xffff,
        (id >> 64) & 0xffff,
        (id >> 48) & 0xffff,
        id & 0xffff_ffff_ffff
    )
}

/// The canonical JSON of an input (plan 0.4, C2a, the `input` a
/// confirmation keeps and hashes): an object with **every** declared field,
/// in the form [`decode_input`] reads, an optional field left out as
/// `null`. `Id` is a lowercase hyphenated UUID; `[Id]` keeps the input's
/// order; `Int` is a JSON integer; `Money` and `Money+` are `{"currency",
/// "minor"}` with `minor` in decimal text; `Qty` and `Qty+` are decimal
/// text.
///
/// `decode_input` of it, with the `null`s left out (the wire never carries
/// a `null`), gives `values` back.
///
/// # Errors
/// [`InputError`] when `values` does not fit `fields`: a field missing, of
/// another kind or above its maximum, a value [`decode_input`] would refuse
/// (an `Int` beyond [`MAX_JSON_INT`], a text with NUL, an id twice in a
/// list), or a value for a field `fields` does not declare.
pub fn encode_input(
    values: &InputValues,
    fields: &[InputField],
) -> Result<serde_json::Value, InputError> {
    if let Some(name) = values
        .keys()
        .find(|name| !fields.iter().any(|field| field.name == **name))
    {
        return Err(InputError::Shape { field: name });
    }
    let mut out = serde_json::Map::new();
    for field in fields {
        let shape = InputError::Shape { field: field.name };
        let value = match values.get(field.name) {
            Some(value) => value,
            None if field.optional => &InputValue::Absent,
            None => return Err(shape),
        };
        check_field(field, value)?;
        let json = match value {
            InputValue::Absent => serde_json::Value::Null,
            InputValue::Id(id) => serde_json::Value::String(uuid_text(*id)),
            InputValue::Ids(ids) => {
                let unique: std::collections::BTreeSet<&u128> = ids.iter().collect();
                if unique.len() != ids.len() {
                    return Err(shape);
                }
                ids.iter()
                    .map(|id| serde_json::Value::String(uuid_text(*id)))
                    .collect()
            }
            InputValue::Value(Value::Text(text)) if text.contains('\0') => return Err(shape),
            InputValue::Value(Value::Text(text)) => serde_json::Value::String(text.clone()),
            InputValue::Value(Value::Bool(b)) => serde_json::Value::Bool(*b),
            InputValue::Value(Value::Int(n)) if n.unsigned_abs() <= MAX_JSON_INT.unsigned_abs() => {
                serde_json::Value::from(*n)
            }
            InputValue::Value(Value::Int(_)) => return Err(shape),
            InputValue::Value(Value::Money(money)) => {
                let (minor, currency) = money.to_storage();
                serde_json::json!({ "currency": currency, "minor": minor })
            }
            InputValue::Value(Value::Qty(qty)) => serde_json::Value::String(qty.0.to_string()),
            InputValue::MoneyDelta(delta) => serde_json::json!({
                "currency": delta.currency().code(),
                "minor": delta.minor().to_string(),
            }),
            InputValue::QtyDelta(delta) => serde_json::Value::String(delta.get().to_string()),
        };
        out.insert(field.name.to_owned(), json);
    }
    Ok(serde_json::Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIELDS: [InputField; 6] = [
        InputField {
            name: "src",
            kind: InputKind::Id,
            optional: false,
            personal: false,
        },
        InputField {
            name: "amount",
            kind: InputKind::MoneyDelta(Some("BRL")),
            optional: false,
            personal: false,
        },
        InputField {
            name: "note",
            kind: InputKind::Text { max: 5 },
            optional: true,
            personal: false,
        },
        InputField {
            name: "count",
            kind: InputKind::Int,
            optional: true,
            personal: false,
        },
        InputField {
            name: "qty",
            kind: InputKind::Qty,
            optional: true,
            personal: false,
        },
        InputField {
            name: "ids",
            kind: InputKind::Ids { max: 2 },
            optional: true,
            personal: false,
        },
    ];

    const SRC: &str = "0193a5b2-0000-7000-8000-000000000001";

    fn body(extra: &str) -> String {
        format!(r#"{{"src": "{SRC}", "amount": {{"minor": "250", "currency": "BRL"}}{extra}}}"#)
    }

    #[test]
    fn a_valid_body_decodes() {
        let values = decode_input(body(r#", "count": 7, "qty": "-3""#).as_bytes(), &FIELDS);
        let values = values.map_err(|e| e.to_string());
        assert!(values.is_ok(), "{values:?}");
    }

    #[test]
    fn strict_rules_refuse() {
        let refused = [
            // A repeated key, at the top or inside an object.
            format!(
                r#"{{"src": "{SRC}", "src": "{SRC}", "amount": {{"minor": "1", "currency": "BRL"}}}}"#
            ),
            body(r#", "amount": {"minor": "1", "minor": "2", "currency": "BRL"}"#),
            // An unknown field.
            body(r#", "other": 1"#),
            // null, even for an optional field.
            body(r#", "note": null"#),
            // Integers beyond 2^53 - 1, or not integers.
            body(r#", "count": 9007199254740992"#),
            body(r#", "count": 1.0"#),
            body(r#", "count": 1e2"#),
            // Non canonical decimals.
            body(r#", "qty": "+3""#),
            body(r#", "qty": "03""#),
            body(r#", "qty": " 3""#),
            body(r#", "qty": "-0""#),
            body(r#", "qty": "1e3""#),
            // Money of another currency, or with more keys, or not positive.
            format!(r#"{{"src": "{SRC}", "amount": {{"minor": "1", "currency": "USD"}}}}"#),
            format!(r#"{{"src": "{SRC}", "amount": {{"minor": "1", "currency": "BRL", "x": 1}}}}"#),
            format!(r#"{{"src": "{SRC}", "amount": {{"minor": "0", "currency": "BRL"}}}}"#),
            // NUL in text; an id twice.
            body(r#", "note": "a\u0000b""#),
            body(&format!(r#", "ids": ["{SRC}", "{SRC}"]"#)),
            // Above the maximum.
            body(r#", "note": "abcdef""#),
            body(&format!(r#", "ids": ["{SRC}", "{SRC}", "{SRC}"]"#)),
            // Not a UUID.
            r#"{"src": "1", "amount": {"minor": "1", "currency": "BRL"}}"#.to_string(),
            // A required field missing.
            r#"{"amount": {"minor": "1", "currency": "BRL"}}"#.to_string(),
            // Not an object.
            "[]".to_string(),
        ];
        for text in refused {
            assert!(
                decode_input(text.as_bytes(), &FIELDS).is_err(),
                "accepted: {text}"
            );
        }
    }

    #[test]
    fn the_reason_is_named() {
        let repeated = format!(
            r#"{{"src": "{SRC}", "src": "{SRC}", "amount": {{"minor": "1", "currency": "BRL"}}}}"#
        );
        assert_eq!(
            decode_input(repeated.as_bytes(), &FIELDS),
            Err(WireError::Duplicate { key: "src".into() })
        );
        let inner = body(r#", "x": {"a": 1, "a": 2}"#);
        assert_eq!(
            decode_input(inner.as_bytes(), &FIELDS),
            Err(WireError::Duplicate { key: "a".into() })
        );
        assert_eq!(
            decode_input(body(r#", "other": 1"#).as_bytes(), &FIELDS),
            Err(WireError::Unknown {
                field: "other".into()
            })
        );
    }

    #[test]
    fn uuids_round_trip() {
        assert_eq!(parse_uuid(SRC).map(uuid_text).as_deref(), Some(SRC));
    }
}

/// An Object's attributes as a response body (`{"id", "attrs"}`), in the
/// same JSON as the input: `Int` a JSON integer, `Money` `{minor,
/// currency}` with `minor` in decimal text, `Qty` decimal text, `Text` and
/// `Bool` native. Only the declared attributes (in whatever key order
/// `serde_json` keeps; JSON object order carries no meaning). An `Int`
/// beyond [`MAX_JSON_INT`] is an error, never a rounded number.
///
/// Next to `attrs`, `provenance` (design §4): for each
/// attribute shown whose last write was not `direct`, or whose authors are
/// not exactly who wrote it (a copy, a value derived from what others
/// wrote, a value from before provenance existed), its origin and the
/// count of its authors (`"2"`, `"many"`), never who they are. Left out
/// when no attribute needs it.
// Refs: plan 0.3 D11.
pub fn encode_object(
    object: &crate::run::Loaded,
    declared: &[crate::decl::AttrMeta],
) -> Result<serde_json::Value, EncodeError> {
    use crate::run::Value;
    let mut out = serde_json::Map::new();
    let mut provenance = serde_json::Map::new();
    for attr in declared {
        let Some(value) = object.attrs.get(attr.name) else {
            continue;
        };
        let json = match value {
            Value::Text(text) => serde_json::Value::String(text.clone()),
            Value::Bool(b) => serde_json::Value::Bool(*b),
            Value::Int(n) if n.unsigned_abs() <= MAX_JSON_INT.unsigned_abs() => {
                serde_json::Value::from(*n)
            }
            Value::Int(_) => return Err(EncodeError::IntTooLarge { attr: attr.name }),
            Value::Money(money) => {
                let (minor, currency) = money.to_storage();
                serde_json::json!({ "minor": minor, "currency": currency })
            }
            Value::Qty(qty) => serde_json::Value::String(qty.0.to_string()),
        };
        out.insert(attr.name.to_owned(), json);
        let written = object.provenance_of(attr.name);
        if written.shown() {
            provenance.insert(attr.name.to_owned(), written.public_json());
        }
    }
    let mut body = serde_json::json!({ "id": uuid_text(object.id), "attrs": out });
    if let (false, Some(map)) = (provenance.is_empty(), body.as_object_mut()) {
        map.insert(
            "provenance".to_owned(),
            serde_json::Value::Object(provenance),
        );
    }
    Ok(body)
}

/// Why an Object cannot be written as JSON.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EncodeError {
    /// An `Int` beyond [`MAX_JSON_INT`] (it would lose precision).
    #[error("attribute `{attr}` is beyond the JSON integer ceiling")]
    IntTooLarge {
        /// The attribute.
        attr: &'static str,
    },
}
