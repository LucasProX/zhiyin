#Requires -Version 7.0
# Build the distribution binary without developer paths, test APOs or private keys.
[CmdletBinding()]
param([switch]$BuildOnly)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
Set-StrictMode -Version Latest
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
$beforeHost=$env:LILT_DEVICE_HOST
$beforeFlags=$env:CARGO_ENCODED_RUSTFLAGS
try {
    if(!$IsWindows -or ![Environment]::Is64BitProcess){throw 'Windows x64 required.'}
    & .\tools\build-device-host.ps1 -OutputFolder distribution
    & .\tools\build-compatibility.ps1 -OutputFolder distribution
    $dest=(Resolve-Path -LiteralPath 'target\distribution').Path
    $env:LILT_DEVICE_HOST=Join-Path $dest 'zhiyin.DeviceHost.exe'
    $flags=@("--remap-path-prefix=$($PWD.Path)=zhiyin","--remap-path-prefix=$HOME=builder")
    if($env:CARGO_HOME){$flags+="--remap-path-prefix=$env:CARGO_HOME=cargo"}
    $env:CARGO_ENCODED_RUSTFLAGS=($flags -join [char]31)
    cargo build --offline --release --features distribution --locked --target-dir target\dist-build
    Copy-Item -LiteralPath 'target\dist-build\release\lilt.exe' -Destination (Join-Path $dest 'zhiyin.exe') -Force
    foreach($file in 'zhiyin.exe','zhiyin.DeviceHost.exe','zhiyin.Compatibility.exe'){
        $bytes=[IO.File]::ReadAllBytes((Join-Path $dest $file))
        $content=[Text.Encoding]::UTF8.GetString($bytes)
        foreach($privatePath in $HOME,$PWD.Path){
            if($content.Contains($privatePath,[StringComparison]::OrdinalIgnoreCase) -or
               $content.Contains($privatePath.Replace('\','/'),[StringComparison]::OrdinalIgnoreCase)){
                throw "Local path in $file"
            }
        }
    }
    if(!$BuildOnly){& .\tools\package-adaptive.ps1 -Source distribution -PublicPreview -CheckAdminImage}
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS=$beforeFlags
    $env:LILT_DEVICE_HOST=$beforeHost
    Pop-Location
}