//! Lets `thalia` and its test binaries find the FFmpeg libraries thalia-ffmpeg-sys copies beside
//! them (target/<profile>/ and target/<profile>/deps/): an rpath of the binary's own directory.
//! Cargo applies `rustc-link-arg` only to the package that prints it, so the sys crate can't do
//! this for us. A release ships the libraries next to the `thalia` binary, the same way.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN"),
        Ok("macos") => println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path"),
        // Windows looks for DLLs in the executable's directory anyway.
        _ => {}
    }
}
