#Requires -Version 7.0
# Local preview distribution only. The pinned device DLL stays in .local.
[CmdletBinding()]
param()
$ErrorActionPreference='Stop'
$project=Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $project
try {
    if (Test-Path -LiteralPath '.local\env.ps1') { . .\.local\env.ps1 }
    $qa=Join-Path $project '.local\endpoint-qa'
    $wave=Join-Path $qa 'verified-english.wav'
    $digest=(Get-FileHash -LiteralPath $wave -Algorithm SHA256).Hash
    if (-not (Select-String -LiteralPath "$qa\last-run.log" -Pattern "^PASS .*SHA256 $digest$" -Quiet)) {
        throw 'Run tools/test-endpoint.ps1 first. A verified sample is required.'
    }
    & cargo build --offline --locked --release --features star-pilot --target-dir .local/star-target
    if ($LASTEXITCODE) {throw 'The Star Y360 build failed.'}
    $dir=Join-Path $project 'dist\StarY360-Lab'
    $eng=Join-Path $dir 'engine'
    $exe=Join-Path $dir 'Lilt-StarY360.exe'
    foreach ($path in @($dir,$eng)) {
        $item=New-Item -ItemType Directory -Path $path -Force
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {throw "Unexpected link at $path"}
    }
    Copy-Item -LiteralPath '.local\star-target\release\lilt.exe' -Destination $exe -Force
    Copy-Item -LiteralPath 'notes\StarY360-测试版.txt' -Destination "$dir\使用说明.txt" -Force
    Copy-Item -LiteralPath $wave -Destination "$dir\英文回读.wav" -Force
    & (Join-Path $PSScriptRoot 'write-rust-notices.ps1') -Folder $dir -Pilot
    Get-ChildItem -LiteralPath engine -File | Where-Object {
        $_.Name -in @('whisper-cli.exe','whisper.dll','LICENSE-SPEECH.txt','ggml-silero-v6.2.0.bin','ggml-small-q5_1.bin') -or $_.Name -like 'ggml*.dll'
    } | Copy-Item -Destination $eng -Force
    if (Get-ChildItem $dir -Recurse -File | Where-Object { $_.Extension -in @('.inf','.cat','.sys') -or $_.Name -like 'lilt_capture_*.dll' }) {
        throw 'The app directory must never contain driver artifacts.'
    }
    # No window or microphone. Exercise the files adjacent to the packaged EXE.
    $check=& $exe --check-star-y360 | ConvertFrom-Json
    if (!$check.enginePresent -or $check.captureStarted -or $check.graphVerified -or
        $check.sampleTranslation -notmatch 'left' -or $check.sampleTranslation -notmatch 'two') {
        throw 'Packaged offline translation/synthesis failed.'
    }
    $check | ConvertTo-Json | Set-Content -LiteralPath "$qa\app-check.json" -Encoding utf8NoBOM
    $check
    Get-FileHash -LiteralPath $exe -Algorithm SHA256
} finally { Pop-Location }
