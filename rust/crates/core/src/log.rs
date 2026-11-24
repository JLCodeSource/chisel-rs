//! Go's `cio.Logger`: `<prefix>: <msg>` lines with an info level and a `-v` debug level.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_lines_are_always_rendered_with_their_prefix() {
        assert_eq!(
            render(Level::Info, false, "server", "Listening"),
            Some("server: Listening".to_string())
        );
    }

    #[test]
    fn debug_lines_need_verbose() {
        assert_eq!(
            render(Level::Debug, false, "client", "Sending config"),
            None
        );
        assert_eq!(
            render(Level::Debug, true, "client", "Sending config"),
            Some("client: Sending config".to_string())
        );
    }
}
