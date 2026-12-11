use std::time::Duration;

/// Builds the HTTP client for the language server, including its NetBSD TLS provider.
/// The workspace pins ureq's minor version because the provider API is unversioned.
pub fn agent(timeout: Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder().timeout_global(Some(timeout));
    #[cfg(target_os = "netbsd")]
    #[allow(deprecated, reason = "AWS-LC cannot link against NetBSD 9 libc")]
    let config = config.tls_config(
        ureq::tls::TlsConfig::builder()
            .unversioned_rustls_crypto_provider(std::sync::Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .build(),
    );
    config.build().into()
}
