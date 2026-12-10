//! Picks the measuring engine for the platform and holds what both share.
//! macOS: a private offscreen WebKit view running the browser's own audit script.
//! Elsewhere: the lightweight fetch engine (HTTP + HTML only, no web view).

/// The audit script, extracted from ThreeCSWebView.swift at build time (see build.rs).
/// The fetch engine reads its vendor tables from it too.
#[allow(dead_code)]
pub const AUDIT_SCRIPT: &str = include_str!(concat!(env!("OUT_DIR"), "/seo_audit.js"));

#[cfg(not(target_os = "macos"))]
pub use crate::fetch::Worker;

const WEBKIT_DESCRIPTION: &str = "The page loads privately in an offscreen WebKit view and gets the same extended audit as the 3CS Browser: performance, accessibility, best practices, SEO and agentic browsing.";
const FETCH_DESCRIPTION: &str = "The page is fetched directly (no browser engine) and checked against the 3CS Browser's audit: SEO, accessibility, best practices, agentic browsing and crawlability. Paint timings and other render-only metrics are marked as not measured.";

/// macOS uses WebKit; `THREECS_ENGINE=fetch` switches it to the Windows engine for testing.
pub fn uses_fetch() -> bool {
    cfg!(not(target_os = "macos")) || std::env::var("THREECS_ENGINE").is_ok_and(|e| e == "fetch")
}

/// One line for the welcome screen.
pub fn description() -> &'static str {
    if uses_fetch() { FETCH_DESCRIPTION } else { WEBKIT_DESCRIPTION }
}

/// On macOS either engine can run; the window drives both through the same calls.
#[cfg(target_os = "macos")]
pub enum Worker {
    Web(crate::webkit::Worker),
    Fetch(crate::fetch::Worker),
}

#[cfg(target_os = "macos")]
impl Worker {
    pub fn load(url: &str) -> Result<Self, String> {
        if uses_fetch() { crate::fetch::Worker::load(url).map(Self::Fetch) } else { crate::webkit::Worker::load(url).map(Self::Web) }
    }
    pub fn settle_ms(&self) -> u64 {
        match self {
            Self::Web(_) => crate::webkit::Worker::SETTLE_MS,
            Self::Fetch(_) => crate::fetch::Worker::SETTLE_MS,
        }
    }
    pub fn is_loading(&self) -> bool {
        match self {
            Self::Web(w) => w.is_loading(),
            Self::Fetch(w) => w.is_loading(),
        }
    }
    pub fn progress(&self) -> f64 {
        match self {
            Self::Web(w) => w.progress(),
            Self::Fetch(w) => w.progress(),
        }
    }
    pub fn run_audit(&self) -> futures::channel::oneshot::Receiver<Result<String, String>> {
        match self {
            Self::Web(w) => w.run_audit(),
            Self::Fetch(w) => w.run_audit(),
        }
    }    /// The WebKit page, which can screenshot flagged elements.
    pub fn web(&self) -> Option<&crate::webkit::Worker> {
        match self {
            Self::Web(w) => Some(w),
            Self::Fetch(_) => None,
        }
    }
}

/// Turns what the user typed into an auditable URL: bare hosts get https, except local
/// development hosts, which almost never serve TLS (same rule as the browser).
pub fn normalize_target(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a domain such as example.com".into());
    }
    let candidate = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        let host_part = trimmed.split(|c| "/?#".contains(c)).next().unwrap_or("").to_lowercase();
        let host = if host_part.starts_with('[') { host_part.clone() } else { host_part.split(':').next().unwrap_or("").to_string() };
        let local = host == "localhost"
            || host == "127.0.0.1"
            || host_part.starts_with("[::1]")
            || host.ends_with(".localhost")
            || host.ends_with(".local")
            || host.ends_with(".test");
        format!("{}://{trimmed}", if local { "http" } else { "https" })
    };
    let parsed = url::Url::parse(&candidate).map_err(|_| format!("Not a valid address: {trimmed}"))?;
    match parsed.scheme() {
        "http" | "https" | "file" => Ok(parsed.to_string()),
        other => Err(format!("Can't audit {other}: addresses; use http, https or file")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_was_extracted() {
        assert!(AUDIT_SCRIPT.starts_with("(async () =>"));
        assert!(AUDIT_SCRIPT.contains("keywordIntel"));
    }

    #[test]
    fn normalizes_targets() {
        assert_eq!(normalize_target("example.com").unwrap(), "https://example.com/");
        assert_eq!(normalize_target("localhost:8080/a").unwrap(), "http://localhost:8080/a");
        assert_eq!(normalize_target("site.test").unwrap(), "http://site.test/");
        assert!(normalize_target("javascript:alert(1)").is_err());
        assert!(normalize_target("  ").is_err());
    }
}
