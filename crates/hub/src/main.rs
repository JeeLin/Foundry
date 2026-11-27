#[cfg(not(test))]
fn main() -> std::process::ExitCode {
    let bind =
        std::env::var("AFHUB_BIND").unwrap_or_else(|_| protocol::DEFAULT_HUB_BIND.to_owned());
    let db_path = std::env::var_os("AFHUB_DB")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            let base = std::env::var_os("AFHUB_DATA_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            base.join("agentfleet-hub").join("hub.sqlite")
        });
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
        hub::ingress::serve(&bind, storage, hub::ingress::ServeShutdown::default())
            .await
            .map_err(|error| eprintln!("hub: ingress stopped: {error}"))
    });
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(()) => std::process::ExitCode::FAILURE,
    }
}
