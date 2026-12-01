//! Go (RE2) to Rust `regex` pattern translation.
//!
//! Differences handled: `\d \w \s \b` (and negations) are ASCII-only in Go but
//! Unicode in Rust; `\Q..\E` is unsupported in Rust; Go rejects repeat counts
//! above 1000.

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
    let mut in_class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                None => out.push('\\'),
                Some('Q') => out.push_str(&regex::escape(&quoted_literal(&mut chars))),
                Some(esc) => translate_escape(esc, in_class, &mut out),
            },
            '[' if in_class && chars.peek() == Some(&':') => {
                // POSIX class such as [:alpha:] inside a bracket expression.
                out.push_str("[:");
                chars.next();
                for p in chars.by_ref() {
                    out.push(p);
                    if p == ']' {
                        break;
                    }
                }
            }
            '[' if in_class => out.push_str(r"\["),
            '[' => {
                in_class = true;
                out.push('[');
                if chars.next_if_eq(&'^').is_some() {
                    out.push('^');
                }
                if chars.next_if_eq(&']').is_some() {
                    out.push_str(r"\]");
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            '{' if !in_class => {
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

fn translate_escape(esc: char, in_class: bool, out: &mut String) {
    if let Some(set) = perl_class(esc) {
        let negated = esc.is_ascii_uppercase();
        match (in_class, negated) {
            (true, false) => out.push_str(set),
            (_, true) => out.push_str(&format!("[^{set}]")),
            (false, false) => out.push_str(&format!("[{set}]")),
        }
    } else if matches!(esc, 'b' | 'B') && !in_class {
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
