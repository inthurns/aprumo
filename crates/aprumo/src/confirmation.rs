//! Human confirmation of an agent's Operation (plan 0.4, C2a): its id, the
//! hashes that pin what was asked and what was shown, and the characters
//! a view marks. Pure: no database here (the executor keeps the rows).
//!
//! Every hash is SHA-256 over two length-prefixed parts, each length an
//! 8-byte big-endian count of bytes: a domain (one per hash, below) and the
//! canonical JSON of the content (a subset of RFC 8785, JCS):
//!
//! - `null`, `true`, `false`;
//! - integers with |n| ≤ [`MAX_JCS_INT`], in decimal; any other number
//!   (a fraction, an exponent, beyond the range) is refused: what is large
//!   goes as a string;
//! - strings with `"` and `\` escaped, U+0008, U+0009, U+000A, U+000C and
//!   U+000D as `\b \t \n \f \r`, the rest below U+0020 as `\u00xx` in
//!   lowercase, everything else literal UTF-8;
//! - arrays in order; object keys sorted by their UTF-16 code units; no
//!   whitespace.
//!
//! | Hash | Domain | Content |
//! |---|---|---|
//! | [`decl_hash`] | [`DECL_HASH_DOMAIN`] | the declaration of an Operation |
//! | [`op_hash`] | [`OP_HASH_DOMAIN`] | `{"decl", "input", "op", "self"}` |
//! | [`display_hash`] | [`DISPLAY_HASH_DOMAIN`] | a view, without `display_hash` and `shown_at` |

use std::collections::BTreeSet;
use std::fmt;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::wire::{MAX_JSON_INT, uuid_text};

/// Domain of [`decl_hash`].
pub const DECL_HASH_DOMAIN: &str = "aprumo/confirmation/decl/v1";

/// Domain of [`op_hash`].
pub const OP_HASH_DOMAIN: &str = "aprumo/confirmation/v1";

/// Domain of [`display_hash`].
pub const DISPLAY_HASH_DOMAIN: &str = "aprumo/confirmation/display/v1";

/// Largest integer (in absolute value) a hashed JSON may hold: the same
/// ceiling as the wire ([`MAX_JSON_INT`], 2^53 − 1).
pub const MAX_JCS_INT: i64 = MAX_JSON_INT;

/// The characters a confirmation view marks wherever text is shown (the
/// input, each attribute of an Object shown, each value an effect sets):
/// the union of the Unicode 15.0 properties `Bidi_Control` and
/// `Default_Ignorable_Code_Point`, as fixed inclusive ranges in ascending
/// order. They can hide or reorder what a person reads. The zero-width
/// joiner (U+200D) and the variation selectors (U+FE00–U+FE0F) are marked
/// too: a composed emoji shows marked, and the person judges.
pub const SUSPICIOUS_CHARS: [(char, char); 17] = [
    ('\u{00AD}', '\u{00AD}'),
    ('\u{034F}', '\u{034F}'),
    ('\u{061C}', '\u{061C}'),
    ('\u{115F}', '\u{1160}'),
    ('\u{17B4}', '\u{17B5}'),
    ('\u{180B}', '\u{180F}'),
    ('\u{200B}', '\u{200F}'),
    ('\u{202A}', '\u{202E}'),
    ('\u{2060}', '\u{206F}'),
    ('\u{3164}', '\u{3164}'),
    ('\u{FE00}', '\u{FE0F}'),
    ('\u{FEFF}', '\u{FEFF}'),
    ('\u{FFA0}', '\u{FFA0}'),
    ('\u{FFF0}', '\u{FFF8}'),
    ('\u{1BCA0}', '\u{1BCA3}'),
    ('\u{1D173}', '\u{1D17A}'),
    ('\u{E0000}', '\u{E0FFF}'),
];

/// Whether `c` is in [`SUSPICIOUS_CHARS`].
pub fn is_suspicious(c: char) -> bool {
    SUSPICIOUS_CHARS
        .iter()
        .any(|&(first, last)| (first..=last).contains(&c))
}

/// The characters of [`SUSPICIOUS_CHARS`] in `text`, each once, in
/// ascending code point order.
pub fn suspicious_chars(text: &str) -> BTreeSet<char> {
    text.chars().filter(|&c| is_suspicious(c)).collect()
}

/// A confirmation's id (a UUIDv7, made by the server).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConfirmationId(u128);

impl ConfirmationId {
    /// The id with this raw value.
    pub const fn from_raw(raw: u128) -> Self {
        Self(raw)
    }

    /// The raw value.
    pub const fn raw(self) -> u128 {
        self.0
    }
}

/// SHA-256 of what a confirmation showed one person ([`display_hash`]).
/// Its `Debug` writes the hex: it is no secret.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct DisplayHash([u8; 32]);

impl DisplayHash {
    /// The hash with these bytes.
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The bytes.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Reads 64 lowercase hex digits; anything else is `None`.
    pub fn from_hex(hex: &str) -> Option<Self> {
        let digits = hex.as_bytes();
        if digits.len() != 64 {
            return None;
        }
        let mut bytes = [0u8; 32];
        let (pairs, _) = digits.as_chunks::<2>();
        for (byte, pair) in bytes.iter_mut().zip(pairs) {
            *byte = (lower_hex_digit(pair[0])? << 4) | lower_hex_digit(pair[1])?;
        }
        Some(Self(bytes))
    }

    /// 64 lowercase hex digits.
    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }
}

impl fmt::Debug for DisplayHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DisplayHash({})", self.to_hex())
    }
}

fn lower_hex_digit(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Why a value cannot be hashed.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HashError {
    /// A number with a fraction or an exponent, or beyond [`MAX_JCS_INT`].
    #[error("a number that is not an integer within 2^53 - 1")]
    Number,
    /// A view that is not a JSON object.
    #[error("a confirmation view is a JSON object")]
    NotJsonObject,
}

/// SHA-256 of the declaration of an Operation (what it asks of whom calls
/// it, the Links and attribute marks it reaches), under
/// [`DECL_HASH_DOMAIN`]. A confirmation keeps it, so that a later
/// declaration can be told apart from the one the person saw; what follows
/// from a difference is not decided here.
///
/// # Errors
/// [`HashError::Number`] for a number the canonical form refuses.
pub fn decl_hash(declaration: &Value) -> Result<[u8; 32], HashError> {
    framed(DECL_HASH_DOMAIN, declaration)
}

/// SHA-256 of what a confirmation asks, under [`OP_HASH_DOMAIN`]:
/// `{"decl": <hex decl_hash>, "input": <canonical input>, "op": <name>,
/// "self": <uuid> | null}`.
///
/// # Errors
/// [`HashError::Number`] for a number the canonical form refuses.
pub fn op_hash(
    op: &str,
    self_ref: Option<u128>,
    input: &Value,
    decl_hash: &[u8; 32],
) -> Result<[u8; 32], HashError> {
    let content = serde_json::json!({
        "decl": hex(decl_hash),
        "input": input,
        "op": op,
        "self": self_ref.map(uuid_text),
    });
    framed(OP_HASH_DOMAIN, &content)
}

/// SHA-256 of a confirmation view as shown, under
/// [`DISPLAY_HASH_DOMAIN`]: the view's JSON without its own top-level
/// `display_hash` and `shown_at`.
///
/// # Errors
/// [`HashError::NotJsonObject`] when `view` is not an object;
/// [`HashError::Number`] for a number the canonical form refuses.
pub fn display_hash(view: &Value) -> Result<DisplayHash, HashError> {
    let Value::Object(map) = view else {
        return Err(HashError::NotJsonObject);
    };
    let mut shown = map.clone();
    shown.remove("display_hash");
    shown.remove("shown_at");
    framed(DISPLAY_HASH_DOMAIN, &Value::Object(shown)).map(DisplayHash)
}

fn framed(domain: &str, content: &Value) -> Result<[u8; 32], HashError> {
    let canonical = jcs(content).map_err(|JcsError::Number| HashError::Number)?;
    let mut hasher = Sha256::new();
    part(&mut hasher, domain.as_bytes());
    part(&mut hasher, &canonical);
    Ok(hasher.finalize().into())
}

fn part(hasher: &mut Sha256, bytes: &[u8]) {
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    hasher.update(len.to_be_bytes());
    hasher.update(bytes);
}

/// Why a value has no canonical form here.
#[derive(Debug, PartialEq, Eq)]
enum JcsError {
    /// Not an integer within [`MAX_JCS_INT`].
    Number,
}

/// The canonical JSON of `value` (the subset of RFC 8785 in the module
/// doc).
fn jcs(value: &Value) -> Result<Vec<u8>, JcsError> {
    let mut out = Vec::new();
    write_jcs(value, &mut out)?;
    Ok(out)
}

fn write_jcs(value: &Value, out: &mut Vec<u8>) -> Result<(), JcsError> {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(true) => out.extend_from_slice(b"true"),
        Value::Bool(false) => out.extend_from_slice(b"false"),
        Value::Number(number) => {
            let n = number.as_i64().ok_or(JcsError::Number)?;
            if n.unsigned_abs() > MAX_JCS_INT.unsigned_abs() {
                return Err(JcsError::Number);
            }
            out.extend_from_slice(n.to_string().as_bytes());
        }
        Value::String(text) => write_string(text, out),
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_jcs(item, out)?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push(b'{');
            for (i, key) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_string(key, out);
                out.push(b':');
                if let Some(item) = map.get(key) {
                    write_jcs(item, out)?;
                }
            }
            out.push(b'}');
        }
    }
    Ok(())
}

fn write_string(text: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    for c in text.chars() {
        match c {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\u{8}' => out.extend_from_slice(b"\\b"),
            '\t' => out.extend_from_slice(b"\\t"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\u{c}' => out.extend_from_slice(b"\\f"),
            '\r' => out.extend_from_slice(b"\\r"),
            c if u32::from(c) < 0x20 => {
                out.extend_from_slice(format!("\\u{:04x}", u32::from(c)).as_bytes());
            }
            c => {
                let mut buffer = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
            }
        }
    }
    out.push(b'"');
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn text(value: &Value) -> Result<String, String> {
        let bytes = jcs(value).map_err(|e| format!("{e:?}"))?;
        String::from_utf8(bytes).map_err(|e| e.to_string())
    }

    /// RFC 8785 §3.2.3: keys sort by UTF-16 code units, so the emoji
    /// (U+1F600, D83D DE00) comes before U+FB33, unlike code point order.
    #[test]
    fn rfc_8785_sorts_keys_by_utf16_units() -> Result<(), String> {
        let value = json!({
            "\u{20ac}": "Euro Sign",
            "\r": "Carriage Return",
            "\u{fb33}": "Hebrew Letter Dalet With Dagesh",
            "1": "One",
            "\u{1f600}": "Emoji: Grinning Face",
            "\u{80}": "Control",
            "\u{f6}": "Latin Small Letter O With Diaeresis"
        });
        assert_eq!(
            text(&value)?,
            "{\"\\r\":\"Carriage Return\",\"1\":\"One\",\"\u{80}\":\"Control\",\
             \"\u{f6}\":\"Latin Small Letter O With Diaeresis\",\"\u{20ac}\":\"Euro Sign\",\
             \"\u{1f600}\":\"Emoji: Grinning Face\",\"\u{fb33}\":\"Hebrew Letter Dalet With Dagesh\"}"
        );
        Ok(())
    }

    /// RFC 8785 §3.2.2.2: the string escapes.
    #[test]
    fn rfc_8785_escapes_strings() -> Result<(), String> {
        let value = json!("\u{20ac}$\u{f}\nA'B\"\\\\\"/");
        assert_eq!(text(&value)?, "\"\u{20ac}$\\u000f\\nA'B\\\"\\\\\\\\\\\"/\"");
        let controls = json!("\u{8}\t\n\u{b}\u{c}\r\u{1f}\u{7f}\u{2028}\u{2029}");
        assert_eq!(
            text(&controls)?,
            "\"\\b\\t\\n\\u000b\\f\\r\\u001f\u{7f}\u{2028}\u{2029}\""
        );
        Ok(())
    }

    #[test]
    fn literals_integers_arrays_and_nesting_have_no_whitespace() -> Result<(), String> {
        let value = json!({"b": [null, true, false, 0, -1, MAX_JCS_INT, -MAX_JCS_INT],
                           "a": {"z": [], "y": {}}});
        assert_eq!(
            text(&value)?,
            "{\"a\":{\"y\":{},\"z\":[]},\"b\":[null,true,false,0,-1,9007199254740991,-9007199254740991]}"
        );
        Ok(())
    }

    #[test]
    fn numbers_that_are_not_small_integers_are_refused() -> Result<(), String> {
        for raw in [
            "1.0",
            "1e3",
            "0.5",
            "9007199254740992",
            "-9007199254740992",
            "18446744073709551615",
        ] {
            let value: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
            assert_eq!(jcs(&value), Err(JcsError::Number), "{raw}");
            assert_eq!(
                jcs(&json!({ "n": [value] })),
                Err(JcsError::Number),
                "{raw}"
            );
        }
        assert_eq!(decl_hash(&json!(1.5)), Err(HashError::Number));
        Ok(())
    }

    /// Fixed vectors, computed outside Rust (Python `hashlib`) over
    /// `len(domain) ‖ domain ‖ len(jcs) ‖ jcs`, each length 8 bytes
    /// big-endian.
    #[test]
    fn hashes_match_fixed_vectors() -> Result<(), HashError> {
        let declaration = json!({"op": "doc.tag", "sensitive": false});
        let decl = decl_hash(&declaration)?;
        assert_eq!(hex(&decl), DECL_VECTOR);
        let op = op_hash("doc.tag", Some(1), &json!({"n": 1}), &decl)?;
        assert_eq!(hex(&op), OP_VECTOR);
        let unbound = op_hash("doc.tag", None, &json!({"n": 1}), &decl)?;
        assert_ne!(unbound, op);
        let view = json!({"id": "x", "display_hash": "ignored", "shown_at": "ignored"});
        assert_eq!(display_hash(&view)?.to_hex(), DISPLAY_VECTOR);
        Ok(())
    }

    const DECL_VECTOR: &str = "a9d1b46d87fb79ff41c634b1ddb3603419a5bb3f3b0a42792f1f5b3fd98355b6";
    const OP_VECTOR: &str = "0b4316296503657bda880ef6afcf3d505f9b1a347256c4d8a59d9971a953d24f";
    const DISPLAY_VECTOR: &str = "1bfaa3cea3298c6fe208fba24b68ec8c34725c6939bb0198c7bceb9ae22b8efc";

    /// The declaration of §4.2 of the C2a proposal.
    fn declaration() -> Value {
        json!({
            "agents": "confirm",
            "callers": ["Person"],
            "context": [{"name": "amount", "type": "Int"}],
            "creates": false,
            "group": "payments",
            "input": [{"kind": "Id", "max": null, "name": "approver",
                       "optional": false, "personal": false}],
            "nested": [],
            "on": "bank::Transfer",
            "op": "transfer.appoint",
            "requires": [],
            "sensitive": false,
            "triggers": [],
            "uses": [{"modes": ["reference", "link(bank::Approver)"], "name": "who",
                      "path": "input.approver"}],
            "writes_access": [],
            "links": [{"cedar_attr": "role", "constraints": [], "from": "bank::Transfer",
                       "kind": "ref", "name": "bank::Approver", "to": "Person"}],
            "types": [{"attrs": [{"access": false, "display": true, "lookup": false,
                                  "name": "memo", "personal": false, "type": "Text",
                                  "unique": false}],
                       "name": "bank::Transfer"}]
        })
    }

    /// Each field of the declaration moves its hash: a resolved Link,
    /// `requires`, `sensitive`, the marks `access`, `display` and
    /// `personal`, and every other field.
    #[test]
    fn every_field_of_the_declaration_moves_its_hash() -> Result<(), HashError> {
        type Change = (&'static str, fn(&mut Value));
        let changes: [Change; 21] = [
            ("links kind", |d| d["links"][0]["kind"] = json!("parent")),
            ("links cedar_attr", |d| {
                d["links"][0]["cedar_attr"] = json!(null)
            }),
            ("links to", |d| d["links"][0]["to"] = json!("Agent")),
            ("links constraints", |d| {
                d["links"][0]["constraints"] = json!(["unique"])
            }),
            ("requires", |d| d["requires"] = json!(["step_up"])),
            ("sensitive", |d| d["sensitive"] = json!(true)),
            ("access", |d| {
                d["types"][0]["attrs"][0]["access"] = json!(true)
            }),
            ("display", |d| {
                d["types"][0]["attrs"][0]["display"] = json!(false)
            }),
            ("personal", |d| {
                d["types"][0]["attrs"][0]["personal"] = json!(true)
            }),
            ("lookup", |d| {
                d["types"][0]["attrs"][0]["lookup"] = json!(true)
            }),
            ("unique", |d| {
                d["types"][0]["attrs"][0]["unique"] = json!(true)
            }),
            ("agents", |d| d["agents"] = json!("allow")),
            ("callers", |d| d["callers"] = json!(["Person", "Agent"])),
            ("context", |d| d["context"] = json!([])),
            ("creates", |d| d["creates"] = json!(true)),
            ("group", |d| d["group"] = json!("other")),
            ("input", |d| d["input"][0]["optional"] = json!(true)),
            ("nested", |d| d["nested"] = json!([{"op": "x"}])),
            ("uses", |d| d["uses"][0]["modes"] = json!(["reference"])),
            ("writes_access", |d| d["writes_access"] = json!(["frozen"])),
            ("triggers", |d| d["triggers"] = json!(["doc.tagged"])),
        ];
        let base = decl_hash(&declaration())?;
        let mut seen = BTreeSet::from([base]);
        for (name, change) in changes {
            let mut changed = declaration();
            change(&mut changed);
            let hash = decl_hash(&changed)?;
            assert!(seen.insert(hash), "{name} does not move the hash");
        }
        Ok(())
    }

    /// JSON text of `value` with the keys of every object in reverse
    /// order, written by hand so that no serializer sorts them first.
    fn reversed_keys(value: &Value) -> String {
        match value {
            Value::Object(map) => {
                let fields: Vec<String> = map
                    .iter()
                    .rev()
                    .map(|(key, field)| {
                        format!("{}:{}", Value::from(key.as_str()), reversed_keys(field))
                    })
                    .collect();
                format!("{{{}}}", fields.join(","))
            }
            Value::Array(items) => {
                let items: Vec<String> = items.iter().map(reversed_keys).collect();
                format!("[{}]", items.join(","))
            }
            scalar => scalar.to_string(),
        }
    }

    /// The same declaration read from text whose keys come in reverse
    /// order hashes the same. This covers the text only: the canonical
    /// form sorts keys, and C2a3 builds the declaration itself the same
    /// way every time (D-0223).
    #[test]
    fn key_order_of_the_declaration_text_carries_no_meaning() -> Result<(), HashError> {
        let base = decl_hash(&declaration())?;
        let text = reversed_keys(&declaration());
        assert!(text.starts_with("{\"types\":[{\"name\""), "{text}");
        let reordered: Value = serde_json::from_str(&text).map_err(|_| HashError::Number)?;
        assert_eq!(decl_hash(&reordered)?, base);
        Ok(())
    }

    #[test]
    fn display_hash_leaves_out_only_its_own_fields() -> Result<(), HashError> {
        let view = json!({"id": "x", "op": "doc.tag", "shown_at": "a", "display_hash": "b"});
        let base = display_hash(&view)?;
        let mut later = view.clone();
        later["shown_at"] = json!("c");
        later["display_hash"] = json!("d");
        assert_eq!(display_hash(&later)?, base);
        let mut other = view.clone();
        other["op"] = json!("doc.untag");
        assert_ne!(display_hash(&other)?, base);
        // Nested fields of the same name count.
        let mut nested = view;
        nested["objects"] = json!([{"shown_at": "e"}]);
        assert_ne!(display_hash(&nested)?, base);
        assert_eq!(display_hash(&json!([])), Err(HashError::NotJsonObject));
        Ok(())
    }

    #[test]
    fn the_three_domains_differ() -> Result<(), HashError> {
        let value = json!({});
        let decl = decl_hash(&value)?;
        let display = display_hash(&value)?;
        assert_ne!(&decl, display.as_bytes());
        let domains = BTreeSet::from([DECL_HASH_DOMAIN, OP_HASH_DOMAIN, DISPLAY_HASH_DOMAIN]);
        assert_eq!(domains.len(), 3);
        Ok(())
    }

    #[test]
    fn display_hash_reads_and_writes_lowercase_hex() {
        let hash = DisplayHash::from_bytes([0xab; 32]);
        let hex = hash.to_hex();
        assert_eq!(hex, "ab".repeat(32));
        assert_eq!(DisplayHash::from_hex(&hex), Some(hash));
        assert_eq!(format!("{hash:?}"), format!("DisplayHash({hex})"));
        for bad in [
            "AB".repeat(32),
            "ab".repeat(31),
            "ab".repeat(33),
            format!("{}g0", "ab".repeat(31)),
            format!("{}é", "a".repeat(62)),
        ] {
            assert_eq!(DisplayHash::from_hex(&bad), None, "{bad}");
        }
    }

    #[test]
    fn confirmation_ids_keep_their_raw_value() {
        let id = ConfirmationId::from_raw(0x0193_a5b2_0000_7000_8000_0000_0000_0001);
        assert_eq!(id.raw(), 0x0193_a5b2_0000_7000_8000_0000_0000_0001);
        assert!(ConfirmationId::from_raw(1) < ConfirmationId::from_raw(2));
    }

    #[test]
    fn suspicious_chars_are_ordered_disjoint_ranges() {
        for pair in SUSPICIOUS_CHARS.windows(2) {
            assert!(pair[0].0 <= pair[0].1 && pair[0].1 < pair[1].0, "{pair:?}");
        }
    }

    /// [`SUSPICIOUS_CHARS`] against an independent table (D-0221): the
    /// Unicode tables of `regex-syntax`, read through `\p{Bidi_Control}`
    /// and `\p{Default_Ignorable_Code_Point}`, code point by code point.
    /// The constant is fixed in the source; this only checks it, never
    /// feeds it.
    #[test]
    fn suspicious_chars_are_bidi_control_and_default_ignorable() -> Result<(), regex::Error> {
        let property = regex::Regex::new(r"^[\p{Bidi_Control}\p{Default_Ignorable_Code_Point}]$")?;
        let mut buffer = [0u8; 4];
        let mut differ = Vec::new();
        for c in (0..=0x10_FFFF).filter_map(char::from_u32) {
            let expected = property.is_match(c.encode_utf8(&mut buffer));
            if expected != is_suspicious(c) {
                differ.push(format!("U+{:04X}", u32::from(c)));
            }
        }
        assert!(differ.is_empty(), "differ at {differ:?}");
        Ok(())
    }

    #[test]
    fn the_view_marks_what_hides_or_reorders_text() {
        let text = "pay\u{202e}lim\u{200d}\u{fe0f} \u{1f468}\u{200d}\u{1f469} \u{e0041}\u{ad}";
        let found: Vec<char> = suspicious_chars(text).into_iter().collect();
        assert_eq!(
            found,
            ['\u{ad}', '\u{200d}', '\u{202e}', '\u{fe0f}', '\u{e0041}']
        );
        assert!(suspicious_chars("plain text, acentuação e emoji \u{1f600}").is_empty());
        for c in [
            '\u{61c}',
            '\u{200b}',
            '\u{2066}',
            '\u{2069}',
            '\u{feff}',
            '\u{e0fff}',
        ] {
            assert!(is_suspicious(c), "{c:?}");
        }
        for c in ['\u{ac}', '\u{ae}', '\u{2070}', '\u{e1000}', '\u{fff9}'] {
            assert!(!is_suspicious(c), "{c:?}");
        }
    }
}
