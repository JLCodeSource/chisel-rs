//! Decision 0023 §3: "nothing else in the service may issue SQL. A lint test fails the build on
//! a query outside that module." The data layer is `src/data/`.

use std::path::{Path, PathBuf};

/// What betrays SQL or a database handle.
const FORBIDDEN: &[&str] = &[
    "rusqlite",
    "Connection",
    "execute(",
    "prepare(",
    "query_row",
    "SELECT ",
    "INSERT ",
    "UPDATE ",
    "DELETE FROM",
    "CREATE TABLE",
];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs" || e == "sql") {
            out.push(path);
        }
    }
}

#[test]
fn no_sql_outside_the_data_layer() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let data = src.join("data");
    let mut files = Vec::new();
    sources(&src, &mut files);
    assert!(
        files.iter().any(|f| f.starts_with(&data)),
        "the data layer is where it should be"
    );
    let mut found = Vec::new();
    for file in files.iter().filter(|f| !f.starts_with(&data)) {
        let text = std::fs::read_to_string(file).unwrap();
        for (n, line) in text.lines().enumerate() {
            for word in FORBIDDEN.iter().filter(|w| line.contains(**w)) {
                found.push(format!("{}:{}: {word}", file.display(), n + 1));
            }
        }
    }
    assert!(
        found.is_empty(),
        "SQL outside src/data/:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_lint_sees_sql() {
    let line = "conn.execute(\"DELETE FROM sessions\", [])";
    assert!(FORBIDDEN.iter().any(|w| line.contains(w)));
}
