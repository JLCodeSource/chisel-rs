//! Go (RE2) to Rust `regex` pattern translation.
//!
//! The pattern is re-read the way Go's regexp/syntax parser reads it and
//! written back in Rust syntax, so that Rust accepts exactly the patterns Go
//! accepts and they match the same text. Differences handled: `\d \w \s \b`
//! (and negations) are ASCII-only in Go but Unicode in Rust; `\Q..\E` is
//! unsupported in Rust; Go rejects repeat counts above 1000 and stacked
//! repeats (`a**`). Bracket expressions are re-read item by item and written
//! with every literal escaped: Rust's class set operators (`&&`, `--`, `~~`)
//! are plain characters in Go, and Go has its own escapes (octal,
//! `\p{^Name}`) and rejections (unknown POSIX names, `\Q`, reversed ranges).
//! Groups take only Go's flags (`i`, `m`, `s`, `U`) and Go's group names;
//! `\p` names resolve as Go resolves them and match Go's code points (see
//! `unicode`), so a class containing one is written out as explicit ranges;
//! surrogate code points, which Go accepts and never matches, become classes
//! matching nothing. The authfile cases in `fixtures/users.json` hold Go's verdicts.

mod unicode;
mod unicode_names;
#[rustfmt::skip]
mod unicode_tables;

use regex_syntax::hir::{Class, ClassUnicode, HirKind};

const DIGIT: &str = "0-9";
const WORD: &str = "0-9A-Za-z_";
const SPACE: &str = r"\t\n\f\r ";
const MAX_REPEAT: u64 = 1000;
const MAX_CODE_POINT: u32 = 0x10FFFF;
/// A Rust class matching no character.
const NOTHING: &str = r"[^\x{0}-\x{10FFFF}]";

/// Ranges of an ASCII Perl class, by its lowercase letter.
fn perl_class(letter: char) -> Option<&'static str> {
    match letter.to_ascii_lowercase() {
        'd' => Some(DIGIT),
        'w' => Some(WORD),
        's' => Some(SPACE),
        _ => None,
    }
}

/// Rewrite a Go pattern into an equivalent Rust pattern, or `None` if Go
/// would reject it.
pub fn translate(pattern: &str) -> Option<String> {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    // Go refuses a repeat operator straight after another one (`a**`).
    let mut after_repeat = false;
    // A flag-only group (`(?i)`) pushes nothing in Go, so a repeat straight
    // after it applies to the atom before it: its flags are held back until
    // something else is written, and go after such a repeat.
    let mut pending_flags = String::new();
    // Whether `(?i)` is on, and its state outside each open group.
    let mut fold = false;
    let mut outer_folds = Vec::new();
    while let Some(&c) = chars.peek() {
        let mark = out.len();
        let mut repeated = false;
        match c {
            '(' => {
                chars.next();
                match group(&mut chars)? {
                    Group::Open(open) => {
                        outer_folds.push(fold);
                        fold = folds(&open, fold);
                        out.push_str(&open);
                    }
                    Group::Flags(flags) => {
                        fold = folds(&flags, fold);
                        pending_flags.push_str(&flags);
                    }
                }
            }
            ')' => {
                chars.next();
                fold = outer_folds.pop().unwrap_or(fold);
                out.push(c);
            }
            '\\' => translate_escape(&mut chars, fold, &mut out)?,
            '[' => {
                chars.next();
                translate_class(&mut chars, fold, &mut out)?;
            }
            '{' => {
                chars.next();
                match repeat(&mut chars)? {
                    Some(counts) => {
                        out.push_str(&counts);
                        repeated = true;
                    }
                    None => out.push_str(r"\{"),
                }
            }
            '*' | '+' | '?' => {
                chars.next();
                out.push(c);
                repeated = true;
            }
            _ => {
                chars.next();
                out.push(c);
            }
        }
        if repeated {
            if after_repeat {
                return None;
            }
            // A `?` after a repeat makes it lazy; it is not a second repeat.
            if chars.next_if_eq(&'?').is_some() {
                out.push('?');
            }
            out.push_str(&pending_flags);
            pending_flags.clear();
        } else if out.len() > mark {
            out.insert_str(mark, &pending_flags);
            pending_flags.clear();
        }
        after_repeat = repeated;
    }
    out.push_str(&pending_flags);
    Some(out)
}

/// Whether `(?i)` is on after a group opening or flag group as `group`
/// writes it (`(?i-m:`, `(?-i)`), given whether it was on before.
fn folds(group: &str, fold: bool) -> bool {
    let flags = group.trim_start_matches("(?");
    let (on, off) = flags.split_once('-').unwrap_or((flags, ""));
    if off.contains('i') {
        false
    } else {
        fold || on.contains('i')
    }
}

/// What a `(` starts, as Go's `parsePerlFlags` reads it.
enum Group {
    /// A group to write as is: a capture or a `(?flags:` group.
    Open(String),
    /// A flag-only group such as `(?i)` (empty if it changes nothing).
    Flags(String),
}

/// Read a group opening; `chars` follows the `(`. Go has only the flags
/// `i`, `m`, `s` and `U`, and names groups with ASCII letters, digits and
/// `_`. A named group becomes a plain capture: names never affect a match,
/// and Go allows a leading digit and a repeated name, which Rust does not.
fn group(chars: &mut Chars<'_>) -> Option<Group> {
    if chars.next_if_eq(&'?').is_none() {
        return Some(Group::Open("(".to_owned()));
    }
    if chars.next_if_eq(&'<').is_some() || starts_with(chars, "P<") && chars.nth(1).is_some() {
        let name = closed_by(chars, '>')?;
        let valid = !name.is_empty() && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric());
        return valid.then(|| Group::Open("(".to_owned()));
    }
    let (mut on, mut off) = (String::new(), String::new());
    let (mut negated, mut saw_flag) = (false, false);
    loop {
        match chars.next()? {
            flag @ ('i' | 'm' | 's' | 'U') => {
                let set = if negated { &mut off } else { &mut on };
                if !set.contains(flag) {
                    set.push(flag);
                }
                saw_flag = true;
            }
            '-' if !negated => (negated, saw_flag) = (true, false),
            end @ (':' | ')') => {
                if negated && !saw_flag {
                    return None;
                }
                // Turning a flag off wins: `(?i-i)` leaves it off.
                on.retain(|flag| !off.contains(flag));
                let flags = if off.is_empty() {
                    on
                } else {
                    format!("{on}-{off}")
                };
                return Some(match (end, flags.is_empty()) {
                    (':', _) => Group::Open(format!("(?{flags}:")),
                    (_, true) => Group::Flags(String::new()),
                    (_, false) => Group::Flags(format!("(?{flags})")),
                });
            }
            _ => return None,
        }
    }
}

/// Whether `chars` starts with `prefix` (nothing consumed).
fn starts_with(chars: &Chars<'_>, prefix: &str) -> bool {
    let mut ahead = chars.clone();
    prefix.chars().all(|c| ahead.next() == Some(c))
}

pub(super) type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

/// What a reader found at the current position, for constructs that may or
/// may not start there: `Some(Some(t))` it read one (and consumed it),
/// `Some(None)` there is none here (nothing consumed), `None` Go rejects the
/// pattern.
type Read<T> = Option<Option<T>>;

/// Go's POSIX class names (`[:name:]`, optionally `[:^name:]`); Rust's ASCII
/// classes have the same names and members.
const POSIX_CLASSES: [&str; 14] = [
    "alnum", "alpha", "ascii", "blank", "cntrl", "digit", "graph", "lower", "print", "punct",
    "space", "upper", "word", "xdigit",
];

/// Translate a bracket expression the way Go's `parseClass` reads it; `chars`
/// follows the opening `[` and `fold` says whether `(?i)` is on. Every
/// literal is escaped, so Rust's class set operators (`&&`, `--`, `~~`) and
/// nested classes never come into play.
fn translate_class(chars: &mut Chars<'_>, fold: bool, out: &mut String) -> Option<()> {
    let negated = chars.next_if_eq(&'^').is_some();
    // The items Rust can read as Go does, and the code points of the `\p`
    // classes, which it cannot.
    let mut items = String::new();
    let mut unicode: Option<ClassUnicode> = None;
    let mut first = true; // `]` is a literal as the first item
    loop {
        if *chars.peek()? == ']' && !first {
            chars.next();
            break;
        }
        first = false;
        if let Some(class) = posix_class(chars)? {
            items.push_str(&class);
            continue;
        }
        match class_escape(chars, fold)? {
            Some(ClassEscape::Perl(class)) => {
                items.push_str(&class);
                continue;
            }
            Some(ClassEscape::Unicode(class)) => {
                unicode
                    .get_or_insert_with(ClassUnicode::empty)
                    .union(&class);
                continue;
            }
            None => {}
        }
        let lo = class_code_point(chars)?;
        let mut hi = lo;
        let mut ahead = chars.clone();
        if ahead.next() == Some('-') && ahead.next().is_some_and(|c| c != ']') {
            chars.next();
            hi = class_code_point(chars)?;
            if hi < lo {
                return None;
            }
        }
        push_range(lo, hi, &mut items);
    }
    match unicode {
        None => out.push_str(&format!("[{}{items}]", if negated { "^" } else { "" })),
        Some(mut class) => {
            // Go case-folds the other items under `(?i)` but not the `\p`
            // classes, which come folded as Go folds them: Rust folds the
            // items, and the whole class is written out unfolded.
            if !items.is_empty() {
                class.union(&rust_class(&items, fold)?);
            }
            if negated {
                class.negate();
            }
            push_code_points(&class, fold, out);
        }
    }
    Some(())
}

/// The code points Rust gives the bracket expression `[items]`, with case
/// folding if `fold`.
fn rust_class(items: &str, fold: bool) -> Option<ClassUnicode> {
    let hir = regex_syntax::ParserBuilder::new()
        .case_insensitive(fold)
        .build()
        .parse(&format!("[{items}]"))
        .ok()?;
    match hir.kind() {
        HirKind::Class(Class::Unicode(class)) => Some(class.clone()),
        HirKind::Class(Class::Bytes(class)) if class.ranges().is_empty() => {
            Some(ClassUnicode::empty())
        }
        // A one-character class is a literal.
        HirKind::Literal(literal) => {
            let c = std::str::from_utf8(&literal.0).ok()?.chars().next()?;
            Some(ClassUnicode::new([
                regex_syntax::hir::ClassUnicodeRange::new(c, c),
            ]))
        }
        _ => None,
    }
}

/// Write `class` as an explicit Rust class, kept from case folding if `fold`
/// (`(?i)` is on), since its code points are already the ones Go matches.
fn push_code_points(class: &ClassUnicode, fold: bool, out: &mut String) {
    if class.ranges().is_empty() {
        out.push_str(NOTHING);
        return;
    }
    if fold {
        out.push_str("(?-i:");
    }
    out.push('[');
    for range in class.ranges() {
        push_range(range.start().into(), range.end().into(), out);
    }
    out.push(']');
    if fold {
        out.push(')');
    }
}

/// A POSIX class such as `[:alpha:]` at the start of `chars`, found as Go's
/// `parseNamedClass` does: the name runs to the next `:]`, even past a `]`.
/// Go rejects an unknown name.
fn posix_class(chars: &mut Chars<'_>) -> Read<String> {
    let mut ahead = chars.clone();
    if ahead.next() != Some('[') || ahead.next() != Some(':') {
        return Some(None);
    }
    let rest: String = ahead.collect();
    let Some(end) = rest.find(":]") else {
        return Some(None);
    };
    let name = &rest[..end];
    if !POSIX_CLASSES.contains(&name.strip_prefix('^').unwrap_or(name)) {
        return None;
    }
    let class = format!("[:{name}:]");
    chars.nth(class.chars().count() - 1);
    Some(Some(class))
}

/// A class escape, as `class_escape` reads it.
enum ClassEscape {
    /// A Perl class (`\d`), translated for use inside a bracket expression.
    Perl(String),
    /// A Unicode class (`\pN`, `\p{Greek}`): its code points in Go.
    Unicode(ClassUnicode),
}

/// A Perl or Unicode class escape at the start of `chars`; `fold` says
/// whether `(?i)` is on.
fn class_escape(chars: &mut Chars<'_>, fold: bool) -> Read<ClassEscape> {
    let mut ahead = chars.clone();
    if ahead.next() != Some('\\') {
        return Some(None);
    }
    let letter = ahead.next()?;
    if let Some(set) = perl_class(letter) {
        chars.nth(1);
        return Some(Some(ClassEscape::Perl(if letter.is_ascii_uppercase() {
            format!("[^{set}]")
        } else {
            set.to_owned()
        })));
    }
    if matches!(letter, 'p' | 'P') {
        chars.nth(1);
        return unicode::class(letter == 'P', fold, chars)
            .map(|class| Some(ClassEscape::Unicode(class)));
    }
    Some(None)
}

/// One character in a bracket expression: a literal or an escape (Go's
/// `parseClassChar`). `None` at the end of the pattern or on an escape Go
/// rejects.
fn class_code_point(chars: &mut Chars<'_>) -> Option<u32> {
    match chars.next()? {
        '\\' => escaped_code_point(chars),
        c => Some(c.into()),
    }
}

/// The character a `\` escape stands for, as Go's `parseEscape` reads it;
/// `chars` follows the backslash.
fn escaped_code_point(chars: &mut Chars<'_>) -> Option<u32> {
    let c = chars.next()?;
    match c {
        // A lone \1-\7 would be a backreference, which Go rejects.
        '1'..='7' if !chars.peek().is_some_and(|d| d.is_digit(8)) => None,
        '0'..='7' => {
            let mut code = c.to_digit(8)?;
            for _ in 1..3 {
                let Some(d) = chars.next_if(|d| d.is_digit(8)) else {
                    break;
                };
                code = code * 8 + d.to_digit(8)?;
            }
            Some(code)
        }
        'x' => hex_code_point(chars),
        'a' => Some(0x07),
        'f' => Some(0x0c),
        'n' => Some(0x0a),
        'r' => Some(0x0d),
        't' => Some(0x09),
        'v' => Some(0x0b),
        c if c.is_ascii() && !c.is_ascii_alphanumeric() => Some(c.into()),
        _ => None,
    }
}

/// The text up to `close`, consumed with it; `None` if there is no `close`.
pub(super) fn closed_by(chars: &mut Chars<'_>, close: char) -> Option<String> {
    let mut text = String::new();
    loop {
        match chars.next()? {
            c if c == close => return Some(text),
            c => text.push(c),
        }
    }
}

/// `\xHH` or `\x{H...}` after the `x`.
fn hex_code_point(chars: &mut Chars<'_>) -> Option<u32> {
    if chars.next_if_eq(&'{').is_some() {
        let digits = closed_by(chars, '}')?;
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let code = u32::from_str_radix(&digits, 16).ok()?;
        return (code <= MAX_CODE_POINT).then_some(code);
    }
    let hi = chars.next()?.to_digit(16)?;
    let lo = chars.next()?.to_digit(16)?;
    Some(hi * 16 + lo)
}

/// Append `c` to a Rust class so that it stands only for itself.
fn push_literal(c: char, out: &mut String) {
    out.push_str(&regex::escape(c.encode_utf8(&mut [0; 4])));
}

/// Append the code points `lo..=hi` to a Rust class (or, when `lo == hi`,
/// as a single atom). Go accepts surrogate code points, which no valid text
/// contains, so it never matches them; Rust has no `char` for them. They
/// are left out, and a range of nothing but surrogates becomes a class that
/// matches nothing.
fn push_range(lo: u32, hi: u32, out: &mut String) {
    let mut wrote = false;
    for (lo, hi) in [(lo, hi.min(0xD7FF)), (lo.max(0xE000), hi)] {
        if let (Some(lo), Some(hi)) = (char::from_u32(lo), char::from_u32(hi))
            && lo <= hi
        {
            push_literal(lo, out);
            if hi != lo {
                out.push('-');
                push_literal(hi, out);
            }
            wrote = true;
        }
    }
    if !wrote {
        out.push_str(NOTHING);
    }
}

/// Translate an escape outside brackets, as Go's parser reads it; `chars`
/// starts at the backslash and `fold` says whether `(?i)` is on. `None` if Go
/// rejects it.
fn translate_escape(chars: &mut Chars<'_>, fold: bool, out: &mut String) -> Option<()> {
    match class_escape(chars, fold)? {
        Some(ClassEscape::Perl(class)) => {
            out.push_str(&format!("[{class}]"));
            return Some(());
        }
        Some(ClassEscape::Unicode(class)) => {
            push_code_points(&class, fold, out);
            return Some(());
        }
        None => {}
    }
    chars.next(); // the backslash
    match *chars.peek()? {
        letter @ ('A' | 'z') => {
            chars.next();
            out.push_str(&format!("\\{letter}"));
        }
        letter @ ('b' | 'B') => {
            chars.next();
            out.push_str(&format!("(?-u:\\{letter})"));
        }
        'Q' => {
            chars.next();
            out.push_str(&regex::escape(&quoted_literal(chars)));
        }
        _ => {
            let code = escaped_code_point(chars)?;
            push_range(code, code, out);
        }
    }
    Some(())
}

/// Consume text up to `\E` (or the end) after a `\Q`.
fn quoted_literal(chars: &mut Chars<'_>) -> String {
    let mut literal = String::new();
    while let Some(l) = chars.next() {
        if l == '\\' && chars.next_if_eq(&'E').is_some() {
            break;
        }
        literal.push(l);
    }
    literal
}

/// `chars` follows a `{` outside brackets. Go's `parseRepeat` reads `{n}`,
/// `{n,}` or `{n,m}` (digits only, no leading zero) as a repeat, consumed and
/// returned in canonical form; anything else is none, leaving `{` a literal.
/// Go rejects counts out of range.
fn repeat(chars: &mut Chars<'_>) -> Read<String> {
    let mut ahead = chars.clone();
    let Some(min) = repeat_count(&mut ahead) else {
        return Some(None);
    };
    let max = match ahead.next() {
        Some('}') => Some(min),
        Some(',') if ahead.next_if_eq(&'}').is_some() => None,
        Some(',') => match (repeat_count(&mut ahead), ahead.next()) {
            (Some(max), Some('}')) => Some(max),
            _ => return Some(None),
        },
        _ => return Some(None),
    };
    if min > MAX_REPEAT || max.is_some_and(|max| max > MAX_REPEAT || max < min) {
        return None;
    }
    *chars = ahead;
    Some(Some(match max {
        Some(max) if max == min => format!("{{{min}}}"),
        Some(max) => format!("{{{min},{max}}}"),
        None => format!("{{{min},}}"),
    }))
}

/// A repeat count as Go's `parseInt` reads it: decimal digits without a
/// leading zero (a count too large to hold is `u64::MAX`, out of range).
fn repeat_count(chars: &mut Chars<'_>) -> Option<u64> {
    let mut digits = String::new();
    while let Some(d) = chars.next_if(char::is_ascii_digit) {
        digits.push(d);
    }
    if digits.is_empty() || (digits.len() > 1 && digits.starts_with('0')) {
        return None;
    }
    Some(digits.parse().unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    // Go RE2 semantics that differ from the Rust regex crate's defaults
    // (expected values verified with Go's regexp package).
    use super::translate;

    fn matches(pattern: &str, addr: &str) -> bool {
        let translated = translate(pattern).expect("Go accepts the pattern");
        regex::Regex::new(&translated).unwrap().is_match(addr)
    }

    #[test]
    fn perl_classes_are_ascii_only() {
        assert!(!matches(r"\d", "\u{663}"));
        assert!(matches(r"\D", "\u{663}"));
        assert!(!matches(r"\w", "é"));
        assert!(matches(r"\W", "é"));
        assert!(!matches(r"[\d]", "\u{663}"));
        assert!(!matches(r"\s", "\u{b}")); // \v is not whitespace in RE2
        assert!(matches(r"\s", "\t"));
        assert!(matches(r"^\w+:\d+$", "host_1:80"));
    }

    #[test]
    fn word_boundary_is_ascii() {
        assert!(matches(r"\bfoo", "éfoo"));
    }

    #[test]
    fn quote_meta_sequences() {
        assert!(matches(r"\Qa.b\E", "a.b"));
        assert!(!matches(r"\Qa.b\E", "axb"));
    }

    #[test]
    fn repeat_count_over_1000_is_rejected() {
        assert_eq!(translate("a{1001}"), None);
        assert!(matches("^a{1000}$", &"a".repeat(1000)));
    }
}
