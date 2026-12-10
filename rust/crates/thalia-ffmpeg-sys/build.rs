//! Finds the FFmpeg libraries native/ffmpeg/fetch-libs.sh downloads (fetching them when they
//! aren't there), generates bindings to their headers, links against them and copies them next
//! to the binaries Cargo builds, as the Makefile did for the probe NIF.
//!
//! The release has only the versioned libraries (`libavformat.so.63`, `libavformat.63.dylib`,
//! `avformat-63.dll`): no unversioned links or import libraries. So each is linked through a
//! link of our own in `OUT_DIR/link` (`libavformat.so` -> the versioned file, or on Windows a
//! copy named `avformat.dll`, which MinGW's ld links directly). The binary then asks for the
//! library's own name (its soname / install name / DLL name), the file that is copied beside it.
//!
//! Dependents' build scripts get `DEP_THALIA_FFMPEG_LIB_DIR` (where the libraries are),
//! `DEP_THALIA_FFMPEG_INCLUDE` and `DEP_THALIA_FFMPEG_PLATFORM`. Binaries need an rpath to find
//! the copies beside them (`$ORIGIN`, `@loader_path`): a `cargo:rustc-link-arg` only applies to
//! the package that prints it, so each package with binaries or tests that use FFmpeg prints
//! its own (see crates/thalia-probe/build.rs and crates/thalia/build.rs).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=THALIA_FFMPEG_DIR");
    println!("cargo:rerun-if-changed=build.rs");

    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let platform = match (os.as_str(), arch.as_str()) {
        ("linux", "x86_64") => "linux-x86_64",
        ("macos", "aarch64") => "macos-aarch64",
        ("windows", "x86_64") => "windows-x86_64",
        _ => panic!(
            "thalia-ffmpeg-sys: no FFmpeg release for {arch}-{os}; set THALIA_FFMPEG_DIR to a \
             directory laid out like native/ffmpeg/fetch-libs.sh's output"
        ),
    };

    let dir = libs_dir(platform);
    let include = dir.join("include");
    let libs = library_files(&dir, &os);
    if libs.is_empty() {
        panic!(
            "thalia-ffmpeg-sys: no FFmpeg libraries in {} (natives.properties lists none)",
            dir.display()
        );
    }
    println!(
        "cargo:rerun-if-changed={}",
        dir.join("natives.properties").display()
    );

    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    link(&out, &dir, &libs, &os, &target_env);
    copy_beside_binaries(&out, &dir, &libs);
    bindings(&out, &include);

    // For dependents' build scripts (DEP_THALIA_FFMPEG_*) and this crate's code.
    println!("cargo:lib_dir={}", dir.display());
    println!("cargo:include={}", include.display());
    println!("cargo:platform={platform}");
    println!("cargo:rustc-env=THALIA_FFMPEG_LIB_DIR={}", dir.display());
}

/// `THALIA_FFMPEG_DIR`, or `<repo>/native/ffmpeg/build/libs/<platform>`, fetched there by
/// fetch-libs.sh when it isn't yet.
fn libs_dir(platform: &str) -> PathBuf {
    if let Some(dir) = env::var_os("THALIA_FFMPEG_DIR") {
        let dir = PathBuf::from(dir);
        if !dir.join("include").is_dir() {
            panic!(
                "thalia-ffmpeg-sys: THALIA_FFMPEG_DIR={} has no include/ directory: it should be \
                 what `bash native/ffmpeg/fetch-libs.sh {platform}` puts in \
                 native/ffmpeg/build/libs/{platform}",
                dir.display()
            );
        }
        return dir;
    }

    // crates/thalia-ffmpeg-sys -> rust/crates -> rust -> the repository.
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo = manifest
        .ancestors()
        .nth(3)
        .expect("the crate is at <repo>/rust/crates/thalia-ffmpeg-sys")
        .to_path_buf();
    let script = repo.join("native/ffmpeg/fetch-libs.sh");
    let dir = repo.join("native/ffmpeg/build/libs").join(platform);
    println!("cargo:rerun-if-changed={}", dir.join("include").display());

    if !dir.join("include").is_dir() {
        println!(
            "cargo:warning=FFmpeg libraries not in {}: fetching them with fetch-libs.sh",
            dir.display()
        );
        let status = Command::new("bash").arg(&script).arg(platform).status();
        match status {
            Ok(status) if status.success() && dir.join("include").is_dir() => {}
            Ok(status) => panic!(
                "thalia-ffmpeg-sys: `bash {} {platform}` failed ({status}). Run it by hand (it \
                 needs curl, sha256sum, tar or unzip, and network access to github.com), or set \
                 THALIA_FFMPEG_DIR to a directory with the libraries",
                script.display()
            ),
            Err(e) => panic!(
                "thalia-ffmpeg-sys: could not run `bash {} {platform}`: {e}. Run it by hand, or \
                 set THALIA_FFMPEG_DIR to a directory with the libraries",
                script.display()
            ),
        }
    }
    dir
}

/// The library files, in link order (dependents first): natives.properties' `libs=` line, or
/// failing that the files that look like the platform's shared libraries.
fn library_files(dir: &Path, os: &str) -> Vec<String> {
    let listed = fs::read_to_string(dir.join("natives.properties"))
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("libs="))
                .map(|libs| {
                    libs.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                })
        });
    let mut files = listed.unwrap_or_else(|| {
        fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|name| match os {
                        "windows" => name.ends_with(".dll"),
                        "macos" => name.ends_with(".dylib"),
                        _ => name.contains(".so."),
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    for file in &files {
        if !dir.join(file).is_file() {
            panic!(
                "thalia-ffmpeg-sys: {} is listed in natives.properties but missing",
                dir.join(file).display()
            );
        }
    }
    // avformat needs avcodec needs avutil: link in that order.
    let rank = |name: &str| match link_name(name).as_str() {
        "avformat" => 0,
        "avcodec" => 1,
        "avutil" => 2,
        _ => 3,
    };
    files.sort_by_key(|f| rank(f));
    files
}

/// `libavformat.so.63`, `libavformat.63.dylib`, `avformat-63.dll` -> `avformat`.
fn link_name(file: &str) -> String {
    let stem = file.split(['.', '-']).next().unwrap_or(file);
    stem.strip_prefix("lib").unwrap_or(stem).to_string()
}

fn link(out: &Path, dir: &Path, libs: &[String], os: &str, target_env: &str) {
    let link_dir = out.join("link");
    let _ = fs::remove_dir_all(&link_dir);
    fs::create_dir_all(&link_dir).unwrap();

    for file in libs {
        let name = link_name(file);
        let source = dir.join(file);
        match os {
            "windows" => {
                if target_env == "msvc" {
                    // link.exe can't link a DLL: it needs an import library (<name>.lib), which
                    // the release doesn't have. Untested: make one with `lib /def:` from the
                    // DLL's exports and put it in THALIA_FFMPEG_DIR.
                    if dir.join(format!("{name}.lib")).is_file() {
                        println!("cargo:rustc-link-search=native={}", dir.display());
                    } else {
                        println!(
                            "cargo:warning=MSVC needs an import library {name}.lib in {}; \
                             build with the x86_64-pc-windows-gnu target instead",
                            dir.display()
                        );
                    }
                } else {
                    // MinGW's ld links a DLL directly when it's found as <name>.dll.
                    fs::copy(&source, link_dir.join(format!("{name}.dll"))).unwrap();
                }
            }
            "macos" => symlink(&source, &link_dir.join(format!("lib{name}.dylib"))),
            _ => symlink(&source, &link_dir.join(format!("lib{name}.so"))),
        }
        println!("cargo:rustc-link-lib=dylib={name}");
    }
    println!("cargo:rustc-link-search=native={}", link_dir.display());

    // For this crate's own targets; dependents print their own (see the module doc).
    match os {
        "linux" => println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN"),
        "macos" => println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path"),
        _ => {}
    }
}

#[cfg(unix)]
fn symlink(source: &Path, link: &Path) {
    std::os::unix::fs::symlink(source, link).unwrap();
}

#[cfg(not(unix))]
fn symlink(source: &Path, link: &Path) {
    // Building for Linux or macOS on Windows: a copy does as well.
    fs::copy(source, link).unwrap();
}

/// Copies the libraries to `target/<profile>/` (where `thalia` is) and `target/<profile>/deps/`
/// (where test binaries are), so they run from there. Written aside and renamed, so a program
/// running with the old copy mapped isn't disturbed.
fn copy_beside_binaries(out: &Path, dir: &Path, libs: &[String]) {
    // OUT_DIR is target/<profile>/build/<crate>-<hash>/out.
    let Some(profile_dir) = out.ancestors().nth(3) else {
        return;
    };
    for target in [profile_dir.to_path_buf(), profile_dir.join("deps")] {
        if fs::create_dir_all(&target).is_err() {
            continue;
        }
        for file in libs {
            let source = dir.join(file);
            let dest = target.join(file);
            if same_file(&source, &dest) {
                continue;
            }
            let partial = target.join(format!("{file}.{}.partial", std::process::id()));
            fs::copy(&source, &partial)
                .unwrap_or_else(|e| panic!("thalia-ffmpeg-sys: copying {}: {e}", source.display()));
            fs::rename(&partial, &dest).unwrap();
        }
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn bindings(out: &Path, include: &Path) {
    let header = out.join("wrapper.h");
    // What c_src/thalia_probe.c includes.
    fs::write(
        &header,
        "#include <libavcodec/avcodec.h>\n\
         #include <libavformat/avformat.h>\n\
         #include <libavutil/channel_layout.h>\n\
         #include <libavutil/dovi_meta.h>\n\
         #include <libavutil/error.h>\n\
         #include <libavutil/log.h>\n\
         #include <libavutil/mastering_display_metadata.h>\n\
         #include <libavutil/pixdesc.h>\n",
    )
    .unwrap();

    let include_str = include.display().to_string();
    let ffmpeg_headers = format!(
        "{}[/\\\\]libav(util|codec|format)[/\\\\].*",
        regex_escape(&include_str)
    );
    bindgen::Builder::default()
        .header(header.display().to_string())
        .clang_arg(format!("-I{include_str}"))
        // Only what the FFmpeg headers declare (and the types that needs, like va_list).
        .allowlist_file(&ffmpeg_headers)
        .prepend_enum_name(false)
        .layout_tests(false)
        .derive_default(true)
        .generate_comments(false)
        .generate()
        .expect("thalia-ffmpeg-sys: generating the FFmpeg bindings failed")
        .write_to_file(out.join("bindings.rs"))
        .unwrap();
}

fn regex_escape(text: &str) -> String {
    let mut escaped = String::new();
    for c in text.chars() {
        if "\\.+*?()|[]{}^$".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}
