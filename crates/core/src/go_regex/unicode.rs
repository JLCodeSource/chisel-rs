//! Go's `\p{Name}` classes: how Go's regexp resolves a property name
//! (`unicodeTable` in regexp/syntax), over the name lists in
//! `unicode_names.rs`, and the code points it gives the class, from Go's own
//! tables in `unicode_tables.rs` rather than the regex crate's. Everything
//! here follows the Go toolchain upstream/chisel pins.

use super::unicode_tables::{CATEGORIES, SCRIPTS, Table};
use super::{Chars, closed_by};
use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};

/// Every code point (Go's `anyTable`).
const ANY: Table = &[(0, 0x10FFFF, 1)];
/// Go's `asciiTable` and `asciiFoldTable` (regexp/syntax): `\p{ASCII}` and
/// what `(?i)` adds to it.
const ASCII: Table = &[(0, 0x7F, 1)];
const ASCII_FOLD: Table = &[(0x17F, 0x17F, 1), (0x212A, 0x212A, 1)];

/// The code points of a `\p`/`\P` class, given the rest after its letter: a
/// one-letter name or one in braces, where Go allows a leading `^` to negate
/// (`\p{^Greek}`). Under `(?i)` (`fold`) Go adds the table's own fold table
/// (`unicode.FoldCategory`, `unicode.FoldScript`), not the case closure the
/// regex crate would take, so the class must be written with case folding off.
pub(super) fn class(negated: bool, fold: bool, chars: &mut Chars<'_>) -> Option<ClassUnicode> {
    let mut name = match chars.next()? {
        '{' => closed_by(chars, '}')?,
        c => c.to_string(),
    };
    let mut negated = negated;
    if let Some(rest) = name.strip_prefix('^') {
        negated = !negated;
        name = rest.to_owned();
    }
    let (table, fold_table, inverted) = tables(&name)?;
    let mut class = code_points(table);
    if fold {
        class.union(&code_points(fold_table));
    }
    if negated != inverted {
        class.negate();
    }
    Some(class)
}

/// Go's `unicodeTable`: the table for a `\p` name, its fold table, and
/// whether the class is the table's complement (only `Assigned`, Go's
/// inverted `Cn`). The name is resolved by its canonical form, against the
/// special names, the general categories and the scripts, then the canonical
/// forms of the category long names and of the script names. `None` if Go
/// does not know the name.
fn tables(name: &str) -> Option<(Table, Table, bool)> {
    use super::unicode_names::{
        CATEGORIES as CATEGORY_NAMES, CATEGORY_ALIASES, SCRIPTS as SCRIPT_NAMES,
    };
    let name = canonical_name(name);
    let (table, fold) = match name.as_str() {
        "Any" => (ANY, ANY),
        "Assigned" => {
            let cn = lookup(&CATEGORIES, "Cn")?;
            return Some((cn.0, cn.0, true));
        }
        "Ascii" => (ASCII, ASCII_FOLD),
        "Lc" => lookup(&CATEGORIES, "LC")?,
        c if CATEGORY_NAMES.contains(&c) => lookup(&CATEGORIES, c)?,
        c if SCRIPT_NAMES.contains(&c) => lookup(&SCRIPTS, c)?,
        c => {
            if let Some((_, category)) = CATEGORY_ALIASES
                .iter()
                .find(|(alias, _)| canonical_name(alias) == c)
            {
                lookup(&CATEGORIES, category)?
            } else {
                let script = SCRIPT_NAMES.iter().find(|s| canonical_name(s) == c)?;
                lookup(&SCRIPTS, script)?
            }
        }
    };
    Some((table, fold, false))
}

/// The table and fold table named `name` in `tables`.
fn lookup(tables: &[(&str, Table, Table)], name: &str) -> Option<(Table, Table)> {
    tables
        .iter()
        .find(|(n, ..)| *n == name)
        .map(|&(_, table, fold)| (table, fold))
}

/// The code points of a Go range table. Surrogates, which no valid text
/// contains, are left out (a `char` cannot hold one).
fn code_points(table: Table) -> ClassUnicode {
    let mut ranges = Vec::new();
    for &(lo, hi, stride) in table {
        if stride == 1 {
            push_chars(lo, hi, &mut ranges);
        } else {
            for c in (lo..=hi).step_by(stride as usize) {
                push_chars(c, c, &mut ranges);
            }
        }
    }
    ClassUnicode::new(ranges)
}

/// Push the `char`s in the code points `lo..=hi`, if any. A `char` range
/// never holds surrogates, so one spanning them stays in one piece (split in
/// two, its halves would not merge back) and an end in them moves out.
fn push_chars(lo: u32, hi: u32, ranges: &mut Vec<ClassUnicodeRange>) {
    let surrogates = 0xD800..=0xDFFF;
    let lo = if surrogates.contains(&lo) { 0xE000 } else { lo };
    let hi = if surrogates.contains(&hi) { 0xD7FF } else { hi };
    if let (Some(lo), Some(hi)) = (char::from_u32(lo), char::from_u32(hi))
        && lo <= hi
    {
        ranges.push(ClassUnicodeRange::new(lo, hi));
    }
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
