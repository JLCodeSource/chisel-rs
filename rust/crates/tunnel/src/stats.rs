//! What the debug-level tunnel lines print: Go's `cnet.ConnCount` (`[open/total]`) and
//! `sizestr.ToString` (`28B`, `1.5KB`).

use std::fmt;
use std::sync::atomic::{AtomicI32, Ordering};

/// Go's `cnet.ConnCount`: connections ever seen and currently open.
#[derive(Debug, Default)]
pub struct ConnCount {
    count: AtomicI32,
    open: AtomicI32,
}

impl ConnCount {
    /// The next connection number, starting at 1 (`ConnCount.New`).
    pub fn new_conn(&self) -> i32 {
        todo!()
    }

    /// A connection became active (`ConnCount.Open`).
    pub fn open(&self) {
        todo!()
    }

    /// A connection finished (`ConnCount.Close`).
    pub fn close(&self) {
        todo!()
    }
}

impl fmt::Display for ConnCount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let _ = f;
        todo!()
    }
}

/// `sizestr.ToString`: three significant figures with a decimal (1000-based) scale.
pub fn size_str(n: u64) -> String {
    let _ = n;
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_str_matches_sizestr() {
        let cases = [
            (0, "0B"),
            (28, "28B"),
            (999, "999B"),
            (1000, "1KB"),
            (1234, "1.23KB"),
            (1500, "1.5KB"),
            (12_345, "12.3KB"),
            (999_999, "1MB"),
            (2_500_000, "2.5MB"),
            (3_000_000_000, "3GB"),
        ];
        for (n, want) in cases {
            assert_eq!(size_str(n), want, "{n}");
        }
    }

    #[test]
    fn conn_count_prints_open_over_total() {
        let c = ConnCount::default();
        assert_eq!(c.to_string(), "[0/0]");
        assert_eq!(c.new_conn(), 1);
        c.open();
        assert_eq!(c.new_conn(), 2);
        c.open();
        assert_eq!(c.to_string(), "[2/2]");
        c.close();
        assert_eq!(c.to_string(), "[1/2]");
    }
}
