//! Go (RE2) to Rust `regex` pattern translation.
//!
//! Differences handled: `\d \w \s \b` (and negations) are ASCII-only in Go but
//! Unicode in Rust; `\Q..\E` is unsupported in Rust; Go rejects repeat counts
//! above 1000. Bracket expressions are re-read item by item as Go's parser
//! reads them and re-emitted with every literal escaped: Rust's class set
//! operators (`&&`, `--`, `~~`) are plain characters in Go, and Go has its own
//! escapes (octal, `\p{^Name}`) and rejections (unknown POSIX names, `\Q`,
//! reversed ranges). The authfile cases in `fixtures/users.json` hold Go's
//! verdicts.

mod unicode_names;

const DIGIT: &str = "0-9";
const WORD: &str = "0-9A-Za-z_";
const SPACE: &str = r"\t\n\f\r ";
const MAX_REPEAT: u64 = 1000;
const MAX_CODE_POINT: u32 = 0x10FFFF;
/// Rust classes matching no character and every character.
const NOTHING: &str = r"[^\x{0}-\x{10FFFF}]";
const ANYTHING: &str = r"[\x{0}-\x{10FFFF}]";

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
    while let Some(&c) = chars.peek() {
        let mark = out.len();
        let mut repeated = false;
        match c {
            '(' => {
                chars.next();
                match group(&mut chars)? {
                    Group::Open(open) => out.push_str(&open),
                    Group::Flags(flags) => pending_flags.push_str(&flags),
                }
            }
            '\\' => translate_escape(&mut chars, &mut out)?,
            '[' => {
                chars.next();
                translate_class(&mut chars, &mut out)?;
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

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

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
/// follows the opening `[`. Every literal is escaped, so Rust's class set
/// operators (`&&`, `--`, `~~`) and nested classes never come into play.
fn translate_class(chars: &mut Chars<'_>, out: &mut String) -> Option<()> {
    out.push('[');
    if chars.next_if_eq(&'^').is_some() {
        out.push('^');
    }
    let mut first = true; // `]` is a literal as the first item
    loop {
        if *chars.peek()? == ']' && !first {
            chars.next();
            break;
        }
        first = false;
        if let Some(class) = posix_class(chars)? {
            out.push_str(&class);
            continue;
        }
        if let Some(class) = class_escape(chars)? {
            out.push_str(&class);
            continue;
        }
        let lo = class_char(chars)?;
        let mut hi = lo;
        let mut ahead = chars.clone();
        if ahead.next() == Some('-') && ahead.next().is_some_and(|c| c != ']') {
            chars.next();
            hi = class_char(chars)?;
            if hi < lo {
                return None;
            }
        }
        push_range(lo, hi, out);
    }
    out.push(']');
    Some(())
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

/// A Perl (`\d`) or Unicode (`\pN`, `\p{Greek}`) class escape at the start of
/// `chars`, translated for use inside a bracket expression.
fn class_escape(chars: &mut Chars<'_>) -> Read<String> {
    let mut ahead = chars.clone();
    if ahead.next() != Some('\\') {
        return Some(None);
    }
    let letter = ahead.next()?;
    if let Some(set) = perl_class(letter) {
        chars.nth(1);
        return Some(Some(if letter.is_ascii_uppercase() {
            format!("[^{set}]")
        } else {
            set.to_owned()
        }));
    }
    if matches!(letter, 'p' | 'P') {
        chars.nth(1);
        return unicode_class(letter == 'P', chars).map(Some);
    }
    Some(None)
}

/// The rest of a `\p`/`\P` class after its letter: a one-letter name or one
/// in braces, where Go allows a leading `^` to negate (`\p{^Greek}`).
fn unicode_class(negated: bool, chars: &mut Chars<'_>) -> Option<String> {
    let mut name = match chars.next()? {
        '{' => closed_by(chars, '}')?,
        c => c.to_string(),
    };
    let mut negated = negated;
    if let Some(rest) = name.strip_prefix('^') {
        negated = !negated;
        name = rest.to_owned();
    }
    let property = unicode_property(&name)?;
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
/// does: by its canonical form, against the special names, then the general
/// categories and scripts, then their long names. `None` if Go does not
/// know the name. Categories and scripts are qualified (`gc=`, `sc=`) so
/// Rust never reads them as some other property.
fn unicode_property(name: &str) -> Option<String> {
    use unicode_names::{CATEGORIES, CATEGORY_ALIASES, SCRIPTS};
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

/// One character in a bracket expression: a literal or an escape (Go's
/// `parseClassChar`). `None` at the end of the pattern or on an escape Go
/// rejects.
fn class_char(chars: &mut Chars<'_>) -> Option<u32> {
    match chars.next()? {
        '\\' => escaped_char(chars),
        c => Some(c.into()),
    }
}

/// The character a `\` escape stands for, as Go's `parseEscape` reads it;
/// `chars` follows the backslash.
fn escaped_char(chars: &mut Chars<'_>) -> Option<u32> {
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
        'x' => hex_char(chars),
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
fn closed_by(chars: &mut Chars<'_>, close: char) -> Option<String> {
    let mut text = String::new();
    loop {
        match chars.next()? {
            c if c == close => return Some(text),
            c => text.push(c),
        }
    }
}

/// `\xHH` or `\x{H...}` after the `x`.
fn hex_char(chars: &mut Chars<'_>) -> Option<u32> {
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
/// starts at the backslash. `None` if Go rejects it.
fn translate_escape(chars: &mut Chars<'_>, out: &mut String) -> Option<()> {
    if let Some(class) = class_escape(chars)? {
        out.push_str(&format!("[{class}]"));
        return Some(());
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
            let code = escaped_char(chars)?;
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
