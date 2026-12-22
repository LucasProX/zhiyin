#Requires -Version 7.0
# Explicit local trial only. Run from the interactive, unelevated desktop.
# Prepare signs a fresh copy; it does not install anything or open the mic.
[CmdletBinding(PositionalBinding=$false, DefaultParameterSetName='Prepare')]
param(
    [Parameter(Mandatory,ParameterSetName='Prepare')][switch]$Prepare,
    [Parameter(Mandatory,ParameterSetName='Run')][ValidatePattern('\A[0-9a-f]{32}\z')][string]$Run,
    [switch]$RefreshHalo,
    [ValidatePattern('\A[0-9a-f]{32}\z')][string]$RetryFrom
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$false
$project=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$setup=Join-Path $PSScriptRoot 'Set-LiltCapture.ps1'
$admin=Join-Path $PSScriptRoot 'Invoke-HaloTrial.ps1'
$base=[Environment]::GetFolderPath('ProgramFiles')
$shell=Join-Path $PSHOME 'pwsh.exe'
$oldId=$env:LILT_HFP_TARGET
$oldCheck=$env:LILT_HFP_CHECK
function Assert-HaloProbe([string]$Stage) {
    $name=if ($Stage -eq 'idle') { 'verify_halo_idle' } else { 'verify_halo_capture' }
    $env:LILT_HFP_CHECK=$Stage
    $lines=@(& $binary --ignored --exact "endpoint_raw::tests::$name" --nocapture --test-threads=1 2>&1 |
        ForEach-Object {$_.ToString()})
    $rc=$LASTEXITCODE
    $lines | Set-Content -LiteralPath "$work\$Stage.log" -Encoding utf8
    $lines | Where-Object { $_ -and $_ -notmatch '^running|^test result:' } | Out-Host
    if ($rc -or ($lines -join ' ') -notmatch 'test result: ok\. 1 passed') { throw "Halo verification failed: $Stage" }
}
function Assert-CleanHaloTrust([string]$Thumbprint) {
    foreach ($store in 'LocalMachine\Root','LocalMachine\TrustedPublisher','CurrentUser\My','CurrentUser\Root','CurrentUser\TrustedPublisher') {
        if (Test-Path -LiteralPath "Cert:\$store\$Thumbprint") { throw "Temporary certificate remains in $store" }
    }
    $signRun=if ($RetryFrom) { $RetryFrom } else { $Run }
    if ([Security.Cryptography.CngKey]::Exists("Lilt-Halo-$signRun",[Security.Cryptography.CngProvider]::MicrosoftSoftwareKeyStorageProvider)) {
        throw 'Temporary private key remains.'
    }
}
function Assert-HaloState([string]$Expected) {
    $status=& $setup -EndpointId $target.EndpointId
    if (!$status.HandsFree -or $status.Name -cne $target.Name -or $status.Status -ne $Expected) {
        throw "Unexpected final state: $($status.Status) $($status.Reason)"
    }
    if (([LiltTrialAudioState]::ReadRoleIds() -join '|') -ne $before) { throw 'A default audio device changed.' }
    if (![LiltTrialAudioState]::IsCaptureIdle($target.EndpointId)) { throw 'Halo capture is not idle.' }
}
Push-Location $project
try {
    if (Test-Path -LiteralPath '.local\env.ps1') { . .\.local\env.ps1 }
    $sig=Get-AuthenticodeSignature -LiteralPath $shell
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation,') { throw 'PowerShell signature failed.' }
    $identity=[Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        if ([Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
            throw 'The test harness must not be elevated.'
        }
    } finally { $identity.Dispose() }
    $list=@(& $setup | Where-Object { $_.HandsFree -and $_.Name -ceq '花再 Halo Soundbar Hands-Free' })
    if ($list.Count -ne 1 -or $list[0].Status -ne 'Candidate') { throw 'Expected exactly one available, unbound Halo HFP microphone.' }
    if (($RetryFrom -and !$RefreshHalo) -or ((Test-Path -LiteralPath "$base\Lilt") -and !$RetryFrom) -or (Test-Path -LiteralPath 'HKLM:\SOFTWARE\Lilt')) {
        throw 'An existing Lilt registration is not part of this trial.'
    }
    $target=$list[0]
    $guid=[Lilt.Deployment.CapturePlan]::GuidPart($target.EndpointId).Trim('{}')
    $env:LILT_HFP_TARGET=$target.EndpointId
    Add-Type -Path (Join-Path $PSScriptRoot '..\TrialAudioState.cs')
    $before=[LiltTrialAudioState]::ReadRoleIds() -join '|'
    Assert-HaloState 'Candidate'
    if ($RefreshHalo) {
        . "$PSScriptRoot\HaloDevice.ps1"
        $read=[Lilt.Deployment.RegistryTransaction]::new($false)
        try {
            $wave=[Lilt.Deployment.HaloWave]::Resolve($read,$target.EndpointId)
            if ($wave.Active($read)) { throw 'An existing interface registration is outside this trial.' }
        } finally { $read.Dispose() }
        $pair=Get-HaloPair $wave
        Assert-HaloPairIdle $pair
        $playback=Read-HaloPlaybackFx $pair
        Write-Host "Exact Halo HFP instance idle. Checking $($pair.Render.Count) playback endpoints."
    }
    $build=@(& cargo test --offline --locked --release --features universal --no-run --message-format=json |
        ForEach-Object { $_ | ConvertFrom-Json -Depth 40 } |
        Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'lilt' -and $_.profile.test -and $_.executable })
    if ($LASTEXITCODE -or $build.Count -ne 1) { throw 'Expected one diagnostic program.' }
    $binary=$build[0].executable
    $folder=Join-Path $project '.local\hfp-trials'
    if ($Prepare) {
        $Run=[guid]::NewGuid().ToString('N')
        $null=New-Item -ItemType Directory -Path (Join-Path $folder $Run)
    }
    $work=Join-Path $folder $Run
    $record=Join-Path $work 'trial.json'
    Assert-HaloProbe 'idle'
    if ($Prepare) {
        if ($RetryFrom) {
            # Use only this verified trial's identical signed copy. No new
            # key is created and a loaded image is never overwritten.
            $prior=Join-Path $folder $RetryFrom
            $receipt=Get-Content -LiteralPath "$prior\trial.json" -Raw | ConvertFrom-Json
            $log=@(Get-Content -LiteralPath "$prior\status.log")
            if ($receipt.Run -cne $RetryFrom -or $receipt.Guid -ne $guid -or !$receipt.RefreshHalo -or
                $receipt.Thumb -notmatch '\A[0-9A-F]{40}\z' -or $receipt.Hash -notmatch '\A[0-9A-F]{64}\z' -or
                $log -notcontains 'ROLLBACK_CONFIRMED_NATIVE_FX_INTACT' -or $log -notcontains 'TRANSACTION_END 3' -or
                !($log -match '^FILE_REVIEW_REQUIRED ') -or
                $receipt.Hash -cne (Get-FileHash -LiteralPath "$base\Lilt\Audio\LiltCaptureUniversal.dll").Hash) {
                throw 'No exact rolled-back local image for reuse.'
            }
            $localSignature=[pscustomobject]@{Thumbprint=$receipt.Thumb;Hash=$receipt.Hash}
            foreach ($file in @("Lilt-$($receipt.Thumb).cer",'LiltCaptureUniversal.dll')) {
                [IO.File]::Copy("$prior\$file","$work\$file",$false)
            }
        } else {
            . "$PSScriptRoot\HaloSigning.ps1"
            $localSignature=New-LiltHaloSignature -Run $Run
        }
        Assert-CleanHaloTrust $localSignature.Thumbprint
        [ordered]@{Run=$Run; RetryFrom=$RetryFrom; Guid=$guid; RefreshHalo=$RefreshHalo.IsPresent; Thumb=$localSignature.Thumbprint; Hash=$localSignature.Hash
            BinaryHash=(Get-FileHash -LiteralPath $binary).Hash; AdminHash=(Get-FileHash -LiteralPath $admin).Hash} |
            ConvertTo-Json | Set-Content -LiteralPath $record
        Write-Host 'Signed image verified. No private key, trust or audio changes.'
        Write-Output $Run
        return
    }
    $manifest=Get-Content -Raw -LiteralPath $record | ConvertFrom-Json
    $thumb=$manifest.Thumb
    $pin=$manifest.Hash
    if ($manifest.Run -cne $Run -or $manifest.RetryFrom -cne $RetryFrom -or $manifest.RefreshHalo -ne $RefreshHalo.IsPresent -or $manifest.Guid -ne $guid -or $thumb -notmatch '\A[0-9A-F]{40}\z' -or
        $pin -notmatch '\A[0-9A-F]{64}\z' -or $manifest.AdminHash -cne (Get-FileHash -LiteralPath $admin).Hash -or
        $manifest.BinaryHash -cne (Get-FileHash -LiteralPath $binary).Hash -or
        $pin -cne (Get-FileHash -LiteralPath "$work\LiltCaptureUniversal.dll").Hash) { throw 'Trial inputs changed. Prepare a fresh trial.' }
    foreach ($marker in 'started','passed','failed','log-read') {
        if (Test-Path -LiteralPath "$work\$marker") { throw 'Use a fresh trial directory.' }
    }
    Assert-CleanHaloTrust $thumb
    Assert-HaloState 'Candidate'
    $statusPath=Join-Path $base "Lilt-Halo-$Run\status.log"
    $argsList=@('-NoProfile','-NonInteractive','-File',('"'+$admin+'"'),'-Run',$Run,'-Thumb',$thumb,'-DllHash',$pin,'-EndpointGuid',$guid)
    if ($RefreshHalo) { $argsList+='-RefreshHalo' }
    if ($RetryFrom) { $argsList+=@('-RetryFrom',$RetryFrom) }
    Write-Host 'Requesting Windows approval for the exact Halo HFP microphone.'
    [IO.File]::WriteAllText("$work\started",'1')
    $proc=Start-Process -FilePath $shell -ArgumentList $argsList -WorkingDirectory ([Environment]::SystemDirectory) -Verb RunAs -WindowStyle Hidden -PassThru
    $checked=$false
    $verified=$false
    $lastCount=0
    $errorText=''
    try {
        while (!$proc.HasExited) {
            if ([IO.File]::Exists($statusPath)) {
                try { $lines=@(Get-Content -LiteralPath $statusPath -Encoding utf8) }
                catch { Start-Sleep -Milliseconds 150; continue }
                if ($lines.Count -gt $lastCount) {
                    $lines[$lastCount..($lines.Count-1)] | Where-Object { $_ -notlike 'LILT_ETW seq=*' } | Out-Host
                    $lastCount=$lines.Count
                }
                if ($lines -match '^TRANSACTION_END ') {
                    $lines | Set-Content -LiteralPath "$work\status.log"
                    [IO.File]::WriteAllText("$work\log-read",'1')
                    break
                }
                if (!$checked -and $lines -contains 'READY_FOR_STANDARD_USER_CHECK') {
                    $checked=$true
                    try {
                        Assert-CleanHaloTrust $thumb
                        Assert-HaloState 'Bound'
                        if ((Get-FileHash -LiteralPath "$base\Lilt\Audio\LiltCaptureUniversal.dll").Hash -cne $pin) { throw 'Wrong installed image.' }
                        # Allow Bluetooth mode negotiation from the device refresh to finish.
                        Start-Sleep -Milliseconds 1200
                        foreach ($stage in 'tones','calls','phrase','passive') {
                            try { Assert-HaloProbe $stage }
                            catch {
                                if ($stage -eq 'passive' -or !(Test-Path -LiteralPath "$work\$stage.log") -or
                                    (Get-Content -Raw -LiteralPath "$work\$stage.log") -notmatch '(不连续 \(flags=0x[0-9a-f]+,|Bluetooth clock did not settle)') { throw }
                                Copy-Item -LiteralPath "$work\$stage.log" -Destination "$work\$stage-interrupted.log"
                                Write-Warning 'Interrupted Bluetooth packets. Rechecking the entire measurement with a new client.'
                                Start-Sleep -Milliseconds 800
                                Assert-HaloState 'Bound'
                                Assert-HaloProbe $stage
                            }
                            Assert-HaloState 'Bound'
                            Start-Sleep -Milliseconds 350
                        }
                        Assert-CleanHaloTrust $thumb
                        [IO.File]::WriteAllText("$work\passed",'1')
                        $verified=$true
                    } catch {
                        $errorText=$_.Exception.Message
                        Write-Warning $errorText
                        [IO.File]::WriteAllText("$work\failed",'1')
                    }
                }
            }
            Start-Sleep -Milliseconds 150
        }
    } finally {
        if (!$verified -and !$proc.HasExited) { [IO.File]::WriteAllText("$work\failed",'1') }
        $proc.WaitForExit()
        Assert-CleanHaloTrust $thumb
        Write-Host 'Temporary trust and private key absent.'
        if ($RefreshHalo) {
            $now=Get-HaloPair $wave
            Assert-SameHaloPair $pair $now
            if ((Read-HaloPlaybackFx $now) -cne $playback) { throw 'Playback effect change detected.' }
            Write-Host 'Halo capture and both playback identities confirmed. Playback effects unchanged.'
        }
    }
    if (!$verified -or $proc.ExitCode -ne 0) {
        Assert-HaloState 'Candidate'
        if (Test-Path -LiteralPath "$base\Lilt\Audio\LiltCaptureUniversal.dll") { throw 'Check leftover trial image.' }
        Write-Host 'Original Halo state and default roles confirmed.'
        throw "Halo trial did not pass. Status $($proc.ExitCode). $errorText"
    }
    Assert-HaloState 'Bound'
    Write-Host 'PASS Halo: both shared modes, mute, ordered tones, translated speech, passive join/leave and six defaults.'
} finally {
    $env:LILT_HFP_TARGET=$oldId
    $env:LILT_HFP_CHECK=$oldCheck
    Pop-Location
}
