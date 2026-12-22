#Requires -Version 7.0
# Default: read-only. The explicit -Restore operation must be launched
# in a fresh elevated shell by the original console user. No self-elevation.
[CmdletBinding(PositionalBinding=$false)]
param(
    [switch]$Restore,
    [ValidatePattern('\A[a-f0-9]{32}\z')][string]$Run
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64' -or
    [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') { throw 'Native Windows x64 PowerShell 7 required.' }
if ('Lilt.Deployment.RegistryTransaction' -as [type] -or 'LiltTrialAudioState' -as [type]) {
    throw 'Run this script in its own pwsh -NoProfile process.'
}
$identity=[Security.Principal.WindowsIdentity]::GetCurrent()
try {
    $who=$identity.User.Value
    $isAdmin=[Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
} finally { $identity.Dispose() }
if ($Restore -and !$isAdmin) { throw 'Open PowerShell 7 as administrator under the same user before requesting -Restore.' }
$env:PSModulePath="$PSHOME\Modules;$([Environment]::SystemDirectory)\WindowsPowerShell\v1.0\Modules"
$reviewed=@{
    'HaloDevice.ps1'='5DE81D3F8D8A4148311EF0B1E407FD966CFF8558393DBEB57B945A711894BFFF'
    '..\TrialAudioState.cs'='7278E8EE12778B176854B41974317BBB757B228ABA1A0AE5F24C819F16521846'
    'HaloRestore.cs'='EA7A605DD9A508F8560CB1632FC50077D435DF6CE66780A155F0E53F2B9403CA'
    'HaloWave.cs'='F13DD02B121C58D184977DBF3F20CC7A4B8E94369BE7DD2ACF93CAA5FCF37725'
    'CapturePlan.cs'='472E98ABEE009B11567152F74595E24FDC793DE651207DE795F0514C74F73462'
    'RegistryTransaction.cs'='315CA938EEB997A6BD5981A787941BAB5DE06DB6A7B6826071148E78E1E4C02C'
    'TrialJournal.cs'='77AD362625B399B6389000FAD534A96F60B278E8C09D6BF1ACF90CD3F524FE9A'
}
function Read-VerifiedSource([string]$File) {
    $text=[IO.File]::ReadAllText((Join-Path $PSScriptRoot $File)).Replace([string][char]13+[char]10,[string][char]10)
    if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($text))) -cne $reviewed[$File]) {
        throw "Source changed: $File"
    }
    $text
}
function Write-ProgressLine([string]$Message) { Write-Host $Message }
Add-Type -TypeDefinition (Read-VerifiedSource '..\TrialAudioState.cs')
# Compile from the exact bytes checked above, with no path re-open.
$policy=Read-VerifiedSource 'CapturePlan.cs'
$hive=Read-VerifiedSource 'RegistryTransaction.cs'
$journal=Read-VerifiedSource 'TrialJournal.cs'
$waveCode=Read-VerifiedSource 'HaloWave.cs'
$restoreCode=Read-VerifiedSource 'HaloRestore.cs'
$ns='namespace Lilt.Deployment'
Add-Type -TypeDefinition ("using System.Collections.Generic; using System.Text.RegularExpressions; using System.Linq;"+[Environment]::NewLine+
    $hive+[Environment]::NewLine+$policy.Substring($policy.IndexOf($ns))+[Environment]::NewLine+
    $journal.Substring($journal.IndexOf($ns))+[Environment]::NewLine+$waveCode.Substring($waveCode.IndexOf($ns))+[Environment]::NewLine+
    $restoreCode.Substring($restoreCode.IndexOf($ns)))
. ([scriptblock]::Create((Read-VerifiedSource 'HaloDevice.ps1')))

if (![Lilt.Deployment.RegistryTransaction]::IsConsoleOwner($who,[Diagnostics.Process]::GetCurrentProcess().SessionId)) {
    throw 'The active local console owner is required.'
}
function Assert-PlainHaloPath([string]$Path) {
    $item=Get-Item -LiteralPath $Path -Force
    if ($item.LinkType -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Unexpected link in the trial paths.'
    }
}
# A local receipt identifies the candidate, never supplies a command or path.
# The independent machine registration, native effects, signer, protected
# image and one-to-one PnP relationship must all match as well.
$folder=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\.local\hfp-trials'))
Assert-PlainHaloPath $folder
$candidates=@(foreach ($dir in (Get-ChildItem -LiteralPath $folder -Directory)) {
    if ($dir.Name -cnotmatch '\A[0-9a-f]{32}\z' -or ($Run -and $dir.Name -cne $Run) -or
        $dir.LinkType -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
    $work=$dir.FullName
    if (![IO.File]::Exists("$work\passed") -or [IO.File]::Exists("$work\failed")) { continue }
    foreach ($leaf in 'trial.json','status.log','passed') { Assert-PlainHaloPath "$work\$leaf" }
    $meta=Get-Content -LiteralPath "$work\trial.json" -Raw -Encoding utf8 | ConvertFrom-Json -AsHashtable
    $lines=@(Get-Content -LiteralPath "$work\status.log" -Encoding utf8)
    if ($meta.Run -cne $dir.Name -or $meta.RefreshHalo -isnot [bool] -or !$meta.RefreshHalo -or
        $meta.Hash -cnotmatch '\A[A-F0-9]{64}\z' -or $meta.Thumb -cnotmatch '\A[A-F0-9]{40}\z' -or
        $meta.Guid -cnotmatch '\A[0-9a-f-]{36}\z' -or $lines[-1] -cne 'TRANSACTION_END 0' -or
        $lines -cnotcontains 'HALO_WAVE_MIC_ONLY_WITH_MICROSOFT_PROXY' -or
        $lines -cnotcontains 'TEMPORARY_ROOT_REMOVED' -or $lines -cnotcontains 'SIX_DEFAULTS_UNCHANGED' -or
        $lines -cnotcontains 'LIVE_VERIFIED_NATIVE_FX_AND_SIX_ROLES_UNCHANGED') { throw 'The successful test receipt is incomplete.' }
    $meta
})
if ($candidates.Count -ne 1) { throw 'Expected one successful local Halo receipt. If necessary, select its exact -Run identifier.' }
$receipt=$candidates[0]
$id='{0.0.1.00000000}.'+[guid]::ParseExact($receipt.Guid,'D').ToString('B')
$base=[Environment]::GetFolderPath('ProgramFiles')
$top=Join-Path $base 'Lilt'
$dir=Join-Path $top 'Audio'
$library=Join-Path $dir 'LiltCaptureUniversal.dll'
function Assert-LocalTrialImage {
    foreach ($file in @($base,$top,$dir,$library)) {
        Assert-PlainHaloPath $file
        [Lilt.Deployment.RegistryTransaction]::RequireProtected((Get-Acl -LiteralPath $file).Sddl,$true)
    }
    if ((Get-FileHash -LiteralPath $library -Algorithm SHA256).Hash -cne $receipt.Hash) { throw 'Installed image changed.' }
    $signer=[Security.Cryptography.X509Certificates.X509Certificate]::CreateFromSignedFile($library)
    try {
        if ($signer.GetCertHashString() -cne $receipt.Thumb) { throw 'Unexpected trial signer.' }
    } finally { $signer.Dispose() }
}
function Read-HaloInstallState {
    [Lilt.Deployment.HaloRestore]::Inspect($read,$wave,$who,$library,$receipt.Hash)
}
function Assert-HaloUnchanged {
    $now=Get-HaloPair $wave
    Assert-SameHaloPair $pair $now
    Assert-HaloPairIdle $now
    if (([LiltTrialAudioState]::ReadRoleIds() -join '|') -ne $defaults -or (Read-HaloPlaybackFx $now) -cne $playback) {
        throw 'A default role or playback configuration changed. No further action taken.'
    }
}
$read=[Lilt.Deployment.RegistryTransaction]::new($false)
try {
    $wave=[Lilt.Deployment.HaloWave]::Resolve($read,$id)
    $state=Read-HaloInstallState
    $pair=Get-HaloPair $wave
    $roles=[LiltTrialAudioState]::ReadRoleIds()
    if ($roles.Count -ne 6) { throw 'All six Windows default roles must be available.' }
    $defaults=$roles -join '|'
    $playback=Read-HaloPlaybackFx $pair
    $present=Test-Path -LiteralPath $library -PathType Leaf
    if ($present -or $state -eq 'Installed') { Assert-LocalTrialImage }
    $idle=$true
    try { Assert-HaloPairIdle $pair } catch { if ($Restore) { throw }; $idle=$false }
    if (!$Restore) {
        [pscustomobject]@{
            Device='花再 Halo Soundbar Hands-Free'; Mode='ReadOnly'; State=$state
            HaloIdle=$idle; VerifiedTrialImage=$present; NativeProxy=$true; DefaultRoles=$roles.Count
            Next=if (!$idle) {'WaitForIdle'} elseif ($state -eq 'Installed') {'WouldDetachAndRefreshHaloOnly'}
                 elseif ($present) {'WouldRemoveDetachedTrialImage'} else {'NothingToRemove'}
        }
        return
    }
    if ($state -eq 'Detached' -and !$present) { Write-Host 'The original Halo configuration is already in place.'; return }
    Assert-HaloUnchanged
    if ($state -eq 'Installed') {
        Assert-LocalTrialImage
        $w=[Lilt.Deployment.RegistryTransaction]::OpenWaveJournal($wave)
        try {
            $h=[Lilt.Deployment.RegistryTransaction]::OpenHaloJournal($id)
            try { [Lilt.Deployment.HaloRestore]::Detach($w,$h,$wave,$who,$library,$receipt.Hash) }
            finally { $h.Dispose() }
        } finally { $w.Dispose() }
        if ((Read-HaloInstallState) -ne 'Detached') { throw 'Unexpected registration after detach. Image retained.' }
        try { Restart-HaloWave $wave $pair }
        catch { throw "The binding was removed, but the Halo device could not refresh. The image was kept. Recheck after a normal reboot. $($_.Exception.Message)" }
    }
    Assert-HaloUnchanged
    if ((Read-HaloInstallState) -ne 'Detached') { throw 'Detached configuration changed. Image retained.' }
    Assert-LocalTrialImage
    # No recursive removal, service interruption, delayed delete or process termination.
    try { [IO.File]::Delete($library) }
    catch {
        Write-Warning 'Registration removed. The trial DLL could not be deleted. After a normal reboot, preview again before retrying -Restore.'
        throw
    }
    foreach ($path in @($dir,$top)) {
        Assert-PlainHaloPath $path
        if (@(Get-ChildItem -LiteralPath $path -Force).Count -eq 0) { [IO.Directory]::Delete($path,$false) }
    }
    Assert-HaloUnchanged
    if ((Read-HaloInstallState) -ne 'Detached' -or (Test-Path -LiteralPath $library)) { throw 'Final verification failed.' }
    Write-Host 'Restored the Halo microphone, removed the trial file and verified playback and six default roles.'
} finally { $read.Dispose() }
