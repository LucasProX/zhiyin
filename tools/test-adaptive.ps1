#Requires -Version 7.0
# Building and testing a private workstation tree never starts a live audio stream.
# Use the Lilt device panel separately for opt-in, local synthetic loopback.
[CmdletBinding()]
param([switch]$Regression,[switch]$Voice,[switch]$Preview,[switch]$SkipSpeech,[switch]$UseLocal)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
Set-StrictMode -Version Latest
$previous=$env:LILT_DEVICE_HOST
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    if(Test-Path -LiteralPath '.local\env.ps1'){. .\.local\env.ps1}
    $null=New-Item -ItemType Directory -Path '.local' -Force
    $null=New-Item -ItemType Directory -Path 'target\verification' -Force
    $dest=(Resolve-Path -LiteralPath 'target\verification').Path
    $checker=Join-Path $dest 'Lilt.Compatibility.exe'
    $broker=Join-Path $dest 'Lilt.DeviceHost.exe'
    $exe=Join-Path $dest 'Lilt.exe'
    if(Get-Process -Name Lilt -ErrorAction SilentlyContinue| Where-Object {$_.Path -eq $exe}){throw 'Verification target is in use.'}
    function Invoke-LiltReport([string]$App,[string[]]$Arguments) {
        $line=(& $App @Arguments|Out-String).Trim()
        if($LASTEXITCODE -ne 0 -or !$line){throw "No successful report from $App."}
        return $line|ConvertFrom-Json
    }
    function Assert-LiltTest([bool]$Ok,[string]$Failure){
        if(!$Ok){throw $Failure}
    }
    function Sync-LiltLocalBuild {
        # Promote only this run's tested files. The main executable embeds the
        # exact host bytes, so a mixed build cannot use the device panel.
        $local=(New-Item -ItemType Directory -Path 'target\adaptive' -Force).FullName
        $names=@('Lilt.DeviceHost.exe','Lilt.Compatibility.exe','Lilt.exe')
        foreach($name in $names){
            $path=Join-Path $local $name
            $running=Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($name)) -ErrorAction SilentlyContinue |
                Where-Object {$_.Path -eq $path}
            if($running){throw "$name is in use. The live build was left alone."}
            if((Test-Path -LiteralPath $path) -and ((Get-Item -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint)){
                throw "Unexpected link at $path"
            }
        }
        $backup=(New-Item -ItemType Directory -Path ('.local\adaptive-backup-'+[Guid]::NewGuid().ToString('N'))).FullName
        $changed=[Collections.Generic.Stack[string]]::new()
        $hashes=@{}
        try {
            foreach($name in $names){
                $from=Join-Path $dest $name
                $file=Join-Path $local $name
                $stage=Join-Path $backup "$name.new"
                $hashes[$name]=(Get-FileHash -LiteralPath $from -Algorithm SHA256).Hash
                Copy-Item -LiteralPath $from -Destination $stage
                Assert-LiltTest ((Get-FileHash -LiteralPath $stage).Hash -ceq $hashes[$name]) "Staging failed for $name"
                if(Test-Path -LiteralPath $file){
                    if((Get-FileHash -LiteralPath $file).Hash -ceq $hashes[$name]){
                        Remove-Item -LiteralPath $stage
                        continue
                    }
                    [IO.File]::Replace($stage,$file,(Join-Path $backup $name))
                }else{[IO.File]::Move($stage,$file)}
                $changed.Push($name)
            }
            foreach($name in $names){
                Assert-LiltTest ((Get-FileHash -LiteralPath (Join-Path $local $name)).Hash -ceq $hashes[$name]) "Hash mismatch for $name"
            }
            $report=Invoke-LiltReport (Join-Path $local 'Lilt.exe') @('--check-inputs')
            $standalone=Invoke-LiltReport (Join-Path $local 'Lilt.Compatibility.exe') @('--report')
            Assert-LiltTest (!$report.captureStarted -and !$report.defaultsChanged -and !$report.graphVerified -and
                !$report.adapter.trusted -and $report.enginePresent -and $standalone.inventoryOnly -and !$standalone.error -and
                $report.adapter.devices.Count -eq $standalone.inputs.Count -and $report.adapter.candidates -eq $standalone.candidates -and
                $report.adapter.note -eq $inv.adapter.note) 'Local build inventory verification failed.'
        }catch{
            while($changed.Count){
                $name=$changed.Pop()
                $file=Join-Path $local $name
                $old=Join-Path $backup $name
                if((Get-FileHash -LiteralPath $file).Hash -cne $hashes[$name]){Write-Warning "External change, retained backup at $backup";continue}
                if(Test-Path -LiteralPath $old){Copy-Item -LiteralPath $old -Destination $file -Force}
                else{Remove-Item -LiteralPath $file}
            }
            throw
        }
        Write-Host "Verified local build at $local. Previous files at $backup."
    }
    if($UseLocal -and $SkipSpeech){throw 'The local build needs the speech checks. Omit -SkipSpeech.'}
    node --check ui/app.js
    pwsh -NoProfile -File .\tools\build-device-host.ps1 -OutputFolder verification
    pwsh -NoProfile -File .\tools\build-compatibility.ps1 -OutputFolder verification | Out-Null
    $env:LILT_DEVICE_HOST=$broker
    $first=Invoke-LiltReport $broker @('--internal')
    $public=Invoke-LiltReport $broker @('--inventory')
    $small=Invoke-LiltReport $checker @('--report')
    Assert-LiltTest ($first.stamp -cmatch '^[A-F0-9]{64}$' -and $first.stamp -ne 'E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855') 'Inventory scope is empty.'
    Assert-LiltTest (!$public.stamp -and !$public.canInstall -and !($public.devices|Where-Object {$_.id -or $_.fingerprint})) 'Unexpected public metadata or writable host.'
    Assert-LiltTest ($small.schema -eq 'lilt-compatibility/1' -and $small.inventoryOnly -and !$small.captureStarted -and !$small.installAttempted -and !$small.graphVerified -and !$small.settingsChanged) 'Invalid compatibility scope.'
    Assert-LiltTest ($small.inputs.Count -eq $public.devices.Count -and $small.candidates -eq $public.candidates) 'Device inventory changed, please rerun when stable.'
    $portable=(New-Item -ItemType Directory -Force -Path ".local\compat-$([Guid]::NewGuid().ToString('N'))").FullName
    $standalone=Join-Path $portable 'Lilt.Compatibility.exe'
    Copy-Item -LiteralPath $checker -Destination $standalone
    try {
        Push-Location -LiteralPath $portable
        try {
            $single=Invoke-LiltReport $standalone @('--report')
            Assert-LiltTest (($single|ConvertTo-Json -Compress -Depth 10) -eq ($small|ConvertTo-Json -Compress -Depth 10)) 'Standalone checker disagrees.'
        } finally { Pop-Location }
    } finally {
        Remove-Item -LiteralPath $standalone -Force
        [IO.Directory]::Delete($portable,$false)
    }
    & .\tools\test-compatibility-reports.ps1 -Checker $checker
    pwsh -NoProfile -File .\endpoint\driver\universal\Test-Adaptive.ps1
    pwsh -NoProfile -File .\notes\research\Measure-CaptureCandidates.ps1 | Out-Null
    $suite=@{OutputFolder='verification';Regression=$Regression;SkipSpeech=$SkipSpeech}
    & .\tools\test-universal.ps1 @suite
    $inv=Invoke-LiltReport $exe @('--check-inputs')
    Assert-LiltTest (!$inv.captureStarted -and !$inv.graphVerified -and !$inv.defaultsChanged -and !$inv.adapter.trusted -and $inv.adapter.devices.Count -eq $small.inputs.Count) 'Desktop and checker disagree.'
    $tests=@('endpoint::notify::tests::register_and_unregister_without_opening_capture')
    if(!$SkipSpeech) {
        $tests+=@('speech::tests::smoke_translate_and_cancel','audio::tests::speech_round_trip',
            'voice::tests::windows_synthesizes_english_in_memory','personal::tests::fallback_reason_travels_with_actual_system_audio',
            'endpoint_test::process_before_capture_fans_out')
        $system=Invoke-LiltReport $exe @('--check-speech')
        Assert-LiltTest ($system.offline -and !$system.captureStarted -and $system.englishMs -gt 500) 'Local voice engine failed.'
    }
    foreach($case in $tests){
        cargo test --release --features universal --offline --locked $case -- --exact --ignored --test-threads=1
        if($LASTEXITCODE){throw "Fixture failed $case"}
    }
    if($Voice){
        $profile=Invoke-LiltReport $exe @('--check-voice-profile')
        Assert-LiltTest ($profile.syntheticReference -and !$profile.captureStarted -and !$profile.playbackStarted -and $profile.storageRoundtrip -and
            $profile.sampleMs -ge 3000 -and $profile.auditionMs -gt 500 -and $profile.auditionVerified -and
            $profile.cases[0].selected.source -eq 'personal' -and ($profile.cases[0].stages -join ',') -eq 'matching' -and
            ($profile.cases[1].selected.source -eq 'personal' -or ($profile.cases[1].selected.source -eq 'fallback' -and $profile.cases[1].selected.reason))) 'Saved-voice synthesis, readback or fallback is inconsistent.'
        Write-Host "Encrypted synthetic profile round trip passed. Voice selections $($profile.cases[0].selected.source), $($profile.cases[1].selected.source)."
        $chosen=Invoke-LiltReport $exe @('--check-speech','--synthetic-personal')
        Assert-LiltTest ($chosen.offline -and !$chosen.captureStarted -and $chosen.syntheticVoice -eq 'matched' -and $chosen.englishMs -gt 500) 'The voice pipeline did not select matched audio.'
        $voiceReport=Invoke-LiltReport $exe @('--check-personal-voice')
        Assert-LiltTest ($voiceReport.syntheticReference -and !$voiceReport.microphone -and $voiceReport.rate -eq 24000 -and $voiceReport.sentencePreserved) 'Matched English voice did not round trip.'
        $game=Invoke-LiltReport $exe @('--check-game-voice')
        Assert-LiltTest (!$game.captureStarted -and $game.synthetic -and $game.cases[0].matched -and $game.cases[0].english -match 'Two on the left') 'Mandarin callout failed.'
        Write-Host "Synthetic voice checked in $($voiceReport.includingReadbackMs) ms. Preloaded callout in $($game.cases[0].afterReadyMs) ms."
    }
    if($Preview){
        pwsh -NoProfile -File .\tools\build-compatibility.ps1 -OutputFolder verification -Preview | Out-Null
        cargo build --release --features universal,preview --offline --locked
        $previewExe=Join-Path $dest 'Lilt.Preview.exe'
        Copy-Item -LiteralPath .\target\release\lilt.exe -Destination $previewExe -Force
        $start=[DateTime]::UtcNow
        $proc=Start-Process -FilePath $previewExe -WindowStyle Hidden -Wait -PassThru
        Assert-LiltTest ($proc.ExitCode -eq 0) 'WebView preview failed.'
        foreach($name in @('main','enabled','prefs','live','devices','device-headset','success','check-error','output','output-auto','waiting','reconnect','hfp-waiting','hfp-detail','hfp-active','hfp-paired','hfp-idle','inputs','bypass',
            'voice-enroll','voice-recording','voice-review','voice-saved','voice-delete',
            'voice-disabled','voice-enabled','voice-matching','voice-matched','voice-fallback','voice-mini','voice-live','voice-trial','voice-demo','voice-pass')){
            $pic=Get-Item -LiteralPath ".local\universal-qa-$name.png"
            Assert-LiltTest ($pic.Length -gt 10000 -and $pic.LastWriteTimeUtc -ge $start) "Missing or stale preview $name"
        }
        # Leave the ordinary build as the default binary in target/release.
        cargo build --release --features universal --locked --offline
    }
    if($UseLocal){Sync-LiltLocalBuild}
    Write-Host 'PASS. The checker ran by itself. No capture, device edit, certificate import, package or upload.'
}finally{
    $env:LILT_DEVICE_HOST=$previous
    Pop-Location
}
