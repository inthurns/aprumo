//! `aprumo::confirmation::SUSPICIOUS_CHARS` against an independent table
//! (plan 0.4, C2a1; D-0221): the Unicode tables of `regex-syntax`, read
//! through `\p{Bidi_Control}` and `\p{Default_Ignorable_Code_Point}`, code
//! point by code point. The constant is fixed in the source; this only
//! checks it, never feeds it.

use aprumo::confirmation::is_suspicious;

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
