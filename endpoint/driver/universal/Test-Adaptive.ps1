#Requires -Version 7.0
# Pure in-memory mock. This does not compile a Windows registry backend.
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$classes=@('CapturePlan','TrialJournal','HaloWave','InventoryReader','Adaptive','AdapterTests') | ForEach-Object {Join-Path $PSScriptRoot ($_.ToString()+'.cs')}
Add-Type -Path $classes
[Lilt.Deployment.AdapterTests]::Run()
