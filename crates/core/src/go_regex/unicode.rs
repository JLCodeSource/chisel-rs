//! Go's `\p{Name}` classes: how Go's regexp resolves a property name
//! (`unicodeTable` in regexp/syntax), over the name lists in
//! `unicode_names.rs`. Everything here follows the Go toolchain
//! upstream/chisel pins.

use super::{ANYTHING, Chars, NOTHING, closed_by};

/// The rest of a `\p`/`\P` class after its letter: a one-letter name or one
/// in braces, where Go allows a leading `^` to negate (`\p{^Greek}`).
pub(super) fn class(negated: bool, chars: &mut Chars<'_>) -> Option<String> {
    let mut name = match chars.next()? {
        '{' => closed_by(chars, '}')?,
        c => c.to_string(),
    };
    let mut negated = negated;
    if let Some(rest) = name.strip_prefix('^') {
        negated = !negated;
        name = rest.to_owned();
    }
    let property = property(&name)?;
    if property == "gc=Cs" {
        // Surrogates: a class Go accepts, which never matches valid text.
        return Some(if negated { ANYTHING } else { NOTHING }.to_owned());
    }
    Some(format!(
        "\\{}{{{property}}}",
        if negated { 'P' } else { 'p' }
    ))
}

/// The Rust property for a Go `\p` name, resolved as Go's `unicodeTable`
/// does: by its canonical form, against the special names, the general
/// categories and the scripts, then the canonical forms of the category long
/// names and of the script names. `None` if Go does not know the name. Categories and scripts are qualified (`gc=`, `sc=`) so
/// Rust never reads them as some other property.
fn property(name: &str) -> Option<String> {
    use super::unicode_names::{CATEGORIES, CATEGORY_ALIASES, SCRIPTS};
    let name = canonical_name(name);
    let property = match name.as_str() {
        "Any" | "Assigned" => name,
        "Ascii" => "ASCII".to_owned(),
        "Lc" => "gc=LC".to_owned(),
        c if CATEGORIES.contains(&c) => format!("gc={c}"),
        c if SCRIPTS.contains(&c) => format!("sc={c}"),
        c => {
            if let Some((_, category)) = CATEGORY_ALIASES
                .iter()
                .find(|(alias, _)| canonical_name(alias) == c)
            {
                format!("gc={category}")
            } else {
                format!("sc={}", SCRIPTS.iter().find(|s| canonical_name(s) == c)?)
            }
        }
    };
    Some(property)
}

/// Go's `canonicalName`: `_`, `-` and spaces dropped, the first letter
/// upper-cased and the rest lower-cased (ASCII only).
fn canonical_name(name: &str) -> String {
    let mut canonical = String::with_capacity(name.len());
    for c in name.chars().filter(|c| !matches!(c, '_' | '-' | ' ')) {
        if canonical.is_empty() {
            canonical.push(c.to_ascii_uppercase());
        } else {
            canonical.push(c.to_ascii_lowercase());
        }
    }
    canonical
}
