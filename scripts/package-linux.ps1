# Builds dist/thalia-<version>-linux-x86_64.zip: everything Thalia needs on a Linux box, to be
# copied over, unzipped and started with thalia/thalia.sh.
#
#   powershell -File scripts\package-linux.ps1
#
# The build runs in a clean Debian container (wslc), with the source mounted read-only; see
# scripts/package/build.sh.
$ErrorActionPreference = 'Stop'

# Erlang/OTP and Elixir as the project uses, on Debian bookworm.
$image = 'hexpm/elixir:1.20.5-erlang-29.1.2-debian-bookworm-20261123'

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$out = Join-Path $repo 'dist'
New-Item -ItemType Directory -Force $out | Out-Null

wslc run --rm `
    -v "${repo}:/src:ro" `
    -v "${out}:/out" `
    $image bash /src/scripts/package/build.sh
if ($LASTEXITCODE -ne 0) { throw "The build failed (wslc exited with $LASTEXITCODE)." }
