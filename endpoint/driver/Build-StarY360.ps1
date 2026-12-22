#Requires -Version 7.0
# Creates private, unsigned WDK verification inputs only. Never installs or signs.
[CmdletBinding()]
param()
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$project = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$pilot = & "$PSScriptRoot\Inspect-StarY360.ps1"
if (-not $pilot.HardwareMatch) { throw 'Hardware mismatch.' }
$owner = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
if ($owner -notmatch '^S-1-5-21-\d+-\d+-\d+-\d+$') { throw 'A desktop user SID is required.' }
$kit = & "$project\tools\prepare-endpoint-wdk.ps1"
$manifest = "$project\endpoint\apo\Cargo.toml"
$target = "$project\.local\y360-apo-target"
$location = "$project\.local\y360-candidates"
foreach ($dir in @($target,$location)) {
    $d = New-Item -ItemType Directory -Force -Path $dir
    if ($d.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Unexpected link at $dir." }
}
$folder = Join-Path $location ('unsigned-' + [guid]::NewGuid().ToString('N'))
$priorKs = $env:LILT_CAPTURE_KS
$priorOwner = $env:LILT_CAPTURE_OWNER
Push-Location -LiteralPath $project
try {
    $env:LILT_CAPTURE_KS = $pilot.KsInstance
    $env:LILT_CAPTURE_OWNER = $owner
    $common = @('--offline','--locked','--release','--no-default-features','--target-dir',$target,'--manifest-path',$manifest)
    & cargo build @common --lib | Out-Host
    if ($LASTEXITCODE) { throw 'Device-only DLL compilation failed.' }
    & cargo run @common --example factory -- $pilot.CaptureId | Out-Host
    if ($LASTEXITCODE) { throw 'APO COM class factory check failed.' }
} finally {
    $env:LILT_CAPTURE_KS = $priorKs
    $env:LILT_CAPTURE_OWNER = $priorOwner
    Pop-Location
}
$dll = "$target\release\lilt_capture_apo.dll"
$bytes = [IO.File]::ReadAllBytes($dll)
$ascii = [Text.Encoding]::ASCII.GetString($bytes)
if (-not $ascii.Contains($pilot.KsInstance) -or $ascii.Contains($pilot.CaptureId) -or -not $ascii.Contains($owner) -or $ascii.Contains('LILT_LAB_SECTION')) {
    throw 'DLL must be bound to this USB interface and user, with no test-host route.'
}
$inf = Import-PowerShellDataFile -LiteralPath "$PSScriptRoot\StarY360Scope.psd1"
foreach ($kind in $inf.Keys) {
    $part = Join-Path $folder $kind
    $null = New-Item -ItemType Directory -Path $part
    # Canonical CRLF and no BOM for the reviewed ASCII INF files. Refuse any
    # broadening of hardware IDs, pins or effects without a new scope review.
    $name = $inf[$kind].file
    $source = [IO.File]::ReadAllText((Join-Path $PSScriptRoot $name))
    if ($source -match '[^\x00-\x7f]') { throw 'Expected an ASCII INF.' }
    $output = Join-Path $part $name
    [IO.File]::WriteAllText($output, ($source -replace "\r?\n",[Environment]::NewLine), [Text.Encoding]::ASCII)
    if ((Get-FileHash -LiteralPath $output).Hash -ne $inf[$kind].sha) { throw "Review changed device scope or registration metadata in $name." }
    if ($kind -eq 'component') { Copy-Item -LiteralPath $dll -Destination "$part\lilt_capture_mfx_2.dll" }
    & $kit.InfVerif /h /v $output | Out-Host
    if ($LASTEXITCODE) { throw "InfVerif failed for $name." }
    & $kit.Inf2Cat "/driver:$part" /os:10_GE_X64 | Out-Host
    if ($LASTEXITCODE) { throw "Inf2Cat failed for $name." }
    $cat = [IO.Path]::ChangeExtension($output,'.cat')
    if (-not (Test-Path -LiteralPath $cat)) { throw "Missing catalog for $name." }
}
$files = @(Get-ChildItem -LiteralPath $folder -Recurse -File | ForEach-Object {
    [pscustomobject]@{ Path=[IO.Path]::GetRelativePath($folder,$_.FullName); SHA256=(Get-FileHash -LiteralPath $_.FullName).Hash }
})
if ($files.Count -ne 5) { throw 'Unexpected catalog package contents.' }
[pscustomobject]@{
    Status='UNSIGNED. Private verification only. No driver was installed.'
    Wdk=$kit.Version; Files=$files; Profile='Star Y360 non-RAW MFX'; Target='Windows 11 x64 26100'
} | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$folder\Verification.json" -Encoding utf8NoBOM
[pscustomobject]@{Folder=$folder; Wdk=$kit.Version; Signed=$false; Files=$files.Count; Installed=$false}
