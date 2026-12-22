#Requires -Version 7.0
# Development only. Requires explicit consent for UAC, temporary trust and PnP.
[CmdletBinding()]
param([Parameter(Mandatory)][switch]$LocalTrial)
$ErrorActionPreference='Stop'
if(!$LocalTrial){throw 'Use only with explicit permission for a local installation trial.'}
$project=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
Push-Location -LiteralPath $project
$oldCheck=$env:LILT_Y360_LIVE_CHECK
$oldComm=$env:LILT_Y360_LIVE_COMMUNICATIONS
try {
    if(Test-Path -LiteralPath '.local\env.ps1'){. .\.local\env.ps1}
    . "$PSScriptRoot\LocalSigning.ps1"
    . "$PSScriptRoot\StarY360Roles.ps1"
    $env:LILT_Y360_LIVE_CHECK=$null
    $env:LILT_Y360_LIVE_COMMUNICATIONS=$null
    $common=@('test','--offline','--locked','--release','--target-dir','.local/star-target','--features','star-pilot')
    $build=& cargo @common --no-run --message-format=json | ForEach-Object {$_ | ConvertFrom-Json -Depth 40} |
         Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'lilt' -and $_.profile.test -and $_.executable }
    if($LASTEXITCODE -or @($build).Count -ne 1){throw 'Missing diagnostic binary.'}
    $binary=$build.executable
    function Assert-LiltProbe([string]$Name,[string]$LogFile){
        $lines=& $binary --ignored --exact "endpoint_raw::tests::$Name" --nocapture --test-threads=1 2>&1
        $code=$LASTEXITCODE
        $lines | ForEach-Object {$_.ToString()} | Out-Host
        if($LogFile){$lines | ForEach-Object {$_.ToString()} | Set-Content -LiteralPath $LogFile}
        if($code -ne 0 -or ($lines -join ' ') -notmatch 'test result: ok\. 1 passed'){throw "Device probe failed: $Name"}
    }
    function Read-LiltDefaultSnapshot {
        $probe=Join-Path $project '.local\defaults-probe\target\debug\defaults-probe.exe'
        $items=(& $probe | ConvertFrom-Json).defaults
        if($LASTEXITCODE -ne 0 -or @($items).Count -ne 6){throw 'Unable to record the original six Windows audio roles.'}
        ($items | Select-Object flow,role,id | ConvertTo-Json -Compress)
    }
    function Wait-LiltStarState([string]$Phase,[bool]$RequireEffect,[int]$Timeout=18) {
        # Never reuse the old endpoint registry path. Both SWD children can be
        # replaced while PnP is applying the extension or unwinding a trial.
        $deadline=[DateTime]::UtcNow.AddSeconds($Timeout)
        $lastReason='The audio endpoints are not ready.'
        do {
            try {
                $now=& "$PSScriptRoot\Inspect-StarY360.ps1" -ObserveTrial -ExpectedParent $hw.Parent
                $now | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath "$work\$Phase-device.json"
                $roles=Read-LiltDefaultSnapshot
                $roles | Set-Content -LiteralPath "$work\$Phase.json"
                Assert-LiltStarRoles -BeforeDevice $hw -CurrentDevice $now -BeforeJson $before -CurrentJson $roles
                if($RequireEffect){
                    if(!$now.FxAvailable -or !$now.EffectRegistered -or !$now.PriorLiltInterface -or $now.EffectsDisabled){
                        throw 'The current capture endpoint does not have the enabled Lilt MFX registration.'
                    }
                } elseif($now.EffectRegistered -or $now.PriorLiltInterface) {
                    throw 'Lilt registration remains after rollback.'
                }
                if($now.MixFormat -eq 'Unexpected'){throw 'Unexpected capture engine format.'}
                # The device can already be active before the session service
                # and audio engine have their format. Do not race that transition.
                if($RequireEffect -and $now.MixFormat -eq 'Pending' -and [DateTime]::UtcNow -lt $deadline.AddSeconds(-4)){
                    throw 'Waiting for AudioSrv to publish the mix format.'
                }
                return $now
            } catch {
                $lastReason=$_.Exception.Message
                Add-Content -LiteralPath "$work\$Phase-poll.log" -Value "$([DateTime]::UtcNow.ToString('o')) $lastReason"
            }
            Start-Sleep -Milliseconds 450
        } while([DateTime]::UtcNow -lt $deadline)
        throw "Star Y360 $Phase verification timed out. $lastReason"
    }
    $candidate=(Get-Content -LiteralPath '.local\endpoint-qa\candidate-path.txt' -Raw).Trim()
    if([IO.Path]::GetDirectoryName($candidate) -ne "$project\.local\y360-candidates" -or [IO.Path]::GetFileName($candidate) -notmatch '^unsigned-[a-f0-9]{32}$'){throw 'Expected an isolated WDK build.'}
    $hw=& "$PSScriptRoot\Inspect-StarY360.ps1"
    Assert-LiltProbe 'verify_idle_before_trial'
    $before=Read-LiltDefaultSnapshot
    Assert-LiltStarRoles -BeforeDevice $hw -CurrentDevice $hw -BeforeJson $before -CurrentJson $before
    $run=[guid]::NewGuid().ToString('N')
    $work=Join-Path $project ".local\endpoint-qa\test-$run"
    $null=New-Item -ItemType Directory -Path $work
    $work | Set-Content -LiteralPath .local\endpoint-qa\last-trial.txt
    $before | Set-Content -LiteralPath "$work\before.json"
    $hw | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath "$work\before-device.json"
    $signed=Join-Path $work 'signed'
    Copy-Item -LiteralPath $candidate -Destination $signed -Recurse
    $signature=New-LiltLocalSignature -Folder $signed
    $thumb=$signature.Thumbprint
    $dll=(Get-FileHash -LiteralPath "$signed\component\lilt_capture_mfx_2.dll").Hash
    $extcat=(Get-FileHash -LiteralPath "$signed\extension\LiltY360Ext.cat").Hash
    $apocat=(Get-FileHash -LiteralPath "$signed\component\LiltCapture.cat").Hash
    $win=[Environment]::GetFolderPath('Windows')
    $shell=Join-Path $PSHOME 'pwsh.exe'
    $publisher=Get-AuthenticodeSignature -LiteralPath $shell
    if($publisher.Status -ne 'Valid' -or $publisher.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation,'){throw 'PowerShell 7 signature failed.'}
    $admin=Join-Path $PSScriptRoot 'Invoke-LiltElevatedTrial.ps1'
    $status=Join-Path ([Environment]::GetFolderPath('ProgramFiles')) "Lilt-Y360-$run\status.log"
    $argsList=@('-NoProfile','-NonInteractive','-File',('"' + $admin + '"'),'-Run',$run,'-Thumb',$thumb,'-DllHash',$dll,'-ExtCatHash',$extcat,'-ApoCatHash',$apocat)
    Assert-LiltProbe 'verify_idle_before_trial'
    Write-Host 'Requesting Windows approval for the local Star Y360 trial.'
    $proc=Start-Process -FilePath $shell -ArgumentList $argsList -WorkingDirectory "$win\System32" -Verb RunAs -WindowStyle Hidden -PassThru
    $checked=$false
    $failed=$null
    $prev=0
    while(!$proc.HasExited){
        if(Test-Path -LiteralPath $status -PathType Leaf){
            try {$lines=@(Get-Content -LiteralPath $status -Encoding utf8)} catch {Start-Sleep -Milliseconds 200; continue}
            if($lines.Count -gt $prev){
                $lines[$prev..($lines.Count-1)] | ForEach-Object {$_ -replace '([A-Fa-f0-9]{32,})','<id>'} | Out-Host
                $prev=$lines.Count
                $lines | Set-Content -LiteralPath "$work\status.log"
            }
            if($lines -match '^TRANSACTION_END '){
                [IO.File]::WriteAllText("$work\log-read","1")
                break
            }
            if(!$checked -and $lines -contains 'READY_FOR_STANDARD_USER_CHECK'){
                $checked=$true
                try {
                    try {
                        $current=Wait-LiltStarState 'installed' $true 14
                    } finally {
                        # Read-only diagnostic. It cannot grant a pass or start capture.
                        try { Assert-LiltProbe 'diagnose_capture_registration' "$work\registration.log" }
                        catch { Write-Warning $_.Exception.Message }
                    }
                    Write-Host "Capture MFX verified. Rebuilt endpoints: input=$($current.CaptureId -ne $hw.CaptureId), output=$($current.RenderId -ne $hw.RenderId)."
                    $repo=Join-Path $win 'System32\DriverStore\FileRepository'
                    $matchesInstalled=@(Get-ChildItem -LiteralPath $repo -Directory -Filter 'liltcapture.inf_amd64_*' | ForEach-Object {
                        $image=Join-Path $_.FullName 'lilt_capture_mfx_2.dll'
                        if([IO.File]::Exists($image) -and (Get-FileHash -LiteralPath $image).Hash -eq $dll){$image}
                    })
                    if($matchesInstalled.Count -ne 1){throw 'Expected exactly one matching device build in the Driver Store.'}
                    Write-Host 'Installed device binary matches this build.'
                    $factory=Join-Path $project '.local\y360-apo-target\release\examples\factory.exe'
                    & $factory $current.CaptureId | Set-Content -LiteralPath "$work\new-endpoint-factory.log"
                    if($LASTEXITCODE){throw 'Device DLL failed discovery on the new endpoint.'}
                    $env:LILT_Y360_LIVE_CHECK='1'
                    Assert-LiltProbe 'verify_installed_capture' "$work\capture-default.log"
                    $env:LILT_Y360_LIVE_COMMUNICATIONS='1'
                    Assert-LiltProbe 'verify_installed_capture' "$work\capture-communications.log"
                    $null=Wait-LiltStarState 'verified' $true 10
                    [IO.File]::WriteAllText("$work\passed","1")
                } catch {
                    $failed=$_.Exception.Message
                    Write-Warning $failed
                    [IO.File]::WriteAllText("$work\failed","1")
                }
            }
        }
        Start-Sleep -Milliseconds 200
    }
    $proc.WaitForExit()
    try {
        foreach($store in @('LocalMachine\Root','LocalMachine\TrustedPublisher','CurrentUser\My')){
            if(Test-Path -LiteralPath "Cert:\$store\$thumb"){throw "Temporary certificate remains in $store"}
        }
        Write-Host 'Temporary signing certificate absent from all three stores.'
    } finally {
        $completed=($proc.ExitCode -eq 0 -and $checked -and !$failed)
        $after=Wait-LiltStarState 'after' $completed 25
        Write-Host "All six Windows audio roles verified. Rebuilt endpoints: input=$($after.CaptureId -ne $hw.CaptureId), output=$($after.RenderId -ne $hw.RenderId)."
    }
    if($proc.ExitCode -ne 0 -or !$checked -or $failed){throw "Trial unsuccessful, elevated exit code $($proc.ExitCode). $failed"}
    Write-Host 'PASS: Live capture audio verified in both categories.'
} finally {
    $env:LILT_Y360_LIVE_CHECK=$oldCheck
    $env:LILT_Y360_LIVE_COMMUNICATIONS=$oldComm
    Pop-Location
}
