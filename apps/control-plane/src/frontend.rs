//! The frontend build, served as static files (decision 0023 §1). Until G1 builds the real one,
//! a placeholder page stands in. Nothing is fetched from elsewhere (0023 §8.3).

use std::path::Path;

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
    let _ = (dir, path);
    todo!()
}
