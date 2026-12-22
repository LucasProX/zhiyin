#Requires -Version 7.0
# Workspace builds, anonymous synthetic fixtures and read-only inventories only.
# Do not start the UI, open an audio client, provision a device or publish files.
[CmdletBinding()]
param([switch]$SkipSpeech, [switch]$Regression, [ValidateSet('universal','halo','verification')][string]$OutputFolder='universal')
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    if (Test-Path -LiteralPath '.\.local\env.ps1') { . .\.local\env.ps1 }
    $flags = @('--release','--locked','--offline')
    $serial = @('--','--test-threads=1')
    $apo = @('--manifest-path','endpoint/apo/Cargo.toml','--target-dir','.local/universal-apo')
    $profile = @('--features','universal')
    function Invoke-LiltCargo {
        & cargo @args
        if ($LASTEXITCODE -ne 0) { throw "Cargo failed (exit $LASTEXITCODE)." }
    }
    Invoke-LiltCargo test @flags @profile @serial
    if (!$SkipSpeech) {
        foreach ($fixture in @('universal_two_mics_offline_translation','halo_and_pilot_offline_translation')) {
            Invoke-LiltCargo test @flags @profile "endpoint::universal_tests::$fixture" '--' --exact --ignored --nocapture --test-threads=1
        }
    }
    Invoke-LiltCargo test @flags --manifest-path endpoint/core/Cargo.toml @serial
    Invoke-LiltCargo test @flags @apo @profile --lib @serial
    if ($Regression) {
        Invoke-LiltCargo test @flags --features star-pilot @serial
        Invoke-LiltCargo test @flags @serial
        Invoke-LiltCargo test @flags @apo --lib @serial
        Invoke-LiltCargo test @flags @apo --lib --features lab-host @serial
    }
    Invoke-LiltCargo build @flags @apo @profile --lib --example factory
    $folder = '.\endpoint\driver\universal'
    & pwsh -NoProfile -File "$folder\Test-CapturePlan.ps1"
    if ($LASTEXITCODE -ne 0) { throw 'The deployment simulation failed.' }
    $plan = & "$folder\Set-LiltCapture.ps1" -Json | ConvertFrom-Json
    @($plan) | Select-Object Name, Status, Reason | Format-Table | Out-Host
    $factoryArgs = @()
    $prior = & "$folder\Set-LiltCapture.ps1" -Restore -Json | ConvertFrom-Json
    if (@($prior | Where-Object { $_ }).Count -eq 0) {
        $factoryArgs += '--expect-unbound'
    } else {
        # Test the current user's verified bindings, while leaving stale or
        # foreign bindings alone. The host only performs COM discovery.
        $factoryArgs += @($plan | Where-Object { $_.Status -eq 'Bound' } | ForEach-Object { $_.EndpointId })
    }
    & '.\.local\universal-apo\release\examples\factory.exe' @factoryArgs
    if ($LASTEXITCODE -ne 0) { throw 'The local COM host failed.' }
    Invoke-LiltCargo build @flags @profile
    $dest = New-Item -ItemType Directory -Path (Join-Path 'target' $OutputFolder) -Force
    $exe = Join-Path $dest.FullName 'Lilt.exe'
    if (Get-Process -Name 'Lilt' -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }) {
        throw 'The requested executable is running. Use the other output folder.'
    }
    Copy-Item -LiteralPath '.\target\release\lilt.exe' -Destination $exe -Force
    $report = & $exe --check-inputs | Out-String | ConvertFrom-Json
    if (!$report -or $report.captureStarted -or $report.graphVerified -or $report.defaultsChanged) {
        throw 'Unexpected inventory response.'
    }
    if (!$SkipSpeech -and !$report.enginePresent) { throw 'The application cannot find its offline engine.' }
    $report.inventory.inputs | Format-Table name,status,attached | Out-Host
    Write-Host "PASS  $exe"
    Write-Host 'No live audio, setup, system restart or publication was requested.'
} finally {
    Pop-Location
}
