//! Go's `generatePidFile` (`main.go:135`): the process id in `./chisel.pid`.

use std::io::Write;

/// Write the decimal pid, no newline, mode 0644 (before umask), to `chisel.pid` in the cwd.
pub fn write_pid_file() -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o644);
    options
        .open("chisel.pid")
        .and_then(|mut f| f.write_all(std::process::id().to_string().as_bytes()))
        .map_err(|e| e.to_string())
}
