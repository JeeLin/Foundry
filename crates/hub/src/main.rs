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
        hub::http::serve(
            addr,
            hub::http::AppState::with_external_access(auth, storage, external_access),
        )
        .await
        .map_err(|error| eprintln!("hub: HTTP service stopped: {error}"))
    });
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(()) => std::process::ExitCode::FAILURE,
    }
}
