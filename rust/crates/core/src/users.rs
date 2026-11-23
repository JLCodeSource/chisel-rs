//! `--auth` / `--authfile` parsing and address matching (port of
//! `share/settings/user.go` and `users.go`).

/// Port of Go's `ParseAuth`: split at the first `:`; with no `:` both are empty.
pub fn parse_auth(auth: &str) -> (String, String) {
    match auth.split_once(':') {
        Some((user, pass)) => (user.to_owned(), pass.to_owned()),
        None => (String::new(), String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Fixture {
        schema: String,
        parse_auth: Vec<ParseAuthCase>,
    }

    #[derive(Deserialize)]
    struct ParseAuthCase {
        input: String,
        user: String,
        pass: String,
    }

    fn fixture() -> Fixture {
        let f: Fixture = serde_json::from_str(include_str!("../../../../fixtures/users.json"))
            .expect("users.json parses");
        assert_eq!(f.schema, "chisel-rs/users/v1");
        f
    }

    #[test]
    fn parse_auth_matches_fixture() {
        for c in fixture().parse_auth {
            assert_eq!(
                parse_auth(&c.input),
                (c.user.clone(), c.pass.clone()),
                "input {:?}",
                c.input
            );
        }
    }
}
