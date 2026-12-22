#Requires -Version 7.0
# Explicit lab test. Run with -Inspect (read-only), -Prepare (local signature)
# or -Run <nonce> (requests UAC and starts the synthetic capture verifier).
[CmdletBinding(PositionalBinding=$false,DefaultParameterSetName='Inspect')]
param(
    [Parameter(ParameterSetName='Inspect')][switch]$Inspect,
    [Parameter(Mandatory,ParameterSetName='Prepare')][switch]$Prepare,
    [Parameter(Mandatory,ParameterSetName='Run')][ValidatePattern('\A[a-f0-9]{32}\z')][string]$Run,
    [ValidatePattern('\A[a-f0-9]{32}\z')][string]$ArchiveTrial,
    [switch]$ReuseSignedImage,
    [switch]$SilentDuplex,
    [switch]$RefreshCapture,
    [switch]$AllowPhoneRestart,
    [switch]$RestorePriorCommunications,
    [switch]$RestorePriorPlayback
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$false
$identity=[Security.Principal.WindowsIdentity]::GetCurrent()
try{
    $owner=$identity.User.Value
    if([Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)){
        throw 'Run the verifier as the unelevated console user.'
    }
}finally{$identity.Dispose()}
$project=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$admin=Join-Path $PSScriptRoot 'Invoke-HeadsetTrial.ps1'
$folder=Join-Path $project '.local\headset-trials'
$build=Join-Path $project 'target\verification'
$exe=Join-Path $build 'Lilt.exe'
$broker=Join-Path $build 'Lilt.DeviceHost.exe'
$checker=Join-Path $build 'Lilt.Compatibility.exe'
& $admin -Inspect
if($AllowPhoneRestart -and !$RefreshCapture){throw 'Capture-only refresh must be attempted first.'}
if($RestorePriorCommunications -and !$RefreshCapture){throw 'Role recovery requires the capture refresh.'}
if($RestorePriorPlayback -and !$RestorePriorCommunications){throw 'Expected scoped communications recovery.'}
if($ReuseSignedImage -and (!$RefreshCapture -or !$ArchiveTrial)){throw 'A previous scoped rollback is required.'}
if($SilentDuplex -and !$RefreshCapture){throw 'The exact HFP pair must be checked before duplex verification.'}
if($RefreshCapture){. "$PSScriptRoot\HeadsetRefresh.ps1"}
function Read-Report([string]$File,[string[]]$Options){
    $line=(& $File @Options|Out-String).Trim()
    if(!$line){throw 'No verifier report.'}
    $obj=$line|ConvertFrom-Json
    if($LASTEXITCODE -ne 0){
        if($obj.PSObject.Properties['error']){throw $obj.error}
        throw 'Invalid verifier output.'
    }
    return $obj
}
function Get-HeadsetTarget {
    $inv=Read-Report $broker @('--internal')
    $matches=@($inv.devices|Where-Object {$_.name -ceq [Lilt.Deployment.HeadsetGuard]::Product -and $_.bus -eq 'HFP'})
    if($matches.Count -ne 1){throw 'Exactly one matching AirPods HFP capture endpoint must be active.'}
    return $matches[0]
}
function Assert-CleanTrust([string]$Thumbprint){
    foreach($store in 'LocalMachine\Root','LocalMachine\TrustedPublisher','CurrentUser\My','CurrentUser\Root','CurrentUser\TrustedPublisher'){
        if(Test-Path -LiteralPath "Cert:\$store\$Thumbprint"){throw "Temporary certificate remains in $store."}
    }
    if([Security.Cryptography.CngKey]::Exists("Lilt-Headset-$Run",[Security.Cryptography.CngProvider]::MicrosoftSoftwareKeyStorageProvider)){
        throw 'A signing key remains.'
    }
}
function Assert-Idle {
    [Lilt.Deployment.HeadsetGuard]::CheckSession($id,$owner)
    $report=Read-Report $exe @('--check-capture-idle')
    if(!$report.idle -or $report.captureStarted){throw 'A capture client is active.'}
}
function Assert-Profile([bool]$Bound){
    $target=Get-HeadsetTarget
    if($target.id -ne $id -or $target.fingerprint -cne $baseline -or $target.canRemove -or
       ($Bound -and ($target.state -ne 'Bound' -or $target.strategy -ne 'RegisteredMfx')) -or
       (!$Bound -and ($target.state -ne 'Candidate' -or $target.reason -ne 'HeadsetCaptureOnly' -or $target.strategy -ne 'CaptureEndpointOnly'))){
        throw 'The driver, endpoint or provisioning state changed.'
    }
    if([Lilt.Deployment.HeadsetGuard]::ProtectedState($id) -cne $protected){throw 'A protected setting changed.'}
    if([Lilt.Deployment.HeadsetGuard]::State($id,$owner,$pin,$Bound) -cne $baseline){throw 'Headset binding rejected.'}
    $library=[Lilt.Deployment.HeadsetSlot]::Image
    if($Bound){
        if((Get-FileHash -LiteralPath $library).Hash -cne $pin){throw 'Wrong installed image.'}
    }elseif(Test-Path -LiteralPath $library){
        if(!$ArchiveTrial){throw 'An unexpected isolated headset image exists.'}
        $previous=Join-Path $folder $ArchiveTrial
        $prior=Get-Content -Raw -LiteralPath "$previous\trial.json"|ConvertFrom-Json
        $oldLog=Get-Content -LiteralPath "$previous\status.log"
        $compatible=if($ReuseSignedImage){
            $oldLog -contains 'NATIVE_CAPTURE_GRAPH_RESTORED' -and $oldLog -contains 'IMAGE_STILL_IN_USE_OR_CHANGED' -and
            $oldLog -contains 'RENDER_WAVE_OTHER_MICS_LEGACY_IMAGES_AND_SIX_DEFAULTS_UNCHANGED'
        }else{($prior.Protected -ceq $protected -and [bool]($oldLog -match '^NATIVE_GRAPH_RECHECK_REQUIRED '))}
        if($prior.Run -cne $ArchiveTrial -or $prior.Guid -ne $guid -or $prior.Stamp -cne $baseline -or
            !$compatible -or $prior.Hash -cne (Get-FileHash -LiteralPath $library).Hash -or
            $oldLog -notcontains 'ROLLBACK_REGISTRY_CONFIRMED' -or $oldLog -notcontains 'ROLLBACK_FX_CACHE_CONFIRMED' -or
            $oldLog -notcontains 'TEMPORARY_ROOT_REMOVED' -or $oldLog -notcontains 'TRANSACTION_END 3'){
            throw 'No matching rollback record for this file.'
        }
    }
    $report=Read-Report $exe @('--check-inputs')
    $rows=@($report.inventory.inputs|Where-Object {$_.name -like '*AirPods Pro - Find My*'})
    if($report.captureStarted -or $report.defaultsChanged -or $report.graphVerified -or !$report.enginePresent -or
        $rows.Count -ne 1 -or $rows[0].attached -ne $Bound -or $rows[0].passive -ne $Bound){throw 'Desktop routing mismatch.'}
    $small=Read-Report $checker @('--report')
    if(!$small.inventoryOnly -or $small.graphVerified -or $small.captureStarted -or $small.error -or
        $small.candidates -ne $report.adapter.candidates){throw 'Checker disagrees with the desktop app.'}
}
function Assert-LiveReport($Report){
    if($Report.graphVerified -ne $true -or $Report.gameVerified -ne $false -or $Report.defaultsChanged -ne $false -or
        $Report.syntheticVoice -ne 'system' -or $Report.verificationScope -ne 'local-shared-capture' -or
        $Report.devices.Count -ne 1 -or !$Report.devices[0].handsFree -or
        $Report.devices[0].name -notlike '*AirPods Pro - Find My*' -or $Report.devices[0].modes.Count -ne 2){
        throw 'No complete synthetic translation proof.'
    }
    $index=0
    foreach($mode in $Report.devices[0].modes){
        if($mode.mode -ne @('普通录音','通信录音')[$index] -or $mode.rate -lt 8000 -or $mode.channels -lt 1 -or
            $mode.silentPairedOutput -ne $SilentDuplex.IsPresent -or $mode.measuredMs -lt 500 -or
            [math]::Abs($mode.receivedFrames * 1000.0 / $mode.rate - $mode.measuredMs) -gt 80 -or
            $mode.orderedMarkers -ne 3 -or $mode.mutedFrames -lt ($mode.rate/10) -or $mode.phraseSegments.Count -ne 3 -or
            @($mode.phraseSegments|Where-Object {![double]::IsFinite($_) -or $_ -lt 0.8}).Count -or
            !$mode.streamResumed -or !$mode.released){throw 'Incomplete mode verification.'}
        $index++
    }
}
$target=Get-HeadsetTarget
$id=$target.id
$guid=[Lilt.Deployment.CapturePlan]::GuidPart($id).Trim('{}')
$baseline=$target.fingerprint
$protected=[Lilt.Deployment.HeadsetGuard]::ProtectedState($id)
$pin=$null
$bound=$target.state -eq 'Bound'
if($bound){
    $pin=(Get-FileHash -LiteralPath ([Lilt.Deployment.HeadsetSlot]::Image)).Hash
    if($PSCmdlet.ParameterSetName -ne 'Inspect'){throw 'An existing component must not be overwritten.'}
}
Assert-Profile $bound
if($RefreshCapture){
    $pair=Get-LiltHeadsetPair $id
    Assert-LiltHeadsetIdle $pair
    if($SilentDuplex){
        $prefix='SWD\MMDEVAPI\'
        $phones=@([Lilt.Deployment.DriverInventory]::Get($id).Children|Where-Object {
            $_.StartsWith($prefix+'{0.0.0.00000000}.',[StringComparison]::OrdinalIgnoreCase)})
        if($phones.Count -ne 1){throw 'Expected one exact HFP output.'}
        $render=$phones[0].Substring($prefix.Length)
        if($pair.Playback -notcontains $render){throw 'The paired HFP output is unavailable.'}
    }
    Write-Host 'Exact input, HFP output and stereo playback are idle and non-default.'
}
$policy=[Lilt.Deployment.HeadsetFx]::Read($id)
if(!$bound -and $policy -cne 'ProxyOk modes=Absent mfx=Absent'){throw 'Unexpected native policy store.'}
if($PSCmdlet.ParameterSetName -eq 'Inspect'){
    [pscustomobject]@{Product=$target.name;State=$target.state;Strategy=$target.strategy;AudioPolicy=$policy
        AllInputsIdle=[LiltTrialAudioState]::AllCaptureIdle($id);CaptureStarted=$false;Changed=$false;Verified=$false}
    return
}
Assert-Idle
if($Prepare){$Run=[guid]::NewGuid().ToString('N')}
$work=Join-Path $folder $Run
$record=Join-Path $work 'trial.json'
$hashes=@((Get-FileHash -LiteralPath @($exe,$broker,$checker,$admin,$PSCommandPath)).Hash)
if($Prepare){
    $null=New-Item -ItemType Directory -Path $work
    if($ReuseSignedImage){
        $previous=Join-Path $folder $ArchiveTrial
        $prior=Get-Content -Raw -LiteralPath "$previous\trial.json"|ConvertFrom-Json
        if($prior.Thumb -cnotmatch '\A[A-F0-9]{40}\z' -or $prior.Hash -cnotmatch '\A[A-F0-9]{64}\z' -or
            $prior.Hash -cne (Get-FileHash -LiteralPath ([Lilt.Deployment.HeadsetSlot]::Image)).Hash){throw 'Previous capture image changed.'}
        $sig=[pscustomobject]@{Thumbprint=$prior.Thumb;Hash=$prior.Hash}
        foreach($leaf in 'LiltHeadset.dll',"Lilt-$($prior.Thumb).cer"){[IO.File]::Copy("$previous\$leaf","$work\$leaf",$false)}
        $signRun=if($prior.PSObject.Properties['SignRun']){$prior.SignRun}else{$ArchiveTrial}
        if($signRun -cnotmatch '\A[a-f0-9]{32}\z' -or
            [Security.Cryptography.CngKey]::Exists("Lilt-Headset-$signRun",[Security.Cryptography.CngProvider]::MicrosoftSoftwareKeyStorageProvider)){
            throw 'Unexpected previous signer state.'
        }
    }else{
        . "$PSScriptRoot\HaloSigning.ps1"
        $sig=New-LiltTrialSignature -Run $Run -Profile Headset
        $signRun=$Run
    }
    Assert-CleanTrust $sig.Thumbprint
    [ordered]@{Run=$Run;Guid=$guid;Stamp=$baseline;Protected=$protected;Thumb=$sig.Thumbprint;Hash=$sig.Hash;Tools=$hashes
        SilentDuplex=$SilentDuplex.IsPresent;Render=if($SilentDuplex){$render}else{''}
        RefreshCapture=$RefreshCapture.IsPresent;Phone=$AllowPhoneRestart.IsPresent;RoleRecovery=$RestorePriorCommunications.IsPresent
        SignRun=$signRun;Reuse=$ReuseSignedImage.IsPresent;Archive=$ArchiveTrial;PlaybackRecovery=$RestorePriorPlayback.IsPresent
        Effects=[Lilt.Deployment.HeadsetGuard]::ProtectedState($id,$false);Roles=[LiltTrialAudioState]::ReadRoleIds()}|
        ConvertTo-Json|Set-Content -LiteralPath $record -Encoding utf8
    Write-Host 'Verified the isolated signed image. No private key, machine trust or microphone changes.'
    Write-Output $Run
    return
}
$meta=Get-Content -Raw -LiteralPath $record|ConvertFrom-Json
$thumb=$meta.Thumb
$pin=$meta.Hash
if($meta.Run -cne $Run -or $meta.Guid -ne $guid -or $meta.Stamp -cne $baseline -or $meta.Protected -cne $protected -or
    $meta.SilentDuplex -ne $SilentDuplex.IsPresent -or ($SilentDuplex -and $render -ne $meta.Render) -or
    $meta.RefreshCapture -ne $RefreshCapture.IsPresent -or $meta.Phone -ne $AllowPhoneRestart.IsPresent -or
    $meta.RoleRecovery -ne $RestorePriorCommunications.IsPresent -or
    $meta.PlaybackRecovery -ne $RestorePriorPlayback.IsPresent -or
    $meta.Reuse -ne $ReuseSignedImage.IsPresent -or $meta.Archive -cne $ArchiveTrial -or $meta.SignRun -cnotmatch '\A[a-f0-9]{32}\z' -or
    $thumb -cnotmatch '\A[A-F0-9]{40}\z' -or $pin -cnotmatch '\A[A-F0-9]{64}\z' -or ($meta.Tools -join '|') -cne ($hashes -join '|') -or
    (Get-FileHash -LiteralPath "$work\LiltHeadset.dll").Hash -cne $pin){throw 'Inputs changed. Do not reuse this trial.'}
foreach($marker in 'started','passed','failed','log-read','no-callback'){
    if(Test-Path -LiteralPath "$work\$marker"){throw 'A fresh trial is required.'}
}
Assert-CleanTrust $thumb
Assert-Profile $false
Assert-Idle
$path=Join-Path ([Environment]::GetFolderPath('ProgramFiles')) "Lilt-Headset-$Run\status.log"
$launch=@('-NoProfile','-NonInteractive','-File',('"'+$admin+'"'),'-Run',$Run,'-Thumb',$thumb,'-DllHash',$pin,
    '-EndpointGuid',$guid,'-Baseline',$baseline,'-Protected',$protected)
if($ArchiveTrial){$launch+=@('-ArchiveTrial',$ArchiveTrial)}
if($ReuseSignedImage){$launch+=@('-ReuseSignedImage','-SignRun',$meta.SignRun)}
if($RefreshCapture){$launch+='-RefreshCapture'}
if($AllowPhoneRestart){$launch+='-AllowPhoneRestart'}
if($RestorePriorCommunications){$launch+='-RestorePriorCommunications'}
if($RestorePriorPlayback){$launch+='-RestorePriorPlayback'}
[IO.File]::WriteAllText("$work\started",'1')
$proc=Start-Process -FilePath "$PSHOME\pwsh.exe" -ArgumentList $launch -WorkingDirectory ([Environment]::SystemDirectory) -Verb RunAs -WindowStyle Hidden -PassThru
$checked=$passed=$finished=$false
$waitingForPhone=$false
$lastCount=0
$failure=''
try{
    while(!$proc.HasExited){
        if([IO.File]::Exists($path)){
            try{$lines=@(Get-Content -LiteralPath $path -Encoding utf8)}catch{Start-Sleep -Milliseconds 120;continue}
            if($lines.Count -gt $lastCount){
                $lines[$lastCount..($lines.Count-1)]|Where-Object {$_ -notlike 'LILT_ETW seq=*'}|Out-Host
                $lastCount=$lines.Count
            }
            if($lines -match '^TRANSACTION_END '){
                $lines|Set-Content -LiteralPath "$work\status.log" -Encoding utf8
                [IO.File]::WriteAllText("$work\log-read",'1')
                $finished=$true
                break
            }
            if(!$checked -and $lines -contains 'READY_FOR_STANDARD_USER_CHECK' -and
                (!$waitingForPhone -or $lines -contains 'READY_AFTER_HFP_REFRESH')){
                $checked=$true
                try{
                    if($lines -notcontains 'TEMPORARY_ROOT_REMOVED'){throw 'Trust removal not confirmed.'}
                    for($try=1;$try -le 2;$try++){
                        Assert-CleanTrust $thumb
                        Assert-Profile $true
                        Assert-Idle
                        try{
                            $verify=@('--verify-input',$id,'--synthetic')
                            if($SilentDuplex){
                                Assert-SameHeadset $pair
                                $verify+=@('--silent-hfp-output',$render)
                            }
                            $report=Read-Report $exe $verify
                            $report|ConvertTo-Json -Depth 9|Set-Content -LiteralPath "$work\verification.json" -Encoding utf8
                            Assert-LiveReport $report
                            if($SilentDuplex){Assert-SameHeadset $pair}
                            $report|ConvertTo-Json -Depth 9 -Compress|Write-Host
                            break
                        }catch{
                            $problem=$_.Exception.Message
                            $phase=if($waitingForPhone){'hfp'}else{'capture'}
                            $problem|Set-Content -LiteralPath "$work\$phase-attempt-$try.log" -Encoding utf8
                            if($try -ne 1 -or $problem -notmatch '录音时钟尚未稳定|录音数据无效或不连续 \(flags=0x[0-9a-f]+,'){throw}
                            Write-Host 'Retrying a complete fresh measurement after a Bluetooth timing interruption.'
                            Start-Sleep -Milliseconds 900
                        }
                    }
                    Assert-CleanTrust $thumb
                    Assert-Profile $true
                    Assert-Idle
                    [IO.File]::WriteAllText("$work\passed",'1')
                    $passed=$true
                }catch{
                    $failure=$_.Exception.Message
                    Write-Warning $failure
                    if($AllowPhoneRestart -and !$waitingForPhone -and
                        $failure -cmatch ' · (普通录音|通信录音)，未收到音效回调，没有送出测试音\z'){
                        Start-Sleep -Milliseconds 1400
                        Assert-CleanTrust $thumb
                        Assert-Idle
                        Assert-Profile $true
                        Assert-SameHeadset $pair
                        $waitingForPhone=$true
                        $checked=$false
                        [IO.File]::WriteAllText("$work\no-callback",'1')
                    }else{[IO.File]::WriteAllText("$work\failed",'1')}
                }
            }
        }
        Start-Sleep -Milliseconds 160
    }
}finally{
    if(!$passed -and !$proc.HasExited){[IO.File]::WriteAllText("$work\failed",'1')}
    $proc.WaitForExit()
    Assert-CleanTrust $thumb
    Write-Host 'Temporary trust and private key absent.'
    $roles=[LiltTrialAudioState]::ReadRoleIds()
    $labels='capture-console','capture-media','capture-communications','render-console','render-media','render-communications'
    $changed=@(foreach($i in 0..5){if($roles[$i] -ne $meta.Roles[$i]){$labels[$i]}})
    Write-Host "Changed default roles = $($changed.Count) $($changed -join ' ')"
    Write-Host "Protected effects intact = $($meta.Effects -ceq [Lilt.Deployment.HeadsetGuard]::ProtectedState($id,$false))"
}
if(!$finished){throw "The helper stopped before completion, exit $($proc.ExitCode)."}
if($proc.ExitCode -ge 3){throw 'The protected status log requires review.'}
$kept=($proc.ExitCode -eq 0 -and $passed)
Assert-Profile $kept
if(!$kept){
    if([Lilt.Deployment.HeadsetFx]::Read($id) -cne 'ProxyOk modes=Absent mfx=Absent'){throw 'FX cache still contains the trial.'}
    Write-Host 'Independent rollback check passed. The original input, output, other microphones and defaults are intact.'
    throw "Headset verification did not pass. $failure"
}
if($lines -notcontains 'BOTH_MODES_VERIFIED_CAPTURE_COMPONENT_RETAINED'){throw 'Missing confirmation.'}
Write-Host 'AirPods capture verified and retained. No other endpoint was reconfigured.'
