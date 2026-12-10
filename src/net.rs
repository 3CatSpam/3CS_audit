//! The one HTTP client the app uses (update checks, and the Windows fetch engine).
//! Plain HTTP/1.1 with the operating system's own TLS and certificate store
//! (SChannel on Windows, Security.framework on macOS), so nothing extra ships in the binary.

use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Desktop-browser-like, so sites serve what visitors get, plus an honest product token.
pub fn user_agent() -> String {
    format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) 3CS-Audit/{VERSION}")
}

pub fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(10)
        .timeout_global(Some(timeout))
        .user_agent(user_agent())
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .build()
        .into()
}
