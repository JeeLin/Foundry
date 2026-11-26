use std::env;
use std::fs;
use std::path::PathBuf;

const STUB_HTML: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>AgentFleet</title></head><body><p>Web assets have not been built.</p></body></html>";

fn emit_env(name: &str, value: &str) {
    println!("cargo:rustc-env={name}={value}");
}

fn main() {
    let manifest_dir = match env::var("CARGO_MANIFEST_DIR") {
        Ok(value) => value,
        Err(error) => {
            println!("cargo:warning=cannot read CARGO_MANIFEST_DIR: {error}");
            return;
        }
    };
    let dist = PathBuf::from(&manifest_dir).join("../../packages/web/dist");
    if dist.is_dir() {
        emit_env("AF_WEB_DIST", &dist.to_string_lossy());
        println!("cargo:rerun-if-changed={}", dist.display());
        return;
    }

    println!("cargo:rerun-if-changed={}", dist.display());
    println!(
        "cargo:warning=packages/web/dist is missing; embedding a placeholder index.html. Run the web build to embed real assets."
    );

    let out_dir = match env::var("OUT_DIR") {
        Ok(value) => value,
        Err(error) => {
            println!(
                "cargo:warning=cannot read OUT_DIR: {error}; cannot create placeholder index.html"
            );
            return;
        }
    };
    let stub_dir = PathBuf::from(out_dir).join("web-dist-stub");
    if let Err(error) = fs::create_dir_all(&stub_dir) {
        println!(
            "cargo:warning=cannot create placeholder directory {}: {error}",
            stub_dir.display()
        );
        return;
    }
    let stub_index = stub_dir.join("index.html");
    if let Err(error) = fs::write(&stub_index, STUB_HTML) {
        println!(
            "cargo:warning=cannot write placeholder index.html {}: {error}",
            stub_index.display()
        );
        return;
    }
    emit_env("AF_WEB_DIST", &stub_dir.to_string_lossy());
}
