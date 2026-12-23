use std::env;
use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    // Without the `embed-web` feature nothing is embedded, so no web build is
    // required and FD_WEB_DIST is not emitted (include_dir! is cfg'd out too).
    if env::var_os("CARGO_FEATURE_EMBED_WEB").is_none() {
        return Ok(());
    }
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
    let explicit = configured.is_some();
    let web_dist = configured.unwrap_or_else(|| manifest.join("../../packages/web/dist"));
    let fallback = manifest.join("src/fallback-web");

    // An explicitly configured directory that lacks index.html is a
    // deployment mistake; embedding the stub page instead would hide it.
    let chosen = if web_dist.join("index.html").is_file() {
        web_dist
    } else if explicit {
        failure.get_or_insert(Box::new(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "FD_WEB_DIST_DIR={} does not contain index.html",
                web_dist.display()
            ),
        )));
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

/// The fallback page is a checked-in file, not a string this script writes:
/// a generated copy silently diverges from what the repository actually ships.
fn ensure_fallback(fallback: &Path) -> Result<(), Box<dyn Error>> {
    let index = fallback.join("index.html");
    if !index.is_file() {
        return Err(Box::new(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "fallback web page {} is missing; the frontend build was not embedded",
                index.display()
            ),
        )));
    }
    Ok(())
}
