//! Two jobs: the FFmpeg bindings, and the web UI's assets.
//!
//! The assets (`assets/`) are built with the Tailwind and esbuild versions Phoenix used, which
//! are downloaded into `native/tools/` when they aren't there. The output goes to `OUT_DIR` and
//! is compiled into the server (`web::live::assets`).
//!
//! FFmpeg: finds the libraries of the release native/ffmpeg/fetch-libs.sh pins (downloading
//! them when they aren't there) and generates bindings to their headers.
//!
//! Nothing is linked: the server loads the libraries from its data directory's `native/` when it
//! starts (`probe::sys`), where packaging puts them. So the bindings are the types, and one
//! struct of function pointers per library holding the functions the probe calls.

use std::env;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};

const ATTEMPTS: u32 = 3;
const TAILWIND: &str = "4.3.3";
const ESBUILD: &str = "0.25.4";

/// The SHA-256 of each tool's download, in `SHA256SUMS` form.
const TOOL_SUMS: &str = "\
dc61b3ac6b8c9ca874c0cc4c57b2409791a64c5540404ca5f5367360babc313a  tailwindcss-linux-x64
cdf646702987a743464dff4d9c60fd4480d1c1e73dd819a9a67f1078815dce9d  tailwindcss-macos-arm64
e0e260ce048014e9268f6237ff18f8ccf02cef521cbd0ae04e82c2cdf7aa3955  tailwindcss-windows-x64.exe
035b7afcf6e1815a51f78a595ecca3571413a4b364777ca936c1c93ccdfbb5f4  win32-x64-0.25.4.tgz
387f77dd2ed4f66ab2b02150943554c6131431a7df36a62191112ec21453f009  linux-x64-0.25.4.tgz
08e2df29ec7df9c08988beeb65428cadaa28c22a7dcdfcb11ac280b810308b5c  darwin-arm64-0.25.4.tgz
";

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
    web_assets(&out);
    bindings(&out, &dir.join("include"), &os, &target_env);

    // Where tests load the libraries from.
    println!("cargo:rustc-env=THALIA_FFMPEG_LIB_DIR={}", dir.display());
}

/// Builds `assets/` into `OUT_DIR/static`, and writes `OUT_DIR/assets.rs`: the table of those
/// files by URL path.
fn web_assets(out: &Path) {
    println!("cargo:rerun-if-changed=assets");
    // Tailwind reads the class names out of the sources.
    println!("cargo:rerun-if-changed=src");

    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let tools = root
        .parent()
        .expect("the crate is at <repo>/rust")
        .join("native/tools");
    let (tailwind, esbuild) = web_tools(&tools);

    let assets = root.join("assets");
    let built = out.join("static");
    if built.exists() {
        fs::remove_dir_all(&built)
            .unwrap_or_else(|e| panic!("assets: removing {}: {e}", built.display()));
    }
    copy_tree(&assets.join("static"), &built);

    run(Command::new(&tailwind)
        .current_dir(&assets)
        .arg("--input=css/app.css")
        .arg(format!(
            "--output={}",
            built.join("assets/css/app.css").display()
        ))
        .arg("--minify"));

    let packages = assets.join("vendor/packages");
    run(Command::new(&esbuild)
        .current_dir(&assets)
        .env("NODE_PATH", &packages)
        .args([
            "js/app.js",
            "--bundle",
            "--minify",
            "--target=es2022",
            "--external:/fonts/*",
            "--external:/images/*",
            "--loader:.wasm=file",
            "--loader:.woff2=file",
            "--public-path=/assets/js",
            "--log-override:empty-import-meta=silent",
            "--log-level=warning",
        ])
        .arg(format!("--outdir={}", built.join("assets/js").display())));
    // JASSUB's worker (libass in WebAssembly): a module worker, so ESM.
    run(Command::new(&esbuild)
        .current_dir(&assets)
        .env("NODE_PATH", &packages)
        .args([
            "vendor/packages/jassub/dist/worker/worker.js",
            "--bundle",
            "--minify",
            "--format=esm",
            "--target=es2022",
            "--log-level=warning",
        ])
        .arg(format!(
            "--outfile={}",
            built.join("assets/js/jassub-worker.js").display()
        )));
    // The scripts of libass's own threads: JASSUB is handed their URLs (subtitles.js).
    let wasm_out = built.join("assets/js/wasm");
    fs::create_dir_all(&wasm_out).unwrap_or_else(|e| panic!("assets: {}: {e}", wasm_out.display()));
    for name in ["jassub-worker.js", "jassub-worker-modern.js"] {
        let from = packages.join("jassub/dist/wasm").join(name);
        fs::copy(&from, wasm_out.join(name))
            .unwrap_or_else(|e| panic!("assets: copying {}: {e}", from.display()));
    }

    let mut table = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for file in files_under(&built) {
        let url = file
            .strip_prefix(&built)
            .expect("listed under built")
            .to_string_lossy()
            .replace('\\', "/");
        table.push_str(&format!(
            "    (\"/{url}\", include_bytes!({:?})),\n",
            file.display().to_string()
        ));
    }
    table.push_str("];\n");
    fs::write(out.join("assets.rs"), table)
        .unwrap_or_else(|e| panic!("assets: writing assets.rs: {e}"));
}

/// The Tailwind and esbuild programs for the machine doing the build, in `tools`.
fn web_tools(tools: &Path) -> (PathBuf, PathBuf) {
    let host = env::var("HOST").unwrap();
    let (tailwind_name, esbuild_name, esbuild_member) = if host.contains("windows") {
        (
            "tailwindcss-windows-x64.exe",
            "win32-x64",
            "package/esbuild.exe",
        )
    } else if host.contains("apple") {
        (
            "tailwindcss-macos-arm64",
            "darwin-arm64",
            "package/bin/esbuild",
        )
    } else {
        ("tailwindcss-linux-x64", "linux-x64", "package/bin/esbuild")
    };
    let tailwind = tools.join(format!("{TAILWIND}-{tailwind_name}"));
    let esbuild = tools.join(format!("esbuild-{ESBUILD}{}", env::consts::EXE_SUFFIX));
    if tailwind.is_file() && esbuild.is_file() {
        return (tailwind, esbuild);
    }
    fs::create_dir_all(tools)
        .unwrap_or_else(|e| panic!("assets: creating {}: {e}", tools.display()));
    let client = http_client();

    println!(
        "cargo:warning=downloading Tailwind and esbuild into {}",
        tools.display()
    );
    let bytes = download(
        &client,
        &format!(
            "https://github.com/tailwindlabs/tailwindcss/releases/download/v{TAILWIND}/{tailwind_name}"
        ),
    );
    verify(TOOL_SUMS, tailwind_name, &bytes);
    write_program(&tailwind, &bytes);

    let archive = format!("{esbuild_name}-{ESBUILD}.tgz");
    let bytes = download(
        &client,
        &format!("https://registry.npmjs.org/@esbuild/{esbuild_name}/-/{archive}"),
    );
    verify(TOOL_SUMS, &archive, &bytes);
    let unpacked = tools.join("unpacked");
    untar(&bytes, &unpacked);
    rename(&unpacked.join(esbuild_member), &esbuild);
    fs::remove_dir_all(&unpacked)
        .unwrap_or_else(|e| panic!("assets: removing {}: {e}", unpacked.display()));
    (tailwind, esbuild)
}

/// Written aside and renamed, so an interrupted build leaves no half of a program.
fn write_program(path: &Path, bytes: &[u8]) {
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes)
        .unwrap_or_else(|e| panic!("assets: writing {}: {e}", partial.display()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&partial, fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| panic!("assets: chmod {}: {e}", partial.display()));
    }
    rename(&partial, path);
}

fn run(command: &mut Command) {
    let status = command
        .status()
        .unwrap_or_else(|e| panic!("assets: could not run {command:?}: {e}"));
    if !status.success() {
        panic!("assets: {command:?} failed ({status})");
    }
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let entries =
        fs::read_dir(dir).unwrap_or_else(|e| panic!("assets: reading {}: {e}", dir.display()));
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("assets: reading {}: {e}", dir.display()))
            .path();
        if path.is_dir() {
            files.extend(files_under(&path));
        } else {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn copy_tree(from: &Path, to: &Path) {
    for file in files_under(from) {
        let dest = to.join(file.strip_prefix(from).expect("listed under from"));
        let parent = dest.parent().expect("a file has a parent");
        fs::create_dir_all(parent)
            .and_then(|()| fs::copy(&file, &dest))
            .unwrap_or_else(|e| panic!("assets: copying {}: {e}", file.display()));
    }
}

fn http_client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .unwrap_or_else(|e| panic!("creating the HTTP client: {e}"))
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

    let client = http_client();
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
                "cargo:warning=downloading {url} failed (attempt {attempt} of \
                 {ATTEMPTS}): {e:?}"
            ),
        }
        thread::sleep(Duration::from_secs(2 * u64::from(attempt)));
    }
    get().unwrap_or_else(|e| panic!("downloading {url} failed: {e:?}"))
}

fn verify(sums: &str, archive: &str, bytes: &[u8]) {
    let expected = sums
        .lines()
        .find_map(|line| {
            let (sum, file) = line.split_once(char::is_whitespace)?;
            (file.trim().trim_start_matches('*') == archive).then_some(sum)
        })
        .unwrap_or_else(|| panic!("no SHA-256 listed for {archive}"));
    let actual = hex::encode(Sha256::digest(bytes));
    if actual != expected {
        panic!("{archive} has SHA-256 {actual}, expected {expected}");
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
