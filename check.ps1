$ErrorActionPreference='Stop'
Set-Location "$PSScriptRoot/src-tauri"
$env:TMP=$env:TEMP="$PSScriptRoot/isolated/tmp"
$env:LOCALAPPDATA="$PSScriptRoot/isolated/local"
$env:APPDATA="$PSScriptRoot/isolated/roaming"
New-Item -ItemType Directory -Force -Path $env:TMP,$env:LOCALAPPDATA,$env:APPDATA | Out-Null
$env:RUSTUP_TOOLCHAIN='stable-x86_64-pc-windows-gnu'
cargo +stable-x86_64-pc-windows-msvc fmt --check
if($LASTEXITCODE){exit $LASTEXITCODE}
cargo test --locked -j 6
if($LASTEXITCODE){exit $LASTEXITCODE}
cargo test --locked --lib -- --ignored --exact store::tests::encrypted_byte_limits
if($LASTEXITCODE){exit $LASTEXITCODE}
cargo clippy --locked --all-targets -j 6 -- -D warnings
exit $LASTEXITCODE
