#Requires -Version 7.0
# No driver staging, key injection, live recording, desktop automation or playback.
[CmdletBinding()]
param([switch]$CheckDevice)
$ErrorActionPreference = 'Stop'
$project=Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $project
$previousLab=$env:LILT_RUN_DSP_LAB
$previousDevice=$env:LILT_Y360_INIT_ONLY
$previousSection=$env:LILT_LAB_SECTION
try {
    if (Test-Path -LiteralPath '.local\env.ps1') { . .\.local\env.ps1 }
    $folder=New-Item -ItemType Directory -Force -Path '.local\endpoint-qa'
    $log=Join-Path $folder.FullName 'last-run.log'
    "Lilt Star Y360   $([DateTimeOffset]::Now.ToString('o'))" | Set-Content -LiteralPath $log
    function Invoke-LiltCheck([string]$Tool, [string[]]$Parameters) {
        ">>> $Tool $($Parameters -join ' ')" | Tee-Object -FilePath $log -Append
        & $Tool @Parameters 2>&1 | ForEach-Object { $_.ToString() } | Tee-Object -FilePath $log -Append
        if ($LASTEXITCODE -ne 0) { throw "$Tool failed ($LASTEXITCODE). See $log" }
    }
    $env:LILT_LAB_SECTION=$null
    $shared=@('--release','--offline','--locked')
    $apo=$shared+@('--manifest-path','endpoint/apo/Cargo.toml','--target-dir','.local/efx-target')
    $pilot=$shared+@('--features','star-pilot','--target-dir','.local/star-target')
    Invoke-LiltCheck 'cargo' (@('test')+$shared+@('--manifest-path','endpoint/core/Cargo.toml','--target-dir','.local/core-target'))
    Invoke-LiltCheck 'cargo' (@('test')+$apo+@('--lib'))
    Invoke-LiltCheck 'cargo' (@('build')+$apo+@('--lib','--examples','--features','lab-host'))
    Invoke-LiltCheck '.\.local\efx-target\release\examples\factory.exe' @()
    Invoke-LiltCheck '.\.local\efx-target\release\examples\stream_host.exe' @('--check')
    Invoke-LiltCheck 'cargo' (@('test')+$pilot+@('--','--test-threads=1'))
    $env:LILT_RUN_DSP_LAB='1'
    Invoke-LiltCheck 'cargo' (@('test')+$pilot+@('endpoint_lab::','--','--ignored','--test-threads=1','--nocapture'))
    if ($CheckDevice) {
        $env:LILT_Y360_INIT_ONLY='1'
        Invoke-LiltCheck 'cargo' (@('test')+$pilot+@('endpoint_raw::tests::initialize_both_without_start','--','--exact','--ignored','--nocapture'))
    }
    $wav = Join-Path $folder.FullName 'verified-english.wav'
    if (!(Test-Path -LiteralPath $wav) -or (Get-Item -LiteralPath $wav).Length -lt 48000) {throw 'Expected a verified sample WAV.'}
    "PASS   $wav   SHA256 $((Get-FileHash -LiteralPath $wav).Hash)" | Tee-Object -FilePath $log -Append
} finally {
    $env:LILT_RUN_DSP_LAB=$previousLab
    $env:LILT_Y360_INIT_ONLY=$previousDevice
    $env:LILT_LAB_SECTION=$previousSection
    Pop-Location
}
