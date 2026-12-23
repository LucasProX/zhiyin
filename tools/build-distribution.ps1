#Requires -Version 7.0
# Build only the virtual microphone desktop client. -PreviewOnly remains
# accepted for existing build commands. No driver or helper is built here.
[CmdletBinding()]
param([switch]$BuildOnly,[switch]$PreviewOnly,[ValidateSet('Exe','Msi')][string]$Format='Exe')
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
Set-StrictMode -Version Latest
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
$beforeHost=$env:LILT_DEVICE_HOST
$beforeFlags=$env:CARGO_ENCODED_RUSTFLAGS
try {
    if(!$IsWindows -or ![Environment]::Is64BitProcess){throw 'Windows x64 required.'}
    $env:LILT_DEVICE_HOST=$null
    $flags=@("--remap-path-prefix=$($PWD.Path)=zhiyin","--remap-path-prefix=$HOME=builder")
    if($env:CARGO_HOME){$flags+="--remap-path-prefix=$env:CARGO_HOME=cargo"}
    $env:CARGO_ENCODED_RUSTFLAGS=($flags -join [char]31)
    cargo build --offline --release --features distribution --locked --target-dir target\dist-build
    $binary=(Resolve-Path -LiteralPath 'target\dist-build\release\lilt.exe').Path
    $content=[Text.Encoding]::UTF8.GetString([IO.File]::ReadAllBytes($binary))
    foreach($privatePath in $HOME,$PWD.Path){
        if($content.Contains($privatePath,[StringComparison]::OrdinalIgnoreCase) -or
           $content.Contains($privatePath.Replace('\','/'),[StringComparison]::OrdinalIgnoreCase)){
            throw 'Local path in zhiyin.exe'
        }
    }
    $target=Get-Item -LiteralPath 'target'
    if($target.Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Unexpected link at target.'}
    $dest=New-Item -ItemType Directory -Path (Join-Path $target.FullName 'distribution') -Force
    if($dest.Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Unexpected link at distribution.'}
    # Preserve earlier build products outside the virtual-only staging folder.
    $backup=$null
    foreach($name in 'Lilt.exe','Lilt.Compatibility.exe','Lilt.DeviceHost.exe','zhiyin.Compatibility.exe','zhiyin.DeviceHost.exe'){
        $old=Join-Path $dest.FullName $name
        if(!(Test-Path -LiteralPath $old -PathType Leaf)){continue}
        $item=Get-Item -LiteralPath $old
        if(($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
           (Resolve-Path -LiteralPath $old).Path -ne $old){throw "Unexpected link at $old"}
        if(!$backup){
            $backup=New-Item -ItemType Directory -Path (Join-Path $target.FullName ('earlier-build-'+[guid]::NewGuid().ToString('N')))
        }
        Move-Item -LiteralPath $old -Destination (Join-Path $backup.FullName $name)
    }
    $out=Join-Path $dest.FullName 'zhiyin.exe'
    if((Test-Path -LiteralPath $out) -and ((Get-Item -LiteralPath $out).Attributes -band [IO.FileAttributes]::ReparsePoint)){
        throw 'Refusing to replace a linked executable.'
    }
    Copy-Item -LiteralPath $binary -Destination $out -Force
    # Record the exact cargo output outside the MSI staging directory. An
    # optimized Rust binary may not retain a CLI flag as an ASCII string.
    $stamp=Join-Path $target.FullName 'dist-build\virtual-client.sha256'
    if((Test-Path -LiteralPath $stamp) -and ((Get-Item -LiteralPath $stamp).Attributes -band [IO.FileAttributes]::ReparsePoint)){
        throw 'Refusing to replace a linked build stamp.'
    }
    [IO.File]::WriteAllText($stamp,(Get-FileHash -LiteralPath $binary).Hash,[Text.Encoding]::ASCII)
    Write-Host "Virtual microphone client ready at $out"
    if(!$BuildOnly){& .\tools\package-adaptive.ps1 -Source distribution -PublicPreview -CheckAdminImage -Format $Format}
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS=$beforeFlags
    $env:LILT_DEVICE_HOST=$beforeHost
    Pop-Location
}
