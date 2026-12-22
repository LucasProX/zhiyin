#Requires -Version 7.0
# Preview by default. This script never asks for elevation. A deliberate
# -Restore requires an already elevated shell under the original account.
[CmdletBinding(PositionalBinding=$false)]
param(
    [switch]$Restore,
    [switch]$RecoverCommunications,
    [ValidatePattern('\A[a-f0-9]{32}\z')][string]$Trial
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
if($RecoverCommunications -and !$Restore){throw 'Communications recovery is available only during removal.'}
$identity=[Security.Principal.WindowsIdentity]::GetCurrent()
try{
    $owner=$identity.User.Value
    $elevated=[Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}finally{$identity.Dispose()}
if($Restore -and !$elevated){throw 'Removal requires an elevated PowerShell 7 session under the original Windows account.'}
$helper=Join-Path $PSScriptRoot 'Invoke-HeadsetTrial.ps1'
& $helper -Inspect
. "$PSScriptRoot\HeadsetRefresh.ps1"
$receiptRoot=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\.local\headset-trials'))
function Assert-PlainHeadsetPath([string]$Path){
    $item=Get-Item -LiteralPath $Path -Force
    if($item.LinkType -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Unexpected file link.'}
}
Assert-PlainHeadsetPath $receiptRoot
$receipts=@(foreach($item in Get-ChildItem -LiteralPath $receiptRoot -Directory){
    if($item.Name -cnotmatch '\A[a-f0-9]{32}\z' -or ($Trial -and $item.Name -cne $Trial)){continue}
    Assert-PlainHeadsetPath $item.FullName
    $dir=$item.FullName
    if(!(Test-Path -LiteralPath "$dir\passed") -or !(Test-Path -LiteralPath "$dir\status.log")){continue}
    foreach($leaf in 'passed','trial.json','status.log','verification.json'){Assert-PlainHeadsetPath "$dir\$leaf"}
    $lines=@(Get-Content -LiteralPath "$dir\status.log" -Encoding utf8)
    $r=Get-Content -LiteralPath "$dir\trial.json" -Raw -Encoding utf8|ConvertFrom-Json
    $proof=Get-Content -LiteralPath "$dir\verification.json" -Raw -Encoding utf8|ConvertFrom-Json
    if($r.Run -cne $item.Name -or $r.Guid -notmatch '\A[a-f0-9-]{36}\z' -or $r.Hash -cnotmatch '\A[A-F0-9]{64}\z' -or
       $r.Thumb -cnotmatch '\A[A-F0-9]{40}\z' -or $r.Stamp -cnotmatch '\A[A-F0-9]{64}\z' -or
       $lines[-1] -cne 'TRANSACTION_END 0' -or $lines -cnotcontains 'TEMPORARY_ROOT_REMOVED' -or
       $lines -cnotcontains 'BOTH_MODES_VERIFIED_CAPTURE_COMPONENT_RETAINED' -or
       $lines -cnotcontains 'RENDER_WAVE_OTHER_MICS_LEGACY_IMAGES_AND_SIX_DEFAULTS_UNCHANGED' -or
       !$proof.graphVerified -or $proof.gameVerified -or $proof.devices.Count -ne 1 -or
       $proof.devices[0].modes.Count -ne 2 -or !$proof.devices[0].handsFree){throw 'Invalid local headset receipt.'}
    $r
})
if($receipts.Count -ne 1){throw 'Expected one successful local headset installation. Select its exact -Trial when necessary.'}
$r=$receipts[0]
$id=[Lilt.Deployment.CapturePlan]::Prefix+[guid]::ParseExact($r.Guid,'D').ToString('B')
$library=[Lilt.Deployment.HeadsetSlot]::Image
function Assert-Image {
    $base=[Environment]::GetFolderPath('ProgramFiles')
    foreach($p in $base,"$base\Lilt","$base\Lilt\Audio",$library){
        Assert-PlainHeadsetPath $p
        [Lilt.Deployment.RegistryTransaction]::RequireProtected((Get-Acl -LiteralPath $p).Sddl,$true)
    }
    if((Get-FileHash -LiteralPath $library -Algorithm SHA256).Hash -cne $r.Hash){throw 'Installed file differs from the trial.'}
    $cert=[Security.Cryptography.X509Certificates.X509Certificate]::CreateFromSignedFile($library)
    try{if($cert.GetCertHashString() -cne $r.Thumb){throw 'Unexpected headset signer.'}}
    finally{$cert.Dispose()}
}
function Get-HeadsetInstallState {
    $keys=@([Lilt.Deployment.HeadsetSlot]::Root,[Lilt.Deployment.HeadsetSlot]::Com,[Lilt.Deployment.HeadsetSlot]::Apo)
    $found=@($keys|Where-Object {Test-Path -LiteralPath "HKLM:\$_"})
    if($found.Count -notin 0,3){throw 'Partial or ambiguous registration. No changes made.'}
    $bound=($found.Count -eq 3)
    $expected=if($bound){'ProxyOk modes=Match mfx=Match'}else{'ProxyOk modes=Absent mfx=Absent'}
    if([Lilt.Deployment.HeadsetGuard]::State($id,$owner,$r.Hash,$bound) -cne $r.Stamp -or
       [Lilt.Deployment.HeadsetFx]::Read($id) -cne $expected){throw 'Headset profile or native audio policy changed.'}
    if($bound -or (Test-Path -LiteralPath $library)){Assert-Image}
    if($bound){return 'Installed'}
    if(Test-Path -LiteralPath $library){return 'DetachedImagePending'}
    return 'Detached'
}
$pair=Get-LiltHeadsetPair $id
if($r.SilentDuplex -and ($pair.Playback -notcontains $r.Render -or
    [Lilt.Deployment.DriverInventory]::Get($id).Children -notcontains ('SWD\MMDEVAPI\'+$r.Render))){throw 'Playback pair changed.'}
$state=Get-HeadsetInstallState
$roles=[LiltTrialAudioState]::ReadRoleIds()
$idle=$true
try{Assert-LiltHeadsetIdle $pair}catch{$idle=$false}
if(!$Restore){
    [pscustomobject]@{Mode='ReadOnly';Product=[Lilt.Deployment.HeadsetGuard]::Product;State=$state
        VerifiedTrialImage=($state -ne 'Detached');IdleAndNonDefault=$idle;CaptureStarted=$false;Changed=$false}
    return
}
if($state -ceq 'Detached'){Write-Output 'Already detached.';return}
if(!$idle){throw 'Exit Lilt and close recording and headset playback first. The headset must not be a default device.'}
[Lilt.Deployment.HeadsetGuard]::CheckSession($id,$owner)
Assert-SameHeadset $pair
if($state -ceq 'Installed'){
    $argsForHelper=@('-Restore','-RefreshCapture','-EndpointGuid',$r.Guid,'-DllHash',$r.Hash)
    if($RecoverCommunications){$argsForHelper+=@('-RestorePriorCommunications','-RestorePriorPlayback')}
    & "$PSHOME\pwsh.exe" -NoProfile -NonInteractive -File $helper @argsForHelper
    if($LASTEXITCODE){throw 'Removal stopped. Check the read-only preview before retrying.'}
}else{
    # The OS can keep a detached DLL mapped. Never force or schedule deletion.
    if((Get-HeadsetInstallState) -cne 'DetachedImagePending'){throw 'Registration state changed.'}
    Assert-SameHeadset $pair
    Assert-Image
    Remove-Item -LiteralPath $library
}
if(([LiltTrialAudioState]::ReadRoleIds() -join '|') -ne ($roles -join '|')){throw 'Review the current default roles.'}
$after=Get-HeadsetInstallState
if($after -ceq 'DetachedImagePending'){Write-Warning 'The native input is restored. A locked, unregistered trial image remains.'}
elseif($after -cne 'Detached'){throw 'Unexpected removal result.'}
Write-Output $after
