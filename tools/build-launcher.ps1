#Requires -Version 7.0
# Rebuild only the small native launcher around the pre-verified EXE payload.
[CmdletBinding()]
param()
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
Set-StrictMode -Version Latest
$project=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
Push-Location -LiteralPath $project
$oldFlags=$env:CARGO_ENCODED_RUSTFLAGS
$oldIndex=$env:ZHIYIN_BUNDLE_INDEX
$oldLocal=$env:LOCALAPPDATA
$work=$null
try{
    if(!$IsWindows -or ![Environment]::Is64BitProcess){throw 'Windows x64 required.'}
    $target='x86_64-pc-windows-msvc'
    $dir=Join-Path $project 'target\direct-payload'
    $env:ZHIYIN_BUNDLE_INDEX=Join-Path $dir 'payload.tsv'
    $meta=Get-Content -LiteralPath $env:ZHIYIN_BUNDLE_INDEX
    $header=$meta[0].Split([char]9)
    $payload=Join-Path $dir 'payload.deflate'
    $version=(Select-String -LiteralPath 'Cargo.toml' -Pattern '^version = "(\d+\.\d+\.\d+)"$'|Select-Object -First 1).Matches[0].Groups[1].Value
    if($header[0] -ne 'ZHIYIN1' -or $header[1] -ne $version -or
        (Get-Item -LiteralPath $payload).Length -ne [int64]$header[2] -or
        (Get-FileHash -LiteralPath $payload).Hash -cne $header[3]){throw 'Please regenerate the direct payload.'}
    $manifest=Join-Path $PSScriptRoot 'launcher\Cargo.toml'
    $flags=@('-C','target-feature=+crt-static',"--remap-path-prefix=$project=zhiyin","--remap-path-prefix=$HOME=builder")
    if($env:CARGO_HOME){$flags+="--remap-path-prefix=$env:CARGO_HOME=cargo"}
    $env:CARGO_ENCODED_RUSTFLAGS=$flags -join [char]31
    cargo build --manifest-path $manifest --offline --release --locked --target $target --target-dir target\launcher
    $stub=Join-Path $project "target\launcher\$target\release\zhiyin-launcher.exe"
    $bytes=[IO.File]::ReadAllBytes($stub)
    foreach($encoding in [Text.Encoding]::UTF8,[Text.Encoding]::Unicode){
        $raw=$encoding.GetString($bytes)
        foreach($privatePath in $HOME,$project){
            if($raw.Contains($privatePath,[StringComparison]::OrdinalIgnoreCase) -or $raw.Contains($privatePath.Replace('\','/'),[StringComparison]::OrdinalIgnoreCase)){
                throw 'Local path in launcher.'
            }
        }
    }
    $dest=Join-Path $project 'dist\windows'
    $temp=Join-Path $project '.local'
    foreach($folder in @((Join-Path $project 'dist'),$dest,$temp)){
        if((New-Item -ItemType Directory -Force -Path $folder).Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Unexpected link at $folder"}
    }
    $work=(New-Item -ItemType Directory -Path (Join-Path $temp ('direct-test-'+[guid]::NewGuid().ToString('N')))).FullName
    $file=Join-Path $work 'zhiyin.exe'
    $out=[IO.File]::Open($file,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
    try{
        $out.Write($bytes)
        $out.Write([Text.Encoding]::ASCII.GetBytes('Zhiyin.Package.1'))
        $inputFile=[IO.File]::OpenRead($payload)
        try{$inputFile.CopyTo($out,262144)}finally{$inputFile.Dispose()}
    }finally{$out.Dispose()}
    # This is the actual final EXE. Keep all diagnostics inside an isolated profile.
    $env:LOCALAPPDATA=(New-Item -ItemType Directory -Path (Join-Path $work '知音 测试用户')).FullName
    $fresh=(& $file --prepare-only | Out-String | ConvertFrom-Json)
    if($LASTEXITCODE -ne 0 -or $fresh.reused -or $fresh.captureStarted -or $fresh.version -ne $version){throw 'First launch validation failed.'}
    $image=Join-Path $env:LOCALAPPDATA ('zhiyin\Runtime\'+$fresh.cache)
    foreach($line in $meta[1..($meta.Count-1)]){
        $hash,$length,$packed,$relative=$line.Split([char]9)
        $entry=Get-Item -LiteralPath (Join-Path $image $relative)
        if($entry.Length -ne [long]$length -or (Get-FileHash -LiteralPath $entry.FullName).Hash -cne $hash){throw "Bad payload file: $relative"}
    }
    $warm=(& $file --prepare-only | Out-String | ConvertFrom-Json)
    if($LASTEXITCODE -ne 0 -or !$warm.reused -or $warm.cache -ne $fresh.cache){throw 'Cached launch validation failed.'}
    $route=(& $file --check-virtual | Out-String | ConvertFrom-Json)
    if($LASTEXITCODE -ne 0 -or !$route.enginePresent -or !$route.virtualOnly -or $route.captureStarted -or $route.defaultsChanged){
        throw 'Virtual device validation failed.'
    }
    if($route.recognitionReady -ne $false -or $route.defaultDownloadBytes -ne 190970585){
        throw 'A fresh EXE must offer the shared recognition model and contain no preinstalled model.'
    }
    $env:LOCALAPPDATA=$oldLocal
    $output=Join-Path $dest 'zhiyin.exe'
    foreach($path in @($output,($output+'.sha256'))){
        if((Test-Path -LiteralPath $path) -and ((Get-Item -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint)){throw "Unexpected link at $path"}
    }
    $digest=(Get-FileHash -LiteralPath $file).Hash.ToLowerInvariant()
    [IO.File]::Move($file,$output,$true)
    [IO.File]::WriteAllText(($output+'.sha256'),("$digest  zhiyin.exe"+[Environment]::NewLine),[Text.Encoding]::ASCII)
    [PSCustomObject]@{Standalone=$output;Version=$version;Sha256=$digest;Bytes=(Get-Item $output).Length;Expanded=$fresh.bytes;
        Files=$meta.Count-1;Reused=$warm.reused;Engine=$route.enginePresent;CaptureStarted=$route.captureStarted}
}finally{
    $env:LOCALAPPDATA=$oldLocal
    $env:ZHIYIN_BUNDLE_INDEX=$oldIndex
    $env:CARGO_ENCODED_RUSTFLAGS=$oldFlags
    if($work -and (Test-Path -LiteralPath $work -PathType Container)){
        $resolved=(Resolve-Path -LiteralPath $work).Path
        if($resolved -eq $work -and (Split-Path -Parent $resolved) -eq (Join-Path $project '.local') -and
           (Split-Path -Leaf $resolved) -match '^direct-test-[a-f0-9]{32}$' -and
           !((Get-Item -LiteralPath $resolved).Attributes -band [IO.FileAttributes]::ReparsePoint)){
            Remove-Item -LiteralPath $resolved -Force -Recurse
        }
    }
    Pop-Location
}
