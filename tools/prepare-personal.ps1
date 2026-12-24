#Requires -Version 7.0
# Optional English voice matching. Only the model, its notices and the CPU runtime
# are extracted. No recorded voices, example speakers, elevated operations or Python.
[CmdletBinding()]
param([switch]$Offline,[switch]$WithCallouts,[switch]$CalloutsOnly,[switch]$RuntimeOnly)
$ErrorActionPreference='Stop'
if ($RuntimeOnly -and ($WithCallouts -or $CalloutsOnly)) {throw 'RuntimeOnly excludes all optional models.'}
Set-StrictMode -Version Latest
$root=(Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$cache=(New-Item -ItemType Directory -Force -Path (Join-Path $root '.local\voice-pack')).FullName
$stage=(New-Item -ItemType Directory -Force -Path (Join-Path $cache 'staging')).FullName
$dest=(New-Item -ItemType Directory -Force -Path (Join-Path $root 'engine\personal')).FullName
$runtime='sherpa-onnx-v1.13.8-win-x64-shared-MD-Release-lib'
$model='sherpa-onnx-pocket-tts-int8-2026-01-26'
function Get-VoiceFiles([string]$Archive,[string]$Version,[string]$Hash,[string]$Prefix,[string[]]$Members) {
    $path=Join-Path $cache ($Archive+'.tar.bz2')
    if(!(Test-Path -LiteralPath $path) -or (Get-FileHash -LiteralPath $path).Hash -ne $Hash){
        if($Offline){throw "Missing verified archive $Archive"}
        $url="https://github.com/k2-fsa/sherpa-onnx/releases/download/$Version/$Archive.tar.bz2"
        Invoke-WebRequest -Uri $url -OutFile $path -MaximumRetryCount 2 -RetryIntervalSec 3
    }
    if((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $Hash){throw 'Voice archive checksum mismatch.'}
    $files=@($Members|ForEach-Object {$Prefix+$_})
    $tar=Join-Path ([Environment]::SystemDirectory) 'tar.exe'
    & $tar -xf $path -C $stage @files
    if($LASTEXITCODE -ne 0){throw 'Cannot extract voice engine members.'}
    foreach($file in $files){
        $entry=Get-Item -LiteralPath (Join-Path $stage $file)
        if($entry.Attributes -band [IO.FileAttributes]::ReparsePoint -or $entry.PSIsContainer){throw 'Unexpected archive member.'}
        $target=Join-Path $dest $entry.Name
        if(Test-Path -LiteralPath $target) {
            if((Get-FileHash -LiteralPath $target).Hash -eq (Get-FileHash -LiteralPath $entry.FullName).Hash){continue}
            throw "Existing file differs. Left untouched: $target"
        }
        Copy-Item -LiteralPath $entry.FullName -Destination $target
    }
}
Get-VoiceFiles $runtime 'v1.13.8' '3c43d1efba780d7ae7f5d64cae08803dcecf417109a5f593684e536f3cbd5cf1' "$runtime/lib/" @('onnxruntime.dll','onnxruntime_providers_shared.dll','sherpa-onnx-c-api.dll')
if ($RuntimeOnly) { Write-Host 'Voice runtime is ready. Model downloads were skipped.'; return }
if (!$CalloutsOnly) {
Get-VoiceFiles $model 'tts-models' 'f4da7c7bd465f7b91e89191487fe90504396a51d6f0bcf94d0787633e2657293' "$model/" @('LICENSE','README.md','lm_flow.int8.onnx','lm_main.int8.onnx','encoder.onnx','decoder.int8.onnx','text_conditioner.onnx','vocab.json','token_scores.json')
Write-Host 'Personal voice model prepared. This does not enable the preference.'
}
if ($WithCallouts -or $CalloutsOnly) {
    $dest=(New-Item -ItemType Directory -Force -Path (Join-Path $root 'engine\personal\mandarin')).FullName
    $zh='sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17'
    Get-VoiceFiles $zh 'asr-models' '7d1efa2138a65b0b488df37f8b89e3d91a60676e416f515b952358d83dfd347e' "$zh/" @('model.int8.onnx','tokens.txt','README.md','LICENSE')
    Write-Host 'Local Mandarin callout recognizer prepared. No voice samples extracted.'
}
