//! `wire::encode_input` and `wire::decode_input` agree (plan 0.4, C2a1):
//! the canonical input a confirmation keeps reads back as the input it
//! came from.

use aprumo::money::{Currency, Money, MoneyDelta, Qty, QtyDelta};
use aprumo::run::{InputError, InputField, InputKind, InputValue, InputValues, Value};
use aprumo::wire::{MAX_JSON_INT, decode_input, encode_input};
use proptest::prelude::*;

/// Cases of the property.
const CASES: u32 = 2_000;

const FIELDS: [InputField; 11] = [
    field("id", InputKind::Id, false),
    field("ids", InputKind::Ids { max: 3 }, false),
    field("text", InputKind::Text { max: 8 }, false),
    field("flag", InputKind::Bool, false),
    field("n", InputKind::Int, false),
    field("brl", InputKind::Money(Some("BRL")), false),
    field("any", InputKind::Money(None), false),
    field("credit", InputKind::MoneyDelta(None), false),
    field("qty", InputKind::Qty, false),
    field("step", InputKind::QtyDelta, false),
    field("note", InputKind::Text { max: 8 }, true),
];

const fn field(name: &'static str, kind: InputKind, optional: bool) -> InputField {
    InputField {
        name,
        kind,
        optional,
        personal: false,
    }
}

const CODES: [&str; 4] = ["BRL", "USD", "JPY", "KWD"];

fn currency(index: usize) -> Result<Currency, TestCaseError> {
    let code = CODES
        .get(index)
        .ok_or_else(|| TestCaseError::fail("code"))?;
    Currency::from_code(code).ok_or_else(|| TestCaseError::fail("currency"))
}

/// Decodes the canonical form with its `null`s left out: the wire never
/// carries one (an optional field absent is a missing key).
fn decode(encoded: &serde_json::Value) -> Result<InputValues, TestCaseError> {
    let mut object = encoded
        .as_object()
        .cloned()
        .ok_or_else(|| TestCaseError::fail("not an object"))?;
    object.retain(|_, value| !value.is_null());
    let body = serde_json::to_vec(&object).map_err(|e| TestCaseError::fail(e.to_string()))?;
    decode_input(&body, &FIELDS).map_err(|e| TestCaseError::fail(e.to_string()))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    #[test]
    fn decode_of_encode_is_the_input(
        id in any::<u128>(),
        ids in prop::collection::btree_set(any::<u128>(), 0..=3),
        text in "[^\u{0}]{0,8}",
        flag in any::<bool>(),
        n in -MAX_JSON_INT..=MAX_JSON_INT,
        brl in any::<i128>(),
        any_minor in any::<i128>(),
        any_code in 0..CODES.len(),
        credit in 1..=i64::MAX,
        credit_code in 0..CODES.len(),
        qty in any::<i128>(),
        step in 1..=i64::MAX,
        note in prop::option::of("[^\u{0}]{0,8}"),
    ) {
        let mut values = InputValues::new();
        values.insert("id", InputValue::Id(id));
        values.insert("ids", InputValue::Ids(ids.into_iter().rev().collect()));
        values.insert("text", InputValue::Value(Value::Text(text)));
        values.insert("flag", InputValue::Value(Value::Bool(flag)));
        values.insert("n", InputValue::Value(Value::Int(n)));
        values.insert("brl", InputValue::Value(Value::Money(Money { minor: brl, currency: currency(0)? })));
        values.insert("any", InputValue::Value(Value::Money(Money { minor: any_minor, currency: currency(any_code)? })));
        let credit = MoneyDelta::new(credit, currency(credit_code)?)
            .map_err(|e| TestCaseError::fail(e.to_string()))?;
        values.insert("credit", InputValue::MoneyDelta(credit));
        values.insert("qty", InputValue::Value(Value::Qty(Qty(qty))));
        let step = QtyDelta::new(step).map_err(|e| TestCaseError::fail(e.to_string()))?;
        values.insert("step", InputValue::QtyDelta(step));
        values.insert("note", note.map_or(InputValue::Absent, |t| InputValue::Value(Value::Text(t))));
        let encoded = encode_input(&values, &FIELDS).map_err(|e| TestCaseError::fail(e.to_string()))?;
        // Every declared field is there, an absent one as null.
        let object = encoded.as_object().ok_or_else(|| TestCaseError::fail("not an object"))?;
        prop_assert_eq!(object.len(), FIELDS.len());
        prop_assert_eq!(decode(&encoded)?, values);
    }
}

#[test]
fn encode_writes_the_forms_of_the_wire() -> Result<(), Box<dyn std::error::Error>> {
    let brl = Currency::from_code("BRL").ok_or("BRL")?;
    let mut values = InputValues::new();
    values.insert("id", InputValue::Id(1));
    values.insert("ids", InputValue::Ids(vec![3, 2]));
    values.insert("text", InputValue::Value(Value::Text("a\"b".into())));
    values.insert("flag", InputValue::Value(Value::Bool(true)));
    values.insert("n", InputValue::Value(Value::Int(-7)));
    values.insert(
        "brl",
        InputValue::Value(Value::Money(Money {
            minor: 12_345_678_901_234_567_890,
            currency: brl,
        })),
    );
    values.insert(
        "any",
        InputValue::Value(Value::Money(Money {
            minor: -5,
            currency: brl,
        })),
    );
    values.insert("credit", InputValue::MoneyDelta(MoneyDelta::new(250, brl)?));
    values.insert("qty", InputValue::Value(Value::Qty(Qty(-3))));
    values.insert("step", InputValue::QtyDelta(QtyDelta::new(4)?));
    values.insert("note", InputValue::Absent);
    let encoded = encode_input(&values, &FIELDS)?;
    assert_eq!(
        encoded,
        serde_json::json!({
            "id": "00000000-0000-0000-0000-000000000001",
            "ids": ["00000000-0000-0000-0000-000000000003", "00000000-0000-0000-0000-000000000002"],
            "text": "a\"b",
            "flag": true,
            "n": -7,
            "brl": {"currency": "BRL", "minor": "12345678901234567890"},
            "any": {"currency": "BRL", "minor": "-5"},
            "credit": {"currency": "BRL", "minor": "250"},
            "qty": "-3",
            "step": "4",
            "note": null,
        })
    );
    Ok(())
}

/// What `decode_input` would refuse, `encode_input` refuses too: the
/// canonical input never holds a value the wire cannot carry back.
#[test]
fn encode_refuses_what_decode_would() -> Result<(), Box<dyn std::error::Error>> {
    let brl = Currency::from_code("BRL").ok_or("BRL")?;
    let usd = Currency::from_code("USD").ok_or("USD")?;
    let mut base = InputValues::new();
    base.insert("id", InputValue::Id(1));
    base.insert("ids", InputValue::Ids(vec![]));
    base.insert("text", InputValue::Value(Value::Text(String::new())));
    base.insert("flag", InputValue::Value(Value::Bool(false)));
    base.insert("n", InputValue::Value(Value::Int(0)));
    base.insert(
        "brl",
        InputValue::Value(Value::Money(Money {
            minor: 0,
            currency: brl,
        })),
    );
    base.insert(
        "any",
        InputValue::Value(Value::Money(Money {
            minor: 0,
            currency: usd,
        })),
    );
    base.insert("credit", InputValue::MoneyDelta(MoneyDelta::new(1, usd)?));
    base.insert("qty", InputValue::Value(Value::Qty(Qty(0))));
    base.insert("step", InputValue::QtyDelta(QtyDelta::new(1)?));
    assert!(encode_input(&base, &FIELDS).is_ok(), "the control");
    let cases: [(&'static str, Option<InputValue>, InputError); 9] = [
        ("id", None, InputError::Shape { field: "id" }),
        (
            "id",
            Some(InputValue::Value(Value::Bool(true))),
            InputError::Shape { field: "id" },
        ),
        (
            "n",
            Some(InputValue::Value(Value::Int(MAX_JSON_INT + 1))),
            InputError::Shape { field: "n" },
        ),
        (
            "n",
            Some(InputValue::Value(Value::Int(-MAX_JSON_INT - 1))),
            InputError::Shape { field: "n" },
        ),
        (
            "text",
            Some(InputValue::Value(Value::Text("a\0".into()))),
            InputError::Shape { field: "text" },
        ),
        (
            "text",
            Some(InputValue::Value(Value::Text("123456789".into()))),
            InputError::TooLong { field: "text" },
        ),
        (
            "ids",
            Some(InputValue::Ids(vec![1, 1])),
            InputError::Shape { field: "ids" },
        ),
        (
            "ids",
            Some(InputValue::Ids(vec![1, 2, 3, 4])),
            InputError::TooLong { field: "ids" },
        ),
        (
            "brl",
            Some(InputValue::Value(Value::Money(Money {
                minor: 0,
                currency: usd,
            }))),
            InputError::Currency { field: "brl" },
        ),
    ];
    for (name, value, expected) in cases {
        let mut values = base.clone();
        match value {
            Some(value) => values.insert(name, value),
            None => values.remove(name),
        };
        assert_eq!(encode_input(&values, &FIELDS), Err(expected), "{name}");
    }
    let mut extra = base.clone();
    extra.insert("undeclared", InputValue::Id(1));
    assert_eq!(
        encode_input(&extra, &FIELDS),
        Err(InputError::Shape {
            field: "undeclared"
        })
    );
    Ok(())
}
