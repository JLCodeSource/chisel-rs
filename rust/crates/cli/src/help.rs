//! Go-compatible help screens. The text is embedded verbatim from the Go
//! binary's output (see `src/help/*.txt`), with the build version substituted,
//! so help is byte-identical to jpillora/opts as configured in Go's `main.go`.

const ROOT: &str = include_str!("help/root.txt");
const SERVER: &str = include_str!("help/server.txt");
const CLIENT: &str = include_str!("help/client.txt");

fn is_help_flag(arg: &str) -> bool {
    matches!(arg, "--help" | "-help" | "--h" | "-h")
}

fn render(template: &str, version: &str) -> String {
    template.replace("{version}", version)
}

/// Returns the help screen Go would print on stdout (exit 0) for `args`
/// (without argv[0]), or `None` if the arguments are not a help request and
/// should be parsed normally. No arguments at all prints root help, like Go.
pub fn for_args(args: &[String], version: &str) -> Option<String> {
    let template = match args.first().map(String::as_str) {
        None => ROOT,
        Some(first) if !args.iter().any(|a| is_help_flag(a)) => {
            let _ = first;
            return None;
        }
        Some("server") => SERVER,
        Some("client") => CLIENT,
        Some(first) if first.starts_with('-') => ROOT,
        Some(_) => return None,
    };
    Some(render(template, version))
}
