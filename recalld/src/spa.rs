//! Serving the built Angular app from the same origin as its API.
//!
//! Three rules:
//!
//! 1. A path under a server prefix that reached the fallback is a 404, never
//!    `index.html`. The shell with a 200 turns "no such route" into HTML a
//!    client then fails to parse as JSON, far from the cause. So is a missing
//!    file (a dot in the last segment): a font answered with the shell renders
//!    broken icons and reports nothing.
//! 2. `index.html` is `no-cache`; hashed bundles are immutable. The shell names
//!    the current bundles, so a cached one hides a deploy until a hard refresh.
//!    Only a name carrying its content hash is immutable: an icon, the manifest
//!    and the service worker's files keep their names across builds, so they
//!    revalidate too.
//! 3. A request may not escape the frontend directory: `../` is resolved and
//!    checked against the root.

use axum::body::Body;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where the built app lives.
pub struct Frontend {
    pub root: PathBuf,
}

/// Prefixes the server answers itself. A miss under one of these is a miss.
pub const SERVER_PREFIXES: &[&str] = &["/api/", "/sync/", "/ingest/", "/work/"];

/// Resolve a request path to a file inside the frontend root, or None. The
/// check is on the canonical path: the raw string would pass
/// `a/../../etc/passwd`.
#[must_use]
pub fn resolve(root: &Path, request_path: &str) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let candidate = root
        .join(request_path.trim_start_matches('/'))
        .canonicalize()
        .ok()?;
    if candidate != root && !candidate.starts_with(&root) {
        return None;
    }
    candidate.is_file().then_some(candidate)
}

/// A name carrying its content hash (`main-7GNM4EPX.js`, a font's `-ABCD1234`):
/// a new build is a new name, so it may be cached for ever.
fn is_content_hashed(path: &str) -> bool {
    let Some(stem) = Path::new(path).file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let Some((_, hash)) = stem.rsplit_once('-') else {
        return false;
    };
    hash.len() == 8
        && hash
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("woff2") => "font/woff2",
        Some("ico") => "image/x-icon",
        Some("webmanifest") => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

fn file(path: &Path, cache: &str) -> Response {
    match std::fs::read(path) {
        Ok(bytes) => (
            // dev-lint: allow-served-type-unsandboxed the app's own built files, typed by a fixed table: they are the site
            [
                (header::CONTENT_TYPE, content_type(path)),
                (header::CACHE_CONTROL, cache),
            ],
            Body::from(bytes),
        )
            .into_response(),
        Err(e) => {
            tracing::warn!("frontend read failed for {}: {e}", path.display());
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The SPA fallback, mounted last so every explicit route wins. Reads the
/// asset inline: a local file is not worth a blocking-pool hop.
#[expect(
    clippy::unused_async,
    reason = "axum requires the async signature (doc above)"
)]
pub async fn serve(State(fe): State<Arc<Frontend>>, uri: axum::http::Uri) -> Response {
    let path = uri.path();
    // Rule 1.
    if SERVER_PREFIXES.iter().any(|p| path.starts_with(p)) {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    if let Some(asset) = resolve(&fe.root, path) {
        // Rule 2a: content-hashed bundles are immutable; the rest revalidate.
        let cache = if is_content_hashed(path) {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        return file(&asset, cache);
    }
    // Rule 1, for files.
    if path
        .rsplit('/')
        .next()
        .is_some_and(|last| last.contains('.'))
    {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    match resolve(&fe.root, "index.html") {
        // Rule 2b: the shell names the current bundles and must never be cached.
        Some(index) => file(&index, "no-cache"),
        None => (StatusCode::NOT_FOUND, "frontend not built").into_response(),
    }
}
