# Run in a Windows x64 Rust MSVC developer shell, with PowerShell 7.
[CmdletBinding()]
param([switch]$SkipZip, [switch]$VerifyEngine)
$ErrorActionPreference = 'Stop'
$project = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $project
try {
    if ($VerifyEngine -or !(Test-Path -LiteralPath 'engine\ggml-small-q5_1.bin')) {
        & (Join-Path $PSScriptRoot 'prepare-speech.ps1')
    }
    & cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'Rust compilation failed' }
    $folder = Join-Path $project 'dist\Lilt'
    $models = Join-Path $folder 'engine'
    New-Item -Path $models -ItemType Directory -Force | Out-Null
    Copy-Item -LiteralPath 'target\release\lilt.exe' -Destination (Join-Path $folder 'Lilt.exe') -Force
    Copy-Item -LiteralPath 'notes\使用说明.txt' -Destination $folder -Force
    Get-ChildItem -LiteralPath 'engine' -File | Where-Object {
        $_.Name -in @('whisper-cli.exe','whisper.dll','LICENSE-SPEECH.txt','ggml-silero-v6.2.0.bin','ggml-small-q5_1.bin') -or $_.Name -like 'ggml*.dll'
    } | Copy-Item -Destination $models -Force
    foreach ($item in @('whisper-cli.exe','whisper.dll','ggml.dll','ggml-small-q5_1.bin','ggml-silero-v6.2.0.bin')) {
        if (!(Test-Path -LiteralPath (Join-Path $models $item))) {throw "Missing engine file $item"}
    }
    & (Join-Path $PSScriptRoot 'write-rust-notices.ps1') -Folder $folder
    if (!$SkipZip) {
        $zip = Join-Path $project 'dist\Lilt-0.2.0-Windows-x64.zip'
        Compress-Archive -LiteralPath $folder -DestinationPath $zip -CompressionLevel Fastest -Force
        Get-FileHash -Algorithm SHA256 -LiteralPath $zip | Format-List
    }
    Get-Item -LiteralPath (Join-Path $folder 'Lilt.exe') | Select-Object FullName,Length
} finally { Pop-Location }
