param(
    [string]$TargetDirectory = (Join-Path $PSScriptRoot '..\target')
)

$ErrorActionPreference = 'Stop'
$projectDirectory = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$TargetDirectory = [System.IO.Path]::GetFullPath($TargetDirectory)
$originalTargetDirectory = $env:CARGO_TARGET_DIR
$originalCliSource = $env:RDP_QUICK_CLI_SOURCE
try {
    $compilerInfo = & rustc +1.94.0 -vV
    if ($LASTEXITCODE -ne 0 -or $compilerInfo -notcontains 'host: x86_64-pc-windows-msvc') {
        throw 'The Rust 1.94.0 x86_64-pc-windows-msvc toolchain is required.'
    }
    $env:CARGO_TARGET_DIR = $TargetDirectory
    $env:RDP_QUICK_CLI_SOURCE = Join-Path $TargetDirectory 'release\rdp-quick-cli.exe'
    Push-Location $projectDirectory
    try {
        & cargo +1.94.0 build --locked --release -p rdp-quick-cli
        if ($LASTEXITCODE -ne 0) { throw 'CLI build failed.' }
        & cargo +1.94.0 tauri build --ci --bundles nsis --config 'src-tauri/tauri.package.conf.json' -- --locked
        if ($LASTEXITCODE -ne 0) { throw 'Tauri installer build failed.' }
        Write-Host "Installer directory: $TargetDirectory\release\bundle\nsis"
    } finally {
        Pop-Location
    }
} finally {
    $env:CARGO_TARGET_DIR = $originalTargetDirectory
    $env:RDP_QUICK_CLI_SOURCE = $originalCliSource
}
