use std::env;
use std::path::PathBuf;

fn main() {
    let dist = PathBuf::from("dist");
    if dist.is_dir() {
        println!("cargo:rerun-if-changed=dist");
        println!("cargo:rustc-env=FD_WEB_DIST=dist");
        return;
    }
    let fallback = PathBuf::from("src/fallback-web");
    if !fallback.is_dir() {
        std::fs::create_dir_all(&fallback).expect("create fallback web dir");
    }
    std::fs::write(fallback.join("index.html"), "<!doctype html><title>Foundry</title><h1>Foundry</h1>").expect("write fallback web");
    println!("cargo:rerun-if-changed=src/fallback-web");
    println!("cargo:rustc-env=FD_WEB_DIST=src/fallback-web");
}
