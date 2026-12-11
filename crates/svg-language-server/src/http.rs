use std::time::Duration;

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
