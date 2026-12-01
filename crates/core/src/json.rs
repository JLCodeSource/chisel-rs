//! JSON decoding helpers that match Go's `encoding/json`.

use serde::Deserialize;

/// Go's `encoding/json` decodes `null` into the zero value; serde rejects it.
pub(crate) fn null_as_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}
