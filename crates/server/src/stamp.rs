//! The timestamps the server writes, each with the exact bytes its reader expects.

use jiff::{Timestamp, ZonedDateTime};

/// requestlog's `2006/01/02 15:04:05.000` in local time (`server/server.go:175-179`).
pub(crate) fn request(now: &ZonedDateTime) -> String {
    now.strftime("%Y/%m/%d %H:%M:%S%.3f").to_string()
}

/// RFC 3339 in UTC with milliseconds, `2026-12-05T10:00:00.250Z`: the audit file's `time`.
pub(crate) fn utc_millis(at: Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// RFC 3339 in UTC with seconds, `2026-12-05T10:00:00Z`: a mapping's `Since`.
pub(crate) fn utc_seconds(at: Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%SZ").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_stamp_has_its_exact_form() {
        let at: Timestamp = "2026-12-05T10:00:01.250999Z".parse().unwrap();
        assert_eq!(utc_millis(at), "2026-12-05T10:00:01.250Z");
        assert_eq!(utc_seconds(at), "2026-12-05T10:00:01Z");
        let local = at.in_tz("UTC").unwrap();
        assert_eq!(request(&local), "2026/12/05 10:00:01.250");
    }

    #[test]
    fn a_whole_second_still_has_its_milliseconds() {
        let at: Timestamp = "2026-12-05T10:00:01Z".parse().unwrap();
        assert_eq!(utc_millis(at), "2026-12-05T10:00:01.000Z");
    }
}
