#Requires -Version 7.0
# Opt in only after an actual silent-duplex measurement for this Windows user.
# This is a local Lilt preference. No elevation, device writes, or audio clients.
[CmdletBinding(PositionalBinding=$false,DefaultParameterSetName='Enable')]
param(
    [Parameter(Mandatory)][ValidatePattern('\A[a-f0-9]{32}\z')][string]$Trial,
    [Parameter(Mandatory,ParameterSetName='Enable')][switch]$Enable,
    [Parameter(Mandatory,ParameterSetName='Disable')][switch]$Disable
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
$identity=[Security.Principal.WindowsIdentity]::GetCurrent()
try{
    $owner=$identity.User.Value
    if([Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)){
        throw 'Change this preference as the unelevated user.'
    }
}finally{$identity.Dispose()}
$receipt=Join-Path $PSScriptRoot "..\..\..\.local\headset-trials\$Trial"
$meta=Get-Content -LiteralPath "$receipt\trial.json" -Raw | ConvertFrom-Json
$status=@(Get-Content -LiteralPath "$receipt\status.log")
$proof=Get-Content -LiteralPath "$receipt\verification.json" -Raw | ConvertFrom-Json
if($meta.Run -cne $Trial -or $meta.SilentDuplex -ne $true -or $meta.Guid -cnotmatch '\A[0-9a-fA-F-]{36}\z' -or
    $meta.Render -notmatch '\A\{0\.0\.0\.00000000\}\.\{[0-9a-f-]{36}\}\z' -or
    $status -notcontains 'BOTH_MODES_VERIFIED_CAPTURE_COMPONENT_RETAINED' -or $status -notcontains 'TRANSACTION_END 0' -or
    $status -notcontains 'TEMPORARY_ROOT_REMOVED' -or !$proof.graphVerified -or $proof.defaultsChanged -or
    $proof.devices.Count -ne 1 -or !$proof.devices[0].handsFree -or $proof.devices[0].modes.Count -ne 2){
    throw 'No matching successful paired HFP measurement.'
}
$index=0
foreach($mode in $proof.devices[0].modes){
    if(!$mode.silentPairedOutput -or $mode.mode -ne @('普通录音','通信录音')[$index] -or
        !$mode.released -or !$mode.streamResumed -or $mode.orderedMarkers -ne 3 -or $mode.rate -lt 8000 -or
        $mode.mutedFrames -lt $mode.rate/10 -or $mode.phraseSegments.Count -ne 3 -or
        @($mode.phraseSegments|Where-Object {![double]::IsFinite($_) -or $_ -lt 0.80}).Count -or
        $mode.measuredMs -lt 500 -or [math]::Abs(1000.0*$mode.receivedFrames/$mode.rate-$mode.measuredMs) -gt 80){
        throw 'Incomplete paired HFP result.'
    }
    $index++
}
$id='{0.0.1.00000000}.'+[guid]::ParseExact($meta.Guid,'D').ToString('B')
$preference="lilt-hfp-duplex-v1"+[char]10+$id+[char]10+$meta.Render+[char]10
$root=Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Lilt'
$path=Join-Path $root 'hfp-duplex.txt'
if(!(Test-Path -LiteralPath $root)){
    if($Disable){return}
    $null=New-Item -ItemType Directory -Path $root
}
foreach($p in $root,$path){
    if((Test-Path -LiteralPath $p) -and ((Get-Item -LiteralPath $p -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)){
        throw 'Unexpected preference link.'
    }
}
if(Test-Path -LiteralPath $path){
    if([IO.File]::ReadAllText($path) -cne $preference){throw 'A different preference already exists.'}
    if($Disable){Remove-Item -LiteralPath $path;Write-Output 'Paired silent output disabled for the next Lilt session.';return}
}
if($Disable){return}
& "$PSScriptRoot\Invoke-HeadsetTrial.ps1" -Inspect
. "$PSScriptRoot\HeadsetRefresh.ps1"
$pair=Get-LiltHeadsetPair $id
if($pair.Playback -notcontains $meta.Render -or
    [Lilt.Deployment.DriverInventory]::Get($id).Children -notcontains ('SWD\MMDEVAPI\'+$meta.Render) -or
    [Lilt.Deployment.HeadsetGuard]::State($id,$owner,$meta.Hash,$true) -cne $meta.Stamp -or
    (Get-FileHash -LiteralPath ([Lilt.Deployment.HeadsetSlot]::Image)).Hash -cne $meta.Hash){
    throw 'The tested headset or the local capture binding changed.'
}
if(!(Test-Path -LiteralPath $path)){
    $bytes=[Text.Encoding]::UTF8.GetBytes($preference)
    $out=[IO.File]::Open($path,'CreateNew','Write','None')
    try{$out.Write($bytes,0,$bytes.Length)}finally{$out.Dispose()}
}
if([IO.File]::ReadAllText($path) -cne $preference){throw 'Preference verification failed.'}
'Enabled only for the verified local HFP pair. No stream or system setting changed.'
