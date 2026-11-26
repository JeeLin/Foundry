use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const STUB_HTML: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>AgentFleet</title></head><body><p>Web assets have not been built.</p></body></html>";

fn emit_env(name: &str, value: &str) {
    println!("cargo:rustc-env={name}={value}");
}

fn absolute(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn stub_dir() -> PathBuf {
    match env::var("OUT_DIR") {
        Ok(out) => PathBuf::from(out).join("web-dist-stub"),
        Err(_) => env::temp_dir().join("agentfleet-hub-web-dist-stub"),
    }
}

fn prepare_stub(dir: &Path) {
    if let Err(error) = fs::create_dir_all(dir) {
        println!(
            "cargo:warning=cannot create placeholder directory {}: {error}; embedding an empty placeholder directory",
            dir.display()
        );
        return;
    }
    let index = dir.join("index.html");
    if let Err(error) = fs::write(&index, STUB_HTML) {
        println!(
            "cargo:warning=cannot write placeholder index.html {}: {error}; embedding a possibly empty placeholder directory",
            index.display()
        );
    }
}

fn main() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").ok();
    let dist = manifest_dir
        .as_ref()
        .map(|dir| PathBuf::from(dir).join("../../packages/web/dist"));

    if let Some(dist) = dist.as_ref() {
        println!("cargo:rerun-if-changed={}", dist.display());
        if dist.is_dir() {
            emit_env("AF_WEB_DIST", &absolute(dist));
            return;
        }
        println!(
            "cargo:warning=packages/web/dist is missing; embedding a placeholder index.html. Run the web build to embed real assets."
        );
    } else {
        println!(
            "cargo:warning=cannot read CARGO_MANIFEST_DIR; embedding a placeholder index.html"
        );
    }

    let fallback = stub_dir();
    prepare_stub(&fallback);
    emit_env("AF_WEB_DIST", &absolute(&fallback));
}
