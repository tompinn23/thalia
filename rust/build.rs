//! Finds the FFmpeg libraries of the release native/ffmpeg/fetch-libs.sh pins (downloading
//! them when they aren't there) and generates bindings to their headers.
//!
//! Nothing is linked: the server loads the libraries from its data directory's `native/` when it
//! starts (`probe::sys`), where packaging puts them. So the bindings are the types, and one
//! struct of function pointers per library holding the functions the probe calls.

use std::env;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};

const ATTEMPTS: u32 = 3;

/// The functions the probe calls, by the library that has them.
const FUNCTIONS: &[(&str, &[&str])] = &[
    (
        "AvUtil",
        &[
            "av_channel_layout_describe",
            "av_chroma_location_name",
            "av_color_primaries_name",
            "av_color_range_name",
            "av_color_space_name",
            "av_color_transfer_name",
            "av_dict_iterate",
            "av_fourcc_make_string",
            "av_get_media_type_string",
            "av_get_pix_fmt_name",
            "av_get_sample_fmt_name",
            "av_log_default_callback",
            "av_log_format_line2",
            "av_log_get_level",
            "av_log_set_callback",
            "av_pix_fmt_desc_get",
            "av_strerror",
        ],
    ),
    (
        "AvCodec",
        &[
            "av_packet_alloc",
            "av_packet_free",
            "av_packet_side_data_get",
            "av_packet_unref",
            "avcodec_descriptor_get",
            "avcodec_get_name",
            "avcodec_profile_name",
            "avcodec_version",
        ],
    ),
    (
        "AvFormat",
        &[
            "av_disposition_to_string",
            "av_read_frame",
            "av_seek_frame",
            "avformat_alloc_context",
            "avformat_close_input",
            "avformat_find_stream_info",
            "avformat_index_get_entries_count",
            "avformat_index_get_entry",
            "avformat_open_input",
            "avio_seek",
        ],
    ),
];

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
            "FFmpeg: no FFmpeg release for {arch}-{os}; set THALIA_FFMPEG_DIR to a \
             directory laid out like native/ffmpeg/fetch-libs.sh's output"
        ),
    };

    let dir = libs_dir(platform);
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings(&out, &dir.join("include"), &os, &target_env);

    // Where tests load the libraries from.
    println!("cargo:rustc-env=THALIA_FFMPEG_LIB_DIR={}", dir.display());
}

/// `THALIA_FFMPEG_DIR`, or `<repo>/native/ffmpeg/build/libs/<platform>`, downloaded there
/// when it isn't yet.
fn libs_dir(platform: &str) -> PathBuf {
    if let Some(dir) = env::var_os("THALIA_FFMPEG_DIR") {
        let dir = PathBuf::from(dir);
        if !dir.join("include").is_dir() {
            panic!(
                "FFmpeg: THALIA_FFMPEG_DIR={} has no include/ directory: it should be \
                 what native/ffmpeg/fetch-libs.sh puts in \
                 native/ffmpeg/build/libs/{platform}",
                dir.display()
            );
        }
        return dir;
    }

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo = manifest.parent().expect("the crate is at <repo>/rust");
    let script = repo.join("native/ffmpeg/fetch-libs.sh");
    let dir = repo.join("native/ffmpeg/build/libs").join(platform);
    println!("cargo:rerun-if-changed={}", script.display());
    println!("cargo:rerun-if-changed={}", dir.join("include").display());

    if !dir.join("include").is_dir() {
        println!(
            "cargo:warning=FFmpeg libraries not in {}: downloading them",
            dir.display()
        );
        fetch(&script, platform, &dir);
    }
    dir
}

/// Downloads the release for `platform` into `dir`, laid out as fetch-libs.sh leaves it, so
/// building needs no bash. `script` is fetch-libs.sh, read for its `REPO=`
/// and `RELEASE=` lines.
pub fn fetch(script: &Path, platform: &str, dir: &Path) {
    let text = fs::read_to_string(script)
        .unwrap_or_else(|e| panic!("FFmpeg: reading {}: {e}", script.display()));
    let setting = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("FFmpeg: no {name}= line in {}", script.display()))
            .trim()
    };
    let release = setting("RELEASE");
    let base = format!(
        "https://github.com/{}/releases/download/{release}",
        setting("REPO")
    );

    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .unwrap_or_else(|e| panic!("FFmpeg: creating the HTTP client: {e}"));
    let sums = download(&client, &format!("{base}/SHA256SUMS"));
    let sums = String::from_utf8(sums)
        .unwrap_or_else(|e| panic!("FFmpeg: {base}/SHA256SUMS is not text: {e}"));
    let verified = |archive: &str| {
        let bytes = download(&client, &format!("{base}/{archive}"));
        verify(&sums, archive, &bytes);
        bytes
    };

    let name = format!("ffmpeg-{release}");
    let extension = if platform.starts_with("windows") {
        "zip"
    } else {
        "tar.gz"
    };
    let libs = verified(&format!("{name}-{platform}.{extension}"));
    let headers = verified(&format!("{name}-headers.tar.gz"));

    // Unpacked aside and renamed into place, so an interrupted build leaves no half of it.
    let partial = dir.with_extension("tmp");
    for stale in [&partial, &dir.to_path_buf()] {
        if stale.exists() {
            fs::remove_dir_all(stale)
                .unwrap_or_else(|e| panic!("FFmpeg: removing {}: {e}", stale.display()));
        }
    }
    fs::create_dir_all(&partial)
        .unwrap_or_else(|e| panic!("FFmpeg: creating {}: {e}", partial.display()));
    if extension == "zip" {
        unzip(&libs, &partial);
    } else {
        untar(&libs, &partial);
    }
    untar(&headers, &partial);

    // Each archive holds one directory, named like the archive.
    let unpacked = partial.join(format!("{name}-{platform}"));
    rename(
        &partial.join(format!("{name}-headers/include")),
        &unpacked.join("include"),
    );
    rename(&unpacked, dir);
    fs::remove_dir_all(&partial)
        .unwrap_or_else(|e| panic!("FFmpeg: removing {}: {e}", partial.display()));
}

fn download(client: &reqwest::blocking::Client, url: &str) -> Vec<u8> {
    let get = || {
        client
            .get(url)
            .send()?
            .error_for_status()?
            .bytes()
            .map(|bytes| bytes.to_vec())
    };
    for attempt in 1..ATTEMPTS {
        match get() {
            Ok(bytes) => return bytes,
            Err(e) => println!(
                "cargo:warning=FFmpeg: downloading {url} failed (attempt {attempt} of \
                 {ATTEMPTS}): {e:?}"
            ),
        }
        thread::sleep(Duration::from_secs(2 * u64::from(attempt)));
    }
    get().unwrap_or_else(|e| {
        panic!(
            "FFmpeg: downloading {url} failed: {e:?}. Set THALIA_FFMPEG_DIR to a directory \
             with the libraries to build without network access"
        )
    })
}

fn verify(sums: &str, archive: &str, bytes: &[u8]) {
    let expected = sums
        .lines()
        .find_map(|line| {
            let (sum, file) = line.split_once(char::is_whitespace)?;
            (file.trim().trim_start_matches('*') == archive).then_some(sum)
        })
        .unwrap_or_else(|| panic!("FFmpeg: SHA256SUMS lists no {archive}"));
    let actual = hex::encode(Sha256::digest(bytes));
    if actual != expected {
        panic!("FFmpeg: {archive} has SHA-256 {actual}, but SHA256SUMS says {expected}");
    }
}

fn unzip(bytes: &[u8], to: &Path) {
    zip::ZipArchive::new(Cursor::new(bytes))
        .and_then(|mut archive| archive.extract(to))
        .unwrap_or_else(|e| panic!("FFmpeg: unzipping into {}: {e}", to.display()));
}

fn untar(bytes: &[u8], to: &Path) {
    tar::Archive::new(flate2::read::GzDecoder::new(bytes))
        .unpack(to)
        .unwrap_or_else(|e| panic!("FFmpeg: unpacking into {}: {e}", to.display()));
}

fn rename(from: &Path, to: &Path) {
    fs::rename(from, to)
        .unwrap_or_else(|e| panic!("FFmpeg: moving {} to {}: {e}", from.display(), to.display()));
}

fn bindings(out: &Path, include: &Path, os: &str, target_env: &str) {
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
    let builder = || {
        let mut builder = bindgen::Builder::default()
            .header(header.display().to_string())
            .clang_arg(format!("-I{include_str}"))
            .prepend_enum_name(false)
            .layout_tests(false)
            .generate_comments(false)
            .wrap_unsafe_ops(true);
        // bindgen leaves out --target when the target is the host, but a libclang installed on
        // Windows (LLVM's) defaults to MSVC, which can't parse MinGW's headers.
        if os == "windows" && target_env == "gnu" {
            builder = builder.clang_arg(format!("--target={}", env::var("TARGET").unwrap()));
        }
        builder
    };
    let write = |builder: bindgen::Builder, file: &str| {
        builder
            .generate()
            .unwrap_or_else(|e| panic!("FFmpeg: generating {file} failed: {e}"))
            .write_to_file(out.join(file))
            .unwrap_or_else(|e| panic!("FFmpeg: writing {file}: {e}"));
    };

    // Only what the FFmpeg headers declare (and the types that needs, like va_list).
    write(
        builder()
            .allowlist_file(&ffmpeg_headers)
            .derive_default(true)
            .blocklist_function(".*"),
        "types.rs",
    );
    for (library, functions) in FUNCTIONS {
        // The types come from types.rs.
        let builder = builder()
            .allowlist_recursively(false)
            .allowlist_function(functions.join("|"))
            .dynamic_library_name(*library)
            .dynamic_link_require_all(true);
        write(builder, &format!("{}.rs", library.to_lowercase()));
    }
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
