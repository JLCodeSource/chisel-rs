//! The `--auth` user is a user with a single match-everything pattern.

use chisel_core::users::User;

#[test]
fn allow_all_user_reaches_every_address() {
    let u = User::allow_all("foo", "bar");
    assert_eq!((u.name.as_str(), u.pass.as_str()), ("foo", "bar"));
    for addr in ["example.com:80", "R:0.0.0.0:2222", "socks", ""] {
        assert!(u.has_access(addr), "{addr}");
    }
}

#[test]
fn allow_all_equals_an_authfile_wildcard() {
    let from_file = chisel_core::users::parse_authfile(r#"{"foo:bar": [""]}"#).unwrap();
    assert_eq!(User::allow_all("foo", "bar"), from_file[0]);
}
