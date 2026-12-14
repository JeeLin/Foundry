#[cfg(not(test))]
fn main() -> std::process::ExitCode {
    let bind =
        std::env::var("FDHUB_BIND").unwrap_or_else(|_| protocol::DEFAULT_HUB_BIND.to_owned());
    let addr = match hub::ingress::bind_addr(&bind) {
        Ok(addr) => addr,
        Err(error) => {
            eprintln!("hub: cannot start HTTP service: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let external_access = hub::ingress::is_externally_bound(addr);
    if let Some(warning) = external_bind_warning(external_access) {
        eprintln!("hub: {warning}");
    }
    let db_path = std::env::var_os("FDHUB_DB")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            let base = std::env::var_os("FDHUB_DATA_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            base.join("foundry-hub").join("hub.sqlite")
        });
    if let Some(parent) = db_path.parent() {
        if let Err(error) = std::fs::create_dir_all(parent) {
            eprintln!(
                "hub: cannot create data directory {}: {error}",
                parent.display()
            );
            return std::process::ExitCode::FAILURE;
        }
    }
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("hub: cannot start runtime: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let storage = match storage::Storage::open(&db_path) {
            Ok(storage) => storage,
            Err(error) => {
                eprintln!(
                    "hub: cannot open storage at {}: {error:?}",
                    db_path.display()
                );
                return Err(());
            }
        };
        let now = match protocol::now_millis() {
            Ok(now) => now,
            Err(error) => {
                eprintln!("hub: cannot read clock: {error}");
                return Err(());
            }
        };
        let (auth, setup_token) = match hub::auth::open_and_publish_setup_token(&db_path, now) {
            Ok(opened) => opened,
            Err(error) => {
                eprintln!("hub: cannot open auth state: {error}");
                return Err(());
            }
        };
        if let Some(setup_token) = setup_token {
            if !auth.is_initialized() {
                eprintln!(
                    "hub: initial setup token written to {}",
                    hub::auth::setup_token_path(&db_path).display()
                );
                eprintln!("hub: initial setup token: {setup_token}");
            }
        }
        let state = hub::http::AppState::with_external_access(
            auth,
            storage,
            external_access,
            std::sync::Arc::new(hub::git::GitEngine::new(
                db_path
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new(".")),
                std::sync::Arc::new(hub::git::ProcessGitExecutor),
            )),
        );
        hub::http::serve(addr, state)
            .await
            .map_err(|error| eprintln!("hub: HTTP service stopped: {error}"))
    });
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(()) => std::process::ExitCode::FAILURE,
    }
}

/// Plain-text warning for an externally bound Hub. The Hub never terminates
/// TLS itself: plain HTTP must be protected by a TLS reverse proxy.
fn external_bind_warning(external_access: bool) -> Option<&'static str> {
    external_access.then_some(
        "external bind uses plain HTTP; terminate TLS at a TLS reverse proxy (Hub does not observe HTTPS)",
    )
}

#[cfg(test)]
mod tests {
    use super::external_bind_warning;

    #[test]
    fn external_bind_warning_reports_plain_http_and_tls_reverse_proxy() {
        let warning = external_bind_warning(true).expect("external bind must warn");
        assert!(warning.contains("plain HTTP"));
        assert!(warning.contains("TLS reverse proxy"));
        assert!(warning.contains("does not observe HTTPS"));
    }

    #[test]
    fn loopback_bind_has_no_external_warning() {
        assert_eq!(external_bind_warning(false), None);
    }
}
