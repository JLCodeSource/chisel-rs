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

const DIGIT: &str = "0-9";
const WORD: &str = "0-9A-Za-z_";
const SPACE: &str = r"\t\n\f\r ";
const MAX_REPEAT: u64 = 1000;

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
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                None => out.push('\\'),
                Some('Q') => out.push_str(&regex::escape(&quoted_literal(&mut chars))),
                Some(esc) => translate_escape(esc, &mut out),
            },
            '[' => translate_class(&mut chars, &mut out)?,
            '{' => {
                if repeat_too_large(chars.clone()) {
                    return None;
                }
                out.push('{');
            }
            _ => out.push(c),
        }
    }
    Some(out)
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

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
        push_literal(lo, out);
        if hi != lo {
            out.push('-');
            push_literal(hi, out);
        }
    }
    out.push(']');
    Some(())
}

/// A POSIX class such as `[:alpha:]` at the start of `chars`, found as Go's
/// `parseNamedClass` does: the name runs to the next `:]`, even past a `]`.
/// `Some(None)` if there is none here; `None` (Go rejects) if the name is
/// unknown.
fn posix_class(chars: &mut Chars<'_>) -> Option<Option<String>> {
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
/// `chars`, translated for use inside a bracket expression. `Some(None)` if
/// there is none here; `None` if Go rejects it.
fn class_escape(chars: &mut Chars<'_>) -> Option<Option<String>> {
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
        '{' => {
            let name: String = chars.by_ref().take_while(|&c| c != '}').collect();
            name
        }
        c => c.to_string(),
    };
    let mut negated = negated;
    if let Some(rest) = name.strip_prefix('^') {
        negated = !negated;
        name = rest.to_owned();
    }
    Some(format!("\\{}{{{name}}}", if negated { 'P' } else { 'p' }))
}

/// One character in a bracket expression: a literal or an escape (Go's
/// `parseClassChar`). `None` at the end of the pattern or on an escape Go
/// rejects.
fn class_char(chars: &mut Chars<'_>) -> Option<char> {
    match chars.next()? {
        '\\' => escaped_char(chars),
        c => Some(c),
    }
}

/// The character a `\` escape stands for, as Go's `parseEscape` reads it;
/// `chars` follows the backslash.
fn escaped_char(chars: &mut Chars<'_>) -> Option<char> {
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
            char::from_u32(code)
        }
        'x' => hex_char(chars),
        'a' => Some('\x07'),
        'f' => Some('\x0c'),
        'n' => Some('\n'),
        'r' => Some('\r'),
        't' => Some('\t'),
        'v' => Some('\x0b'),
        c if c.is_ascii() && !c.is_ascii_alphanumeric() => Some(c),
        _ => None,
    }
}

/// `\xHH` or `\x{H...}` after the `x`.
fn hex_char(chars: &mut Chars<'_>) -> Option<char> {
    if chars.next_if_eq(&'{').is_some() {
        let digits: String = chars.by_ref().take_while(|&c| c != '}').collect();
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        return char::from_u32(u32::from_str_radix(&digits, 16).ok()?);
    }
    let hi = chars.next()?.to_digit(16)?;
    let lo = chars.next()?.to_digit(16)?;
    char::from_u32(hi * 16 + lo)
}

/// Append `c` to a Rust class so that it stands only for itself.
fn push_literal(c: char, out: &mut String) {
    out.push_str(&regex::escape(c.encode_utf8(&mut [0; 4])));
}

/// Consume text up to `\E` (or the end) after a `\Q`.
fn quoted_literal(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut literal = String::new();
    while let Some(l) = chars.next() {
        if l == '\\' && chars.next_if_eq(&'E').is_some() {
            break;
        }
        literal.push(l);
    }
    literal
}

fn translate_escape(esc: char, out: &mut String) {
    if let Some(set) = perl_class(esc) {
        let negation = if esc.is_ascii_uppercase() { "^" } else { "" };
        out.push_str(&format!("[{negation}{set}]"));
    } else if matches!(esc, 'b' | 'B') {
        out.push_str(&format!("(?-u:\\{esc})"));
    } else {
        out.push('\\');
        out.push(esc);
    }
}

/// `chars` follows an opening `{`: is this a `{n}`, `{n,}` or `{n,m}` repeat
/// with a count above Go's limit?
fn repeat_too_large(chars: std::iter::Peekable<std::str::Chars<'_>>) -> bool {
    let body: String = chars.clone().take_while(|&r| r != '}').collect();
    let closed = chars.clone().nth(body.chars().count()) == Some('}');
    closed
        && !body.is_empty()
        && body.chars().all(|r| r.is_ascii_digit() || r == ',')
        && body
            .split(',')
            .any(|n| n.parse::<u64>().is_ok_and(|n| n > MAX_REPEAT))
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
