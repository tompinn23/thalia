//! Lets this crate's tests find the FFmpeg libraries thalia-ffmpeg-sys copies beside them
//! (an rpath of the binary's own directory; Cargo applies `rustc-link-arg` only to the package
//! that prints it).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN"),
        Ok("macos") => println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path"),
        _ => {}
    }
}
