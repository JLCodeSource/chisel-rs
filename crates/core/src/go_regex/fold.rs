//! Go's case folding under `(?i)`: a character matches every character in
//! its `unicode.SimpleFold` orbit, and a class gains the orbits of its
//! members (regexp/syntax's `appendFoldedRange`). The orbits come from
//! `unicode_tables.rs`, so folding follows the Go toolchain upstream/chisel
//! pins rather than the regex crate's Unicode version.

use super::unicode_tables::CASE_ORBITS;
use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};

/// The orbit of `c`: the code points that fold to one another with it, or
/// `None` if `c` folds only to itself.
pub(super) fn orbit(c: u32) -> Option<ClassUnicode> {
    CASE_ORBITS
        .iter()
        .find(|orbit| orbit.contains(&c))
        .map(|orbit| members(orbit))
}

/// Add to `class` every code point that folds to one of its members.
pub(super) fn close(class: &mut ClassUnicode) {
    let folded: Vec<ClassUnicodeRange> = CASE_ORBITS
        .iter()
        .filter(|orbit| orbit.iter().any(|&c| contains(class, c)))
        .flat_map(|orbit| members(orbit).ranges().to_vec())
        .collect();
    class.union(&ClassUnicode::new(folded));
}

/// An orbit's code points as a class.
fn members(orbit: &[u32]) -> ClassUnicode {
    ClassUnicode::new(
        orbit
            .iter()
            .filter_map(|&c| char::from_u32(c))
            .map(|c| ClassUnicodeRange::new(c, c)),
    )
}

/// Whether `class` holds the code point `c`.
fn contains(class: &ClassUnicode, c: u32) -> bool {
    class
        .ranges()
        .binary_search_by(|range| {
            if u32::from(range.end()) < c {
                std::cmp::Ordering::Less
            } else if u32::from(range.start()) > c {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}
