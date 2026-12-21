use std::env;
use std::fs;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-env-changed=FD_WEB_DIST_DIR");
    println!("cargo:rerun-if-changed=../../packages/web/dist");
    println!("cargo:rerun-if-changed=src/fallback-web");

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let configured = env::var("FD_WEB_DIST_DIR").ok().map(PathBuf::from);
    let web_dist = configured.unwrap_or_else(|| manifest.join("../../packages/web/dist"));
    let fallback = manifest.join("src/fallback-web");

    let chosen = if web_dist.join("index.html").is_file() {
        web_dist
    } else {
        fs::create_dir_all(&fallback)?;
        let index = fallback.join("index.html");
        if !index.is_file() {
            fs::write(
                index,
                "<!doctype html><title>Foundry</title><h1>Foundry</h1>",
            )?;
        }
        fallback
    };

    let canonical = fs::canonicalize(chosen)?;
    println!("cargo:rustc-env=FD_WEB_DIST={}", canonical.display());
    Ok(())
}
