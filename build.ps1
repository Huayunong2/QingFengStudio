param([switch]$Test)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$tools = Join-Path $PSScriptRoot '.tools'
if (Test-Path -LiteralPath "$tools\cargo\bin\cargo.exe") {
    $env:CARGO_HOME = "$tools\cargo"
    $env:RUSTUP_HOME = "$tools\rustup"
    $env:Path = "$env:CARGO_HOME\bin;C:\msys64\ucrt64\bin;$env:Path"
}
$env:CARGO_TARGET_DIR = "$tools\target"
$env:npm_config_cache = "$tools\npm"
$env:TEMP = "$tools\temp"
$env:TMP=$env:TEMP
New-Item -ItemType Directory -Force -Path $env:TEMP | Out-Null
function Assert-BuildStep {
    if ($LASTEXITCODE -ne 0) { throw "Build step failed with exit code $LASTEXITCODE" }
}
if (!(Test-Path -LiteralPath 'node_modules\vite\bin\vite.js')) {
    npm.cmd ci --no-fund --no-audit
    Assert-BuildStep
}
npm.cmd run build
Assert-BuildStep
cargo build --locked --release --manifest-path src-tauri/Cargo.toml -j 3
Assert-BuildStep
if ($Test) {
    cargo test --locked --release --manifest-path src-tauri/Cargo.toml -j 3
    Assert-BuildStep
}

# Keep builds separate from the user's running copy and local data.
Write-Output "Build output: $env:CARGO_TARGET_DIR\release"
Write-Output 'Desktop copy unchanged. Review the Defender incident in README.md before distribution.'
