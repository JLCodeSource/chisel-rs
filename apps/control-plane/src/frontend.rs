//! The frontend build, served as static files (decision 0023 §1). Until G1 builds the real one,
//! a placeholder page stands in. Nothing is fetched from elsewhere (0023 §8.3).

use std::path::{Component, Path};

/// The page served when no frontend build is configured.
pub const PLACEHOLDER: &str = "<!doctype html>
<html lang=\"en\">
<head><meta charset=\"utf-8\"><title>chisel control plane</title></head>
<body>
<h1>chisel control plane</h1>
<p>The browser screens arrive with the frontend build. Sign in with <code>chisel control login</code>.</p>
</body>
</html>
";

/// The file for `path` (the request path, without its leading `/`) in the build at `dir`, and
/// its content type; a path that is not a file there gets `index.html`, for the frontend's own
/// routes. `None` when there is neither, or the path tries to leave `dir`.
pub fn asset(dir: Option<&Path>, path: &str) -> Option<(Vec<u8>, &'static str)> {
    let dir = dir?;
    let relative = Path::new(path);
    if !relative
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    let file = dir.join(relative);
    let file = if file.is_file() {
        file
    } else {
        dir.join("index.html")
    };
    let bytes = std::fs::read(&file).ok()?;
    Some((bytes, content_type(&file)))
}

fn content_type(file: &Path) -> &'static str {
    match file.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
