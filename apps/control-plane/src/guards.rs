//! The browser guards (decision 0023 §4 item 4, carried over from 0010 §5): host-only `Secure`,
//! `HttpOnly`, `SameSite=Strict` cookies; `Host` and `Origin` checks; a strict Content Security
//! Policy with no inline script and no remote origin.

use axum::http::{HeaderMap, Method};

/// The browser session cookie. The `__Host-` prefix makes a browser refuse it unless it is
/// `Secure`, has `Path=/` and no `Domain`: host-only.
pub const SESSION_COOKIE: &str = "__Host-chisel-session";
/// The cookie of a browser sign-in waiting for a CLI's approval.
pub const PENDING_COOKIE: &str = "__Host-chisel-pending";

/// The Content Security Policy of every response.
pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
connect-src 'self'; font-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; \
frame-ancestors 'none'";

/// A `Set-Cookie` value for `name`, living `max_age` seconds.
pub fn set_cookie(name: &str, value: &str, max_age: u64) -> String {
    let _ = (name, value, max_age);
    todo!()
}

/// A `Set-Cookie` value that removes `name`.
pub fn clear_cookie(name: &str) -> String {
    set_cookie(name, "", 0)
}

/// The value of cookie `name` in the request.
pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let _ = (headers, name);
    todo!()
}

/// Why a request was refused before it reached a handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The `Host` is not the service's (DNS rebinding).
    Host,
    /// A state-changing request from another origin, or a browser's with no `Origin` (CSRF).
    Origin,
}

/// Checks `Host` on every request, and `Origin` on every state-changing one. A request with no
/// `Origin` passes only with a bearer token: a CLI, which no page can make a browser send.
pub fn check(method: &Method, headers: &HeaderMap, host: &str, origin: &str) -> Result<(), Refused> {
    let _ = (method, headers, host, origin);
    todo!()
}

/// Adds the security headers every response carries.
pub fn add_security_headers(headers: &mut HeaderMap) {
    let _ = headers;
    todo!()
}
