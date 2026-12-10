//! Canonical JSON (decision 0015, question 7): the bytes a bundle signature covers. Object keys
//! sorted by their UTF-8 bytes, no whitespace, UTF-8, integers only. Strings escape `"`, `\` and
//! the controls below U+0020 (`\b \t \n \f \r`, else `\u00xx`); everything else is raw.

use serde_json::Value;

/// Parse one JSON document, refusing what has no canonical form: a duplicate key (two readers
/// could see two different documents under one signature), a number that is not an integer
/// of -2^63 to 2^64-1, and trailing data.
pub fn parse(_input: &[u8]) -> Result<Value, String> {
    Err("not implemented".into())
}

/// The canonical bytes of `value`; refuses a number that is not an integer.
pub fn encode(_value: &Value) -> Result<Vec<u8>, String> {
    Err("not implemented".into())
}
