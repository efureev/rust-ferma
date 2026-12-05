//! Compiles the Metal shader ahead of time when the Metal toolchain is present;
//! otherwise the renderer compiles the source at start (slower, more memory).

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=src/shader.metal");
    println!("cargo::rustc-check-cfg=cfg(ferma_metallib)");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let air = out.join("shader.air");
    let lib = out.join("shader.metallib");
    let ok = Command::new("xcrun")
        .args(["-sdk", "macosx", "metal", "-O2", "-c", "src/shader.metal", "-o"])
        .arg(&air)
        .status()
        .is_ok_and(|s| s.success())
        && Command::new("xcrun")
            .args(["-sdk", "macosx", "metallib"])
            .arg(&air)
            .arg("-o")
            .arg(&lib)
            .status()
            .is_ok_and(|s| s.success());
    if ok {
        println!("cargo::rustc-cfg=ferma_metallib");
    } else {
        println!("cargo::warning=Metal toolchain not found; the shader is compiled at run time");
    }
}
