//! Canonical JSON (decision 0015, question 7): the bytes a bundle signature covers. Object keys
//! sorted by their UTF-8 bytes, no whitespace, UTF-8, integers only. Strings escape `"`, `\` and
//! the controls below U+0020 (`\b \t \n \f \r`, else `\u00xx`); everything else is raw.

use serde::de::{DeserializeSeed, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};

const NOT_AN_INTEGER: &str = "a number that is not an integer";

/// Parse one JSON document, refusing what has no canonical form: a duplicate key (two readers
/// could see two different documents under one signature), a number that is not an integer
/// of -2^63 to 2^64-1, and trailing data.
pub fn parse(input: &[u8]) -> Result<Value, String> {
    let mut de = serde_json::Deserializer::from_slice(input);
    let value = Strict.deserialize(&mut de).map_err(|e| e.to_string())?;
    de.end().map_err(|e| e.to_string())?;
    Ok(value)
}

/// [`Value`]'s own deserialization keeps the last of a duplicate key and takes floats.
struct Strict;

impl<'de> DeserializeSeed<'de> for Strict {
    type Value = Value;

    fn deserialize<D: serde::Deserializer<'de>>(self, de: D) -> Result<Value, D::Error> {
        de.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strict {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Value, E> {
        Err(E::custom(NOT_AN_INTEGER))
    }

    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element_seed(Strict)? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let value = map.next_value_seed(Strict)?;
            if out.insert(key.clone(), value).is_some() {
                return Err(A::Error::custom(format_args!("duplicate key {key:?}")));
            }
        }
        Ok(Value::Object(out))
    }
}

/// `sha256:<hex>` of canonical bytes: how a bundle and a node's pushable config are named.
pub fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut hash = String::from("sha256:");
    for byte in Sha256::digest(bytes) {
        write!(hash, "{byte:02x}").expect("writing to a String");
    }
    hash
}

/// The canonical bytes of `value`; refuses a number that is not an integer.
pub fn encode(value: &Value) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    write(value, &mut out)?;
    Ok(out)
}

fn write(value: &Value, out: &mut Vec<u8>) -> Result<(), String> {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Value::Number(n) => write_integer(n, out)?,
        Value::String(s) => write_string(s, out),
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write(item, out)?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            // Sorted here: `Map`'s own order depends on serde_json's features.
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_unstable_by_key(|(k, _)| k.as_str());
            out.push(b'{');
            for (i, (key, item)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_string(key, out);
                out.push(b':');
                write(item, out)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

fn write_integer(n: &Number, out: &mut Vec<u8>) -> Result<(), String> {
    if !(n.is_u64() || n.is_i64()) {
        return Err(NOT_AN_INTEGER.into());
    }
    out.extend_from_slice(n.to_string().as_bytes());
    Ok(())
}

/// serde_json's string escaping is exactly the canonical one.
fn write_string(s: &str, out: &mut Vec<u8>) {
    serde_json::to_writer(out, s).expect("a string serialises into memory");
}
