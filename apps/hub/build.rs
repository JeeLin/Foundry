use std::env;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-env-changed=FD_WEB_DIST_DIR");
    println!("cargo:rerun-if-changed=../../packages/web/dist");
    println!("cargo:rerun-if-changed=src/fallback-web");

    let mut failure: Option<Box<dyn Error>> = None;

    let manifest = match env::var("CARGO_MANIFEST_DIR") {
        Ok(value) => PathBuf::from(value),
        Err(err) => {
            failure = Some(Box::new(err));
            PathBuf::from(".")
        }
    };
    let configured = env::var("FD_WEB_DIST_DIR").ok().map(PathBuf::from);
    let web_dist = configured.unwrap_or_else(|| manifest.join("../../packages/web/dist"));
    let fallback = manifest.join("src/fallback-web");

    let chosen = if web_dist.join("index.html").is_file() {
        web_dist
    } else {
        if let Err(err) = ensure_fallback(&fallback) {
            failure.get_or_insert(err);
        }
        fallback
    };

    // FD_WEB_DIST must be emitted on every return path, including error paths:
    // include_dir! otherwise fails with an unrelated "environment variable not
    // defined" error that hides the real build-script problem.
    let embed_path = match fs::canonicalize(&chosen) {
        Ok(path) => path,
        Err(err) => {
            failure.get_or_insert(Box::new(err));
            chosen
        }
    };
    println!("cargo:rustc-env=FD_WEB_DIST={}", embed_path.display());

    match failure {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn ensure_fallback(fallback: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(fallback)?;
    let index = fallback.join("index.html");
    if !index.is_file() {
        fs::write(
            index,
            "<!doctype html><title>Foundry</title><h1>Foundry</h1>",
        )?;
    }
    Ok(())
}
