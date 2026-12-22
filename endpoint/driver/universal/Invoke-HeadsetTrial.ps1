#Requires -Version 7.0
# One local x64 capture endpoint. Optional, explicitly authorized HFP instance
# refresh. May undo Windows' automatic switch of the two communications
# roles when specifically requested. No service or shared-interface edits.
[CmdletBinding(PositionalBinding=$false,DefaultParameterSetName='Inspect')]
param(
    [Parameter(ParameterSetName='Inspect')][switch]$Inspect,
    [Parameter(Mandatory,ParameterSetName='Install')][ValidatePattern('\A[0-9a-f]{32}\z')][string]$Run,
    [Parameter(Mandatory,ParameterSetName='Install')][ValidatePattern('\A[0-9a-f]{40}\z')][string]$Thumb,
    [Parameter(Mandatory,ParameterSetName='Install')][ValidatePattern('\A[0-9A-F]{64}\z')][string]$Baseline,
    [Parameter(Mandatory,ParameterSetName='Install')][ValidatePattern('\A[0-9A-F]{64}\z')][string]$Protected,
    [Parameter(ParameterSetName='Install')][ValidatePattern('\A[a-f0-9]{32}\z')][string]$ArchiveTrial,
    [Parameter(ParameterSetName='Install')][switch]$ReuseSignedImage,
    [Parameter(ParameterSetName='Install')][ValidatePattern('\A[a-f0-9]{32}\z')][string]$SignRun,
    [Parameter(ParameterSetName='Install')][Parameter(ParameterSetName='Restore')][switch]$RestorePriorPlayback,
    [Parameter(ParameterSetName='Install')][Parameter(ParameterSetName='Restore')][switch]$RefreshCapture,
    [Parameter(ParameterSetName='Install')][switch]$AllowPhoneRestart,
    [Parameter(ParameterSetName='Install')][Parameter(ParameterSetName='Restore')][switch]$RestorePriorCommunications,
    [Parameter(Mandatory,ParameterSetName='Restore')][switch]$Restore,
    [Parameter(Mandatory,ParameterSetName='Install')][Parameter(Mandatory,ParameterSetName='Restore')]
    [ValidatePattern('\A[0-9a-f-]{36}\z')][string]$EndpointGuid,
    [Parameter(Mandatory,ParameterSetName='Install')][Parameter(Mandatory,ParameterSetName='Restore')]
    [ValidatePattern('\A[A-F0-9]{64}\z')][string]$DllHash
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
if(!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64' -or
    [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64' -or ('Lilt.Deployment.RegistryTransaction' -as [type])) {
    throw 'Use a fresh native x64 PowerShell 7 session.'
}
$env:PSModulePath="$PSHOME\Modules;$([Environment]::SystemDirectory)\WindowsPowerShell\v1.0\Modules"
$reviewed=[ordered]@{
    'HeadsetRefresh.ps1'='07521612CD7C9931B121BAA8E428854F1EFB0DF0026D4B97B31BF1E28820DC72'
    'CapturePlan.cs'='472E98ABEE009B11567152F74595E24FDC793DE651207DE795F0514C74F73462'
    'HaloWave.cs'='F13DD02B121C58D184977DBF3F20CC7A4B8E94369BE7DD2ACF93CAA5FCF37725'
    'RegistryTransaction.cs'='315CA938EEB997A6BD5981A787941BAB5DE06DB6A7B6826071148E78E1E4C02C'
    'TrialJournal.cs'='77AD362625B399B6389000FAD534A96F60B278E8C09D6BF1ACF90CD3F524FE9A'
    'Adaptive.cs'='78140020C7E9E8DBBE019B4D7CD97D7E1CAB9D61DF2CE8BB67714FF59C123CF1'
    'DriverInventory.cs'='DDE359A1CAA3A262AEC7AD83A9FF3337660272F22746A1270ED1288B0A767E19'
    'HeadsetGuard.cs'='3C46AB5A3FF54DD1A84E2FCA4BA4F1D121AEA727B2BDC0D43B13E6732C204096'
    'HeadsetFx.cs'='3FD33EC3FCCD6F45B0FC729EC2FB7AD791CAE2578B767A9221EC09B1992EEB0D'
    '..\TrialAudioState.cs'='7278E8EE12778B176854B41974317BBB757B228ABA1A0AE5F24C819F16521846'
    '..\TrialTrace.ps1'='77F45D3C285A5DF91DA8818855B62072E9F29C59DBDFE7F2446C48F32E6BF05C'
}
function Read-LiltSource([string]$File) {
    $source=Join-Path $PSScriptRoot $File
    $item=Get-Item -LiteralPath $source -Force
    if($item.LinkType -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Unexpected helper link.'}
    $code=[IO.File]::ReadAllText($source).Replace([string][char]13+[char]10,[string][char]10)
    $digest=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($code)))
    if($digest -cne $reviewed[$File]){throw "Unreviewed source $File."}
    $code
}
# Compile only the bytes already checked above, with no second open of the input paths.
$code=@('#define HEADSET_TRIAL','using System.Collections.Generic;using System.Text.RegularExpressions;using System.Linq;using System.Text;using System.Security.Cryptography;',
    (Read-LiltSource 'RegistryTransaction.cs'))
foreach($source in 'CapturePlan.cs','TrialJournal.cs','HaloWave.cs','Adaptive.cs','DriverInventory.cs','HeadsetGuard.cs','HeadsetFx.cs','..\TrialAudioState.cs'){
    $unit=Read-LiltSource $source
    $tag=if($source -eq '..\TrialAudioState.cs'){'public static class LiltTrialAudioState'}else{'namespace Lilt.Deployment'}
    $code+=$unit.Substring($unit.IndexOf($tag,[StringComparison]::Ordinal))
}
Add-Type -TypeDefinition ($code -join [Environment]::NewLine)
. ([scriptblock]::Create((Read-LiltSource '..\TrialTrace.ps1')))
. ([scriptblock]::Create((Read-LiltSource 'HeadsetRefresh.ps1')))
if($AllowPhoneRestart -and !$RefreshCapture){throw 'Capture-only refresh must be attempted first.'}
if($RestorePriorCommunications -and !$RefreshCapture){throw 'Role recovery is limited to the capture refresh.'}
if($RestorePriorPlayback -and !$RestorePriorCommunications){throw 'Expected scoped communications recovery.'}
if($ReuseSignedImage -and (!$ArchiveTrial -or !$SignRun -or !$RefreshCapture)){throw 'A verified prior rollback is required.'}
if(!$ReuseSignedImage -and $Run){$SignRun=$Run}
if($PSCmdlet.ParameterSetName -eq 'Inspect'){return}
$identity=[Security.Principal.WindowsIdentity]::GetCurrent()
try{
    $owner=$identity.User.Value
    if(![Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)){
        throw 'The console owner must approve elevation.'
    }
}finally{$identity.Dispose()}
$id=[Lilt.Deployment.CapturePlan]::Prefix+[guid]::ParseExact($EndpointGuid,'D').ToString('B')
$base=[Environment]::GetFolderPath('ProgramFiles')
$library=[Lilt.Deployment.HeadsetSlot]::Image
function Assert-PlainItem([string]$Path){
    $item=Get-Item -LiteralPath $Path -Force
    if($item.LinkType -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Unexpected link.'}
}
function Assert-ProtectedItem([string]$Path){
    Assert-PlainItem $Path
    [Lilt.Deployment.RegistryTransaction]::RequireProtected((Get-Acl -LiteralPath $Path).Sddl,$true)
}
function Protect-NewItem([string]$Path){
    Assert-PlainItem $Path
    $acl=Get-Acl -LiteralPath $Path
    $admin=[Security.Principal.SecurityIdentifier]::new([Security.Principal.WellKnownSidType]::BuiltinAdministratorsSid,$null)
    if($acl.GetOwner([Security.Principal.SecurityIdentifier]) -ne $admin){
        $acl.SetOwner($admin)
        Set-Acl -LiteralPath $Path -AclObject $acl
    }
    Assert-ProtectedItem $Path
}
function Assert-State([bool]$Bound){
    [Lilt.Deployment.HeadsetGuard]::CheckSession($id,$owner)
    if([Lilt.Deployment.HeadsetGuard]::State($id,$owner,$DllHash,$Bound) -cne $Baseline){throw 'Target identity or settings changed.'}
    if([Lilt.Deployment.HeadsetGuard]::ProtectedState($id) -cne $Protected){throw 'Protected FX or default roles changed.'}
    if($Bound){
        Assert-ProtectedItem $library
        if((Get-FileHash -LiteralPath $library).Hash -cne $DllHash){throw 'Unexpected installed image.'}
    }
}
function Remove-OwnedImage {
    Assert-ProtectedItem $library
    if((Get-FileHash -LiteralPath $library).Hash -cne $DllHash){throw 'A changed image was left untouched.'}
    $until=[DateTime]::UtcNow.AddSeconds(45)
    do{
        try{[IO.File]::Delete($library);break}
        catch{if([DateTime]::UtcNow -ge $until){throw};Start-Sleep -Milliseconds 500}
    }while($true)
    if(Test-Path -LiteralPath $library){throw 'Image still present.'}
}
function Restore-AutomaticSelection {
    $allowedOutputs=if($RestorePriorPlayback){[string[]]$pair.Playback}else{$null}
    if($RestorePriorCommunications -and [Lilt.Deployment.HeadsetFx]::RestoreCommunications($id,$rolesBefore,$allowedOutputs)){
        Write-ProgressLine 'WINDOWS_COMMUNICATIONS_AUTOSELECTION_REVERSED'
    }
}
function Confirm-HeadsetRefresh {
    Restore-AutomaticSelection
    Assert-SameHeadset $pair
    [Lilt.Deployment.HeadsetGuard]::CheckSession($id,$owner)
    if([Lilt.Deployment.HeadsetGuard]::ProtectedState($id) -cne $Protected){throw 'Protected state changed during refresh.'}
    Wait-HeadsetFormat $true
    $rebound=[Lilt.Deployment.HeadsetPlan]::RebindIfRebuilt($journal,$id,[Lilt.Deployment.DriverInventory]::Get($id),$owner,$DllHash,$Baseline)
    Write-ProgressLine "HEADSET_IDENTITY_STABLE reloadedTwoMissingFields=$rebound"
    Assert-State $true
}
function Wait-HeadsetFormat([bool]$Bound){
    $deadline=[DateTime]::UtcNow.AddSeconds(18)
    $pending='Not ready'
    $announced=$false
    do{
        [Lilt.Deployment.HeadsetGuard]::CheckSession($id,$owner)
        try {
            $mix=[Lilt.Deployment.HeadsetFx]::MixFormat($id)
            if(!$announced){Write-ProgressLine "MIX_FORMAT $mix";$announced=$true}
            if($Bound -and [Lilt.Deployment.HeadsetFx]::Read($id) -ceq 'ProxyOk modes=Absent mfx=Absent'){
                # RebindIfRebuilt still verifies a projected, exact fingerprint.
                return
            }
            $stamp=[Lilt.Deployment.HeadsetGuard]::State($id,$owner,$DllHash,$Bound)
            if($stamp -ceq $Baseline){Write-ProgressLine 'ORIGINAL_FORMAT_AND_IDENTITY_CONFIRMED';return}
            $pending='Waiting for original device settings'
        }catch{$pending=$_.Exception.GetBaseException().Message}
        Start-Sleep -Milliseconds 480
    }while([DateTime]::UtcNow -lt $deadline)
    throw "Device did not stabilize. $pending"
}
foreach($item in $base,"$base\Lilt","$base\Lilt\Audio"){Assert-ProtectedItem $item}
if($Restore){
    if(!$RefreshCapture){throw 'Use Restore-Headset.ps1. The native capture graph must be refreshed after detaching.'}
    function Write-ProgressLine([string]$Message){Write-Host $Message}
    $pair=Get-LiltHeadsetPair $id
    Assert-LiltHeadsetIdle $pair
    $rolesBefore=[LiltTrialAudioState]::ReadRoleIds()
    $Baseline=[Lilt.Deployment.HeadsetGuard]::State($id,$owner,$DllHash,$true)
    $Protected=[Lilt.Deployment.HeadsetGuard]::ProtectedState($id)
    Assert-State $true
    Assert-SameHeadset $pair
    $journal=[Lilt.Deployment.RegistryTransaction]::OpenHeadsetJournal($id)
    try{
        [Lilt.Deployment.HeadsetPlan]::Change($journal,$id,[Lilt.Deployment.DriverInventory]::Get($id),$owner,$DllHash,$Baseline,$true)
        if([Lilt.Deployment.HeadsetFx]::Read($id) -cne 'ProxyOk modes=Absent mfx=Absent'){throw 'Pending FX removal.'}
        if([Lilt.Deployment.HeadsetGuard]::ProtectedState($id) -cne $Protected){throw 'Protected settings changed during removal.'}
        try{[Lilt.Deployment.HeadsetFx]::RefreshCapture($id,$owner,$DllHash,$Baseline,$true)}
        finally{Start-Sleep -Milliseconds 700;Restore-AutomaticSelection}
        Wait-HeadsetFormat $false
        Restore-AutomaticSelection
        Assert-SameHeadset $pair
        Assert-State $false
        if([Lilt.Deployment.HeadsetFx]::Read($id) -cne 'ProxyOk modes=Absent mfx=Absent'){throw 'Native audio policy did not return.'}
        $journal.Commit()
    }finally{$journal.Dispose()}
    try{Remove-OwnedImage}
    catch{Write-Warning 'Native input restored. The unregistered image is still in use or changed. Review before cleanup.';return}
    Write-Output 'RESTORED_HEADSET_CAPTURE_ONLY'
    return
}
$root=Join-Path $base "Lilt-Headset-$Run"
$work=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot "..\..\..\.local\headset-trials\$Run"))
$log=Join-Path $root 'status.log'
function Write-ProgressLine([string]$Message){
    [IO.File]::AppendAllText($log,$Message+[Environment]::NewLine,[Text.Encoding]::UTF8)
}
function Remove-TrialTrust {
    if(!$script:trustAdded){return}
    $store=[Security.Cryptography.X509Certificates.X509Store]::new('Root','LocalMachine')
    try{
        $store.Open('ReadWrite,OpenExistingOnly')
        foreach($entry in $store.Certificates.Find('FindByThumbprint',$Thumb,$false)){
            if([Convert]::ToBase64String($entry.RawData) -ceq [Convert]::ToBase64String($cert.RawData)){$store.Remove($entry)}
        }
        if($store.Certificates.Find('FindByThumbprint',$Thumb,$false).Count){throw 'Trust cleanup failed.'}
        $script:trustAdded=$false
        Write-ProgressLine 'TEMPORARY_ROOT_REMOVED'
    }finally{$store.Dispose()}
}
if([IO.Path]::GetDirectoryName($root) -ne $base -or (Test-Path -LiteralPath $root)){throw 'Unexpected staging folder.'}
$null=New-Item -ItemType Directory -Path $root
Protect-NewItem $root
$journal=$trace=$cert=$lease=$null
$committed=$trustAdded=$created=$edited=$false
$refreshAttempted=$false
$previousRemoved=$registrationRemoved=$false
$reuseVerified=$false
$rolesBefore=[LiltTrialAudioState]::ReadRoleIds()
$exitCode=1
try{
    Write-ProgressLine 'HEADSET_TRIAL_STARTED'
    Assert-State $false
    if($ArchiveTrial -and $ArchiveTrial -cne $Run){
        # An interrupted previous check may leave a protected diagnostic log.
        # Only retire that exact, already archived log after rollback review.
        $prior=Join-Path $base "Lilt-Headset-$ArchiveTrial"
        $receipt=Join-Path ([IO.Path]::GetDirectoryName($work)) $ArchiveTrial
        $oldLog=Join-Path $prior 'status.log'
        if((Test-Path -LiteralPath $prior) -and [IO.Path]::GetDirectoryName($prior) -ceq $base){
            Assert-ProtectedItem $prior
            Assert-PlainItem $oldLog
            foreach($file in @($receipt,"$receipt\trial.json","$receipt\status.log")){Assert-PlainItem $file}
            $old=Get-Content -LiteralPath "$receipt\trial.json" -Raw | ConvertFrom-Json
            $data=[IO.File]::ReadAllText($oldLog).Trim()
            if($ReuseSignedImage){
                Assert-ProtectedItem $library
                $expectedSignRun=if($old.PSObject.Properties['SignRun']){$old.SignRun}else{$ArchiveTrial}
                if($old.Run -cne $ArchiveTrial -or $old.Guid -ne $EndpointGuid -or $old.Stamp -cne $Baseline -or
                    $old.Hash -cne $DllHash -or $old.Thumb -cne $Thumb -or $SignRun -cne $expectedSignRun -or
                    $data -cne [IO.File]::ReadAllText("$receipt\status.log").Trim() -or
                    !$data.Contains('ROLLBACK_REGISTRY_CONFIRMED') -or !$data.Contains('ROLLBACK_FX_CACHE_CONFIRMED') -or
                    !$data.Contains('TEMPORARY_ROOT_REMOVED') -or !$data.Contains('NATIVE_CAPTURE_GRAPH_RESTORED') -or
                    !$data.Contains('IMAGE_STILL_IN_USE_OR_CHANGED') -or !$data.EndsWith('TRANSACTION_END 3') -or
                    !$data.Contains('RENDER_WAVE_OTHER_MICS_LEGACY_IMAGES_AND_SIX_DEFAULTS_UNCHANGED') -or
                    @(Get-ChildItem -LiteralPath $prior -Force).Count -ne 1 -or (Get-FileHash -LiteralPath $library).Hash -cne $DllHash){
                    throw 'Previous image not eligible for reuse.'
                }
                $reuseVerified=$true
                Write-ProgressLine 'VERIFIED_SAME_ISOLATED_IMAGE_NO_FILE_REPLACEMENT'
            }
            if(!$ReuseSignedImage -and $old.Run -ceq $ArchiveTrial -and $old.Guid -eq $EndpointGuid -and $old.Stamp -ceq $Baseline -and
                $old.Protected -ceq $Protected -and $old.Hash -cmatch '\A[A-F0-9]{64}\z' -and
                $data -ceq [IO.File]::ReadAllText("$receipt\status.log").Trim() -and
                $data.Contains('ROLLBACK_REGISTRY_CONFIRMED') -and $data.Contains('ROLLBACK_FX_CACHE_CONFIRMED') -and
                $data.Contains('TEMPORARY_ROOT_REMOVED') -and $data.Contains('NATIVE_GRAPH_RECHECK_REQUIRED') -and
                $data.EndsWith('TRANSACTION_END 3') -and @(Get-ChildItem -LiteralPath $prior -Force).Count -eq 1 -and
                (Test-Path -LiteralPath $library)){
                Assert-ProtectedItem $library
                if((Get-FileHash -LiteralPath $library).Hash -cne $old.Hash -or
                    [Lilt.Deployment.HeadsetFx]::Read($id) -cne 'ProxyOk modes=Absent mfx=Absent'){
                    throw 'Previous trial file or audio state changed.'
                }
                [IO.File]::Delete($library)
                $previousRemoved=$true
                Write-ProgressLine 'EXACT_UNREGISTERED_PRIOR_IMAGE_REMOVED'
            }
            if($old.Run -ceq $ArchiveTrial -and $old.Guid -eq $EndpointGuid -and
                $data -ceq [IO.File]::ReadAllText("$receipt\status.log").Trim() -and
                $data.Contains('ROLLBACK_REGISTRY_CONFIRMED') -and ($data.Contains('TRIAL_DLL_REMOVED') -or $previousRemoved) -and
                $data.Contains('TEMPORARY_ROOT_REMOVED') -and $data.EndsWith('TRANSACTION_END 3') -and
                @(Get-ChildItem -LiteralPath $prior -Force).Count -eq 1){
                [IO.File]::Delete($oldLog)
                [IO.Directory]::Delete($prior,$false)
                Write-ProgressLine 'PRIOR_ROLLBACK_LOG_ARCHIVED'
            }
        }
    }
    $pre=[Lilt.Deployment.HeadsetFx]::Read($id)
    if($pre -cne 'ProxyOk modes=Absent mfx=Absent'){throw 'Unexpected initial policy cache.'}
    if($ReuseSignedImage -ne $reuseVerified -or (!$reuseVerified -and (Test-Path -LiteralPath $library))){throw 'Existing headset DLL left untouched.'}
    foreach($path in @($work,"$work\Lilt-$Thumb.cer","$work\LiltHeadset.dll")){Assert-PlainItem $path}
    foreach($mark in 'passed','failed','log-read','no-callback'){if(Test-Path -LiteralPath "$work\$mark"){throw 'Stale trial.'}}
    if($RefreshCapture){
        $pair=Get-LiltHeadsetPair $id
        Assert-LiltHeadsetIdle $pair
        if($RestorePriorCommunications){
            $y360=[Lilt.Deployment.CapturePlan]::GuidPart($rolesBefore[2])
            $prev=Get-Item -LiteralPath ("HKLM:\"+[Lilt.Deployment.CapturePlan]::Capture+'\'+$y360+'\Properties')
            if($rolesBefore[0] -ne $rolesBefore[2] -or $rolesBefore[1] -ne $rolesBefore[2] -or
                $prev.GetValue([Lilt.Deployment.CapturePlan]::Product) -cne 'Star Y360'){throw 'Prior communications endpoint changed.'}
        }
        Write-ProgressLine 'CAPTURE_AND_BOTH_OUTPUTS_IDLE_NONDEFAULT'
    }
    $cert=[Security.Cryptography.X509Certificates.X509Certificate2]::new([IO.File]::ReadAllBytes("$work\Lilt-$Thumb.cer"))
    $ekus=@($cert.Extensions|Where-Object {$_.Oid.Value -eq '2.5.29.37'}|ForEach-Object {$_.EnhancedKeyUsages}|ForEach-Object {$_.Value})
    $bc=@($cert.Extensions|Where-Object {$_.Oid.Value -eq '2.5.29.19'})
    $ku=@($cert.Extensions|Where-Object {$_.Oid.Value -eq '2.5.29.15'})
    if($cert.HasPrivateKey -or $cert.Thumbprint -cne $Thumb -or $cert.Subject -cne "CN=Lilt Headset Local Test $SignRun" -or
        $cert.Issuer -cne $cert.Subject -or $cert.NotAfter -gt (Get-Date).AddHours(4) -or $cert.NotAfter -lt (Get-Date).AddMinutes(2) -or
        $ekus.Count -ne 1 -or $ekus[0] -ne '1.3.6.1.5.5.7.3.3' -or $bc.Count -ne 1 -or $bc[0].CertificateAuthority -or
        $ku.Count -ne 1 -or $ku[0].KeyUsages.ToString() -ne 'DigitalSignature'){throw 'Invalid code signing certificate.'}
    $payload=[IO.File]::ReadAllBytes("$work\LiltHeadset.dll")
    if($payload.Length -gt 32MB -or $payload.Length -lt 4096 -or
        [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($payload)) -cne $DllHash){throw 'Image pin mismatch.'}
    $binary=[Text.Encoding]::ASCII.GetString($payload)
    if(!$binary.Contains('LILT_HEADSET_CAPTURE_MFX_V1'+[char]0) -or $binary.Contains('LILT_UNIVERSAL_CAPTURE_MFX_V1'+[char]0) -or
        !$binary.Contains('DllGetClassObject'+[char]0)){throw 'Unexpected device profile.'}
    $stream=[IO.MemoryStream]::new($payload,$false)
    try{
        $pe=[Reflection.PortableExecutable.PEReader]::new($stream)
        try{if($pe.PEHeaders.CoffHeader.Machine -ne 'Amd64' -or !$pe.PEHeaders.IsDll){throw 'Expected an x64 DLL.'}}
        finally{$pe.Dispose()}
    }finally{$stream.Dispose()}
    Write-ProgressLine 'CAPTURE_IDLE_PAIR_PROXY_SIX_ROLES_PRIOR_BINDINGS_CONFIRMED'
    if(!$reuseVerified){
        $out=[IO.File]::Open($library,'CreateNew','Write','None')
        $created=$true
        try{$out.Write($payload,0,$payload.Length)}finally{$out.Dispose()}
        Protect-NewItem $library
    }
    $created=$true
    $lease=[IO.File]::Open($library,'Open','Read','Read')
    $signer=[Security.Cryptography.X509Certificates.X509Certificate]::CreateFromSignedFile($library)
    try{if($signer.GetCertHashString() -cne $Thumb){throw 'Signer mismatch.'}}finally{$signer.Dispose()}
    try{
        $trace=Start-LiltTrialTrace $root $Run 'Headset'
        Write-ProgressLine 'LILT_ONLY_STAGE_TRACE_STARTED'
    }catch{Write-ProgressLine 'LILT_TRACE_UNAVAILABLE'}
    Assert-State $false
    try{
        $store=[Security.Cryptography.X509Certificates.X509Store]::new('Root','LocalMachine')
        try{
            $store.Open('ReadWrite,OpenExistingOnly')
            if($store.Certificates.Find('FindByThumbprint',$Thumb,$false).Count){throw 'Unexpected existing trust.'}
            $trustAdded=$true
            $store.Add($cert)
        }finally{$store.Dispose()}
        $auth=Get-AuthenticodeSignature -LiteralPath $library
        if($auth.Status -ne 'Valid' -or $auth.SignatureType -ne 'Authenticode' -or
            $auth.SignerCertificate.Thumbprint -cne $Thumb -or (Get-FileHash -LiteralPath $library).Hash -cne $DllHash){
            throw 'Embedded signature validation failed.'
        }
        Write-ProgressLine 'SIGNED_X64_HEADSET_IMAGE_VERIFIED'
        [Lilt.Deployment.HeadsetGuard]::CheckSession($id,$owner)
        $journal=[Lilt.Deployment.RegistryTransaction]::OpenHeadsetJournal($id)
        $edited=$true
        [Lilt.Deployment.HeadsetPlan]::Change($journal,$id,[Lilt.Deployment.DriverInventory]::Get($id),$owner,$DllHash,$Baseline,$false)
    }finally{Remove-TrialTrust}
    Assert-State $true
    if($RefreshCapture){
        Assert-SameHeadset $pair
        $refreshAttempted=$true
        [Lilt.Deployment.HeadsetFx]::RefreshCapture($id,$owner,$DllHash,$Baseline)
        Write-ProgressLine 'ONLY_RECORDING_ENDPOINT_REENABLED'
        Start-Sleep -Milliseconds 600
        Confirm-HeadsetRefresh
    }
    $policy=[Lilt.Deployment.HeadsetFx]::Read($id)
    Write-ProgressLine ("FX_CACHE "+$policy)
    if($policy -notin 'ProxyOk modes=Match mfx=Match','ProxyOk modes=Absent mfx=Absent'){throw 'Incomplete audio policy view.'}
    Write-ProgressLine 'READY_FOR_STANDARD_USER_CHECK'
    $refreshedPhone=$false
    $until=[DateTime]::UtcNow.AddSeconds(155)
    do{
        if([IO.File]::Exists("$work\failed")){throw 'Standard-user verification failed.'}
        if($AllowPhoneRestart -and !$refreshedPhone -and [IO.File]::Exists("$work\no-callback") -and ![IO.File]::Exists("$work\passed")){
            $refreshedPhone=$true
            Assert-State $true
            Restart-LiltHeadsetPhone $pair
            Confirm-HeadsetRefresh
            Write-ProgressLine 'READY_AFTER_HFP_REFRESH'
        }
        if([IO.File]::Exists("$work\passed")){
            Assert-State $true
            if([Lilt.Deployment.HeadsetFx]::Read($id) -cne 'ProxyOk modes=Match mfx=Match'){throw 'Unconfirmed policy store.'}
            if([IO.File]::Exists("$work\failed")){throw 'Verification cancelled.'}
            $journal.Commit()
            $committed=$true
            $exitCode=0
            Write-ProgressLine 'BOTH_MODES_VERIFIED_CAPTURE_COMPONENT_RETAINED'
            break
        }
        Start-Sleep -Milliseconds 160
    }while([DateTime]::UtcNow -lt $until)
    if(!$committed){throw 'Verification timed out.'}
}catch{
    $reason=$_.Exception.GetBaseException().Message -replace '\{[a-fA-F0-9-]{36}\}','[guid]'
    Write-ProgressLine ("FAILED line=$($_.InvocationInfo.ScriptLineNumber) "+$reason)
}finally{
    try{Remove-TrialTrust}catch{Write-ProgressLine 'RETRY_TRUST_CLEANUP'}
    if(!$committed -and $refreshAttempted){
        try{Restore-AutomaticSelection}catch{Write-ProgressLine 'DEFAULT_RECHECK_PENDING'}
    }
    if($journal){
        try{$journal.Dispose()}catch{$exitCode=3;Write-ProgressLine 'JOURNAL_REVIEW_REQUIRED'}
    }
    if($lease){$lease.Dispose()}
    if(!$committed -and $edited){
        try{
            foreach($p in [Lilt.Deployment.HeadsetSlot]::Root,[Lilt.Deployment.HeadsetSlot]::Com,[Lilt.Deployment.HeadsetSlot]::Apo){
                if(Test-Path -LiteralPath "HKLM:\$p"){throw 'Registration remains.'}
            }
            $fxPath=[Lilt.Deployment.CapturePlan]::Capture+'\'+[Lilt.Deployment.CapturePlan]::GuidPart($id)+'\FxProperties'
            $key=Get-Item -LiteralPath "HKLM:\$fxPath"
            if($key.GetValueNames() -contains [Lilt.Deployment.CapturePlan]::Effect -or
                $key.GetValueNames() -contains [Lilt.Deployment.CapturePlan]::Modes){throw 'An endpoint property remains.'}
            Write-ProgressLine 'ROLLBACK_REGISTRY_CONFIRMED'
            $registrationRemoved=$true
        }catch{$exitCode=3;Write-ProgressLine 'REGISTRY_REVIEW_REQUIRED'}
    }
    if(!$committed -and $refreshAttempted -and $exitCode -ne 3){
        # The audio service caches the class separately from the FX property store.
        # Remove the stale graph before removing the last protected image.
        try{
            Restore-AutomaticSelection
            if([Lilt.Deployment.HeadsetGuard]::ProtectedState($id) -cne $Protected){throw 'Protected settings changed.'}
            $native=[Lilt.Deployment.HeadsetGuard]::State($id,$owner,$DllHash,$false)
            try{[Lilt.Deployment.HeadsetFx]::RefreshCapture($id,$owner,$DllHash,$native,$true)}
            finally{Start-Sleep -Milliseconds 700;Restore-AutomaticSelection}
            Wait-HeadsetFormat $false
            Assert-State $false
            Write-ProgressLine 'NATIVE_CAPTURE_GRAPH_RESTORED'
        }catch{Write-ProgressLine ("NATIVE_GRAPH_RECHECK_REQUIRED "+$_.Exception.GetBaseException().Message);$exitCode=3}
    }
    Write-ProgressLine ('POLICY_OPERATIONS '+[Lilt.Deployment.HeadsetFx]::Operations)
    if(!$committed -and $created -and ($exitCode -ne 3 -or ($registrationRemoved -and !$trustAdded))){
        try{Remove-OwnedImage;Write-ProgressLine 'TRIAL_DLL_REMOVED'}
        catch{$exitCode=3;Write-ProgressLine 'IMAGE_STILL_IN_USE_OR_CHANGED'}
    }
    try{
        if([Lilt.Deployment.HeadsetGuard]::ProtectedState($id) -cne $Protected){throw 'Protected state changed.'}
        Write-ProgressLine 'RENDER_WAVE_OTHER_MICS_LEGACY_IMAGES_AND_SIX_DEFAULTS_UNCHANGED'
        if(!$committed -and $edited){
            if([Lilt.Deployment.HeadsetFx]::Read($id) -cne 'ProxyOk modes=Absent mfx=Absent'){throw 'Policy check failed.'}
            Write-ProgressLine 'ROLLBACK_FX_CACHE_CONFIRMED'
        }
    }catch{$exitCode=3;Write-ProgressLine 'EXTERNAL_STATE_RECHECK_REQUIRED'}
    try{Remove-TrialTrust}catch{$exitCode=4;Write-ProgressLine 'TRUST_REVIEW_REQUIRED'}
    if($cert){$cert.Dispose()}
    if($trace){
        try{Stop-LiltTrialTrace $trace}catch{Write-ProgressLine 'TRACE_READ_FAILED'}
    }
    if($reuseVerified -and ($committed -or ![IO.File]::Exists($library))){
        try{
            if([IO.File]::ReadAllText($oldLog).Trim() -ceq $data -and @(Get-ChildItem -LiteralPath $prior -Force).Count -eq 1){
                [IO.File]::Delete($oldLog)
                [IO.Directory]::Delete($prior,$false)
                Write-ProgressLine 'PRIOR_ROLLBACK_LOG_ARCHIVED'
            }
        }catch{Write-ProgressLine 'REVIEW_OLD_DIAGNOSTIC_LOG'}
    }
    Write-ProgressLine "TRANSACTION_END $exitCode"
    $until=[DateTime]::UtcNow.AddSeconds(10)
    while(![IO.File]::Exists("$work\log-read") -and [DateTime]::UtcNow -lt $until){Start-Sleep -Milliseconds 150}
    if([IO.File]::Exists("$work\log-read") -and $exitCode -lt 3){
        [IO.File]::Delete($log)
        [IO.Directory]::Delete($root,$false)
    }
}
exit $exitCode
