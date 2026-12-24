# Build-time only. End users run the bundled app without installing these tools.
[CmdletBinding()]
param([switch]$RuntimeOnly)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$engine = Join-Path $root 'engine'
$stage = Join-Path $engine ('.prepare-' + [Guid]::NewGuid().ToString('N'))
New-Item -Path $stage -ItemType Directory -Force | Out-Null

function Get-VerifiedSpeechFile {
    param([string]$Name, [string]$Uri, [string]$Sha256)
    $file = Join-Path $stage $Name
    $existing = Join-Path $engine $Name
    if ((Test-Path -LiteralPath $existing -PathType Leaf) -and
        (Get-FileHash -LiteralPath $existing -Algorithm SHA256).Hash -eq $Sha256) {
        return
    }
    Write-Host "Downloading $Name"
    & curl.exe --proto '=https' --proto-redir '=https' --fail --silent --show-error --location --retry 3 --max-time 900 --output $file $Uri
    if ($LASTEXITCODE -ne 0 -or (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $Sha256) {
        throw "Download failed or checksum mismatch for $Name."
    }
}

try {
    Get-VerifiedSpeechFile 'whisper-bin-x64.zip' 'https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip' 'ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b'
    if (!$RuntimeOnly) {
        Get-VerifiedSpeechFile 'ggml-small-q5_1.bin' 'https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q5_1.bin' 'ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb'
        Get-VerifiedSpeechFile 'ggml-silero-v6.2.0.bin' 'https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin' '2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987'
    }
    $zip = Join-Path $stage 'whisper-bin-x64.zip'
    if (-not (Test-Path -LiteralPath $zip)) { $zip = Join-Path $engine 'whisper-bin-x64.zip' }
    Expand-Archive -LiteralPath $zip -DestinationPath $stage
    $release = Join-Path $stage 'Release'
    Get-ChildItem -LiteralPath $release -File | Where-Object {
        $_.Name -in @('whisper-cli.exe', 'whisper.dll') -or $_.Name -like 'ggml*.dll'
    } | Copy-Item -Destination $engine -Force
    Get-ChildItem -LiteralPath $stage -File -Filter '*.bin' | Copy-Item -Destination $engine -Force
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE-SPEECH.txt') -Destination $engine -Force
    & (Join-Path $engine 'whisper-cli.exe') --version
    if ($LASTEXITCODE -ne 0) { throw 'The offline engine did not start.' }
    Write-Host 'Speech runtime is ready.'
}
finally {
    $resolved = (Resolve-Path -LiteralPath $stage).Path
    if ((Split-Path -Parent $resolved) -eq (Resolve-Path -LiteralPath $engine).Path -and
        (Split-Path -Leaf $resolved) -match '^\.prepare-[0-9a-f]{32}$') {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
