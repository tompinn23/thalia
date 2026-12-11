# Builds dist/thalia-rust-<version>-linux-x86_64.zip: the Rust server (rust/) and everything it
# needs on a Linux box, with its data/ folder, to be copied over, unzipped and started with
# thalia/thalia.sh.
#
#   powershell -File scripts\package-rust-linux.ps1
#
# The build runs in a clean Debian container (wslc), with the source mounted read-only; see
# scripts/package/build-rust.sh.
$ErrorActionPreference = 'Stop'

# The Rust the project builds with, on Debian bookworm.
$image = 'rust:1.100.1-bookworm'

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$out = Join-Path $repo 'dist'
New-Item -ItemType Directory -Force $out | Out-Null

wslc run --rm `
    -v "${repo}:/src:ro" `
    -v "${out}:/out" `
    $image bash /src/scripts/package/build-rust.sh
if ($LASTEXITCODE -ne 0) { throw "The build failed (wslc exited with $LASTEXITCODE)." }
