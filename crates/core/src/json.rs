//! JSON helpers that match Go's `encoding/json`, decoding and encoding.

use serde::Deserialize;

/// Go's `encoding/json` decodes `null` into the zero value; serde rejects it.
pub(crate) fn null_as_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// `value` as compact JSON escaped like Go's `json.Marshal` (see [`GoEscapes`]).
pub(crate) fn to_go_json<T: serde::Serialize>(value: &T) -> String {
    let mut out = Vec::new();
    value
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut out, GoEscapes,
        ))
        .expect("serialises");
    String::from_utf8(out).expect("JSON is UTF-8")
}

/// serde_json's compact output plus the escapes Go's `json.Marshal` adds: `<`, `>` and `&`
/// (HTML-safe) and U+2028 / U+2029 (JavaScript-safe), as `\u` escapes. Quotes, backslashes and
/// control characters are already escaped as Go does, and DEL is left raw by both.
struct GoEscapes;

impl serde_json::ser::Formatter for GoEscapes {
    fn write_string_fragment<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> std::io::Result<()> {
        let mut rest = 0;
        for (i, c) in fragment.char_indices() {
            if matches!(c, '<' | '>' | '&' | '\u{2028}' | '\u{2029}') {
                writer.write_all(&fragment.as_bytes()[rest..i])?;
                write!(writer, "\\u{:04x}", u32::from(c))?;
                rest = i + c.len_utf8();
            }
        }
        writer.write_all(&fragment.as_bytes()[rest..])
    }
}
