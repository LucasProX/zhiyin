#Requires -Version 7.0
# Regression fixtures only. Each simulated input is a classification, never a real device ID.
[CmdletBinding()]
param([string]$Checker=(Join-Path $PSScriptRoot '..\target\adaptive\Lilt.Compatibility.exe'))
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$measure=Join-Path $PSScriptRoot 'measure-compatibility.ps1'
$work=(New-Item -ItemType Directory -Path (Join-Path $PSScriptRoot ('..\.local\报告验证-'+[Guid]::NewGuid().ToString('N'))) -Force).FullName
$written=[Collections.Generic.List[string]]::new()
function Write-LiltFixture([string]$Leaf,[string]$Content){
    $file=Join-Path $work ($Leaf+'.json')
    $written.Add($file)
    [IO.File]::WriteAllText($file,$Content,[Text.UTF8Encoding]::new($false))
}
try{
    $local=(& $Checker --report|Out-String).Trim()
    if($LASTEXITCODE -ne 0){throw 'Local inventory is unavailable'}
    $scan=$local | ConvertFrom-Json
    Write-LiltFixture '本机' $local
    $single=& $measure -Path $work -Json | ConvertFrom-Json
    if($single.reports -ne 1 -or $single.inputs -ne $scan.inputs.Count -or $single.registered -ne $scan.registered -or
        $single.candidates -ne $scan.candidates -or $single.invalidFiles -ne 0){throw 'The report reader disagrees with the checker'}
    $template=[ordered]@{
        schema='lilt-compatibility/1';platform='windows-x64';windowsBuild=22631
        webViewRegistered=$true;desktopEnglishRegistered=$true;inventoryOnly=$true;captureStarted=$false
        graphVerified=$false;gameVerified=$false;settingsChanged=$false;installAttempted=$false
        error='';registered=0;candidates=0;inputs=@()
    }
    $empty=$template|ConvertTo-Json -Compress
    Write-LiltFixture '空设备' $empty
    Write-LiltFixture '读取失败' ($empty.Replace('"error":""','"error":"InventoryUnavailable"'))
    $template.desktopEnglishRegistered=$false
    $template.webViewRegistered=$null
    $template.candidates=3
    $template.inputs=@(
        [ordered]@{bus='HFP';driverFamily='bthhfaud';category='Candidate';strategy='NativeHfp'
            reason='PassiveHandsFreeWithMicrosoftProxy';canAttempt=$true;graphVerified=$false}
        [ordered]@{bus='HFP';driverFamily='bthhfaud';category='Candidate';strategy='CaptureEndpointOnly'
            reason='HeadsetCaptureOnly';canAttempt=$true;graphVerified=$false}
        [ordered]@{bus='HDAUDIO';driverFamily='hdaudio';category='Candidate';strategy='PreserveAdjacentEffects'
            reason='NeedsVerifiedDllAndLiveTest';canAttempt=$true;graphVerified=$false}
        [ordered]@{bus='USB';driverFamily='usbaudio2';category='Skipped';strategy='OccupiedMfx'
            reason='ModeInUse';canAttempt=$false;graphVerified=$false}
    )
    $fixture=$template|ConvertTo-Json -Depth 5 -Compress
    Write-LiltFixture '模拟设备' $fixture
    Write-LiltFixture '附带姓名' ($fixture.Replace('"bus":"USB"','"bus":"USB","name":"NEVER_EXPORT_THIS"'))
    Write-LiltFixture '虚报通过' ($fixture.Replace('"graphVerified":false','"graphVerified":true'))
    Write-LiltFixture '损坏文件' '{"schema":'
    Write-LiltFixture '重复字段' ($fixture.Replace('"registered":0','"registered":0,"registered":0'))
    Write-LiltFixture '统计不符' ($fixture.Replace('"candidates":3','"candidates":2'))
    Write-LiltFixture '混用蓝牙适配策略' ($fixture.Replace('CaptureEndpointOnly','NativeHfp'))
    Write-LiltFixture '错误类型' ($fixture.Replace('"canAttempt":true','"canAttempt":"true"'))
    Write-LiltFixture '多余文字' ($fixture.Replace('"ModeInUse"','"NEVER_EXPORT_THIS"'))
    Write-LiltFixture '空输入数组缺失' ($empty.Replace('"inputs":[]','"inputs":null'))
    Write-LiltFixture '不支持的版本' ($empty.Replace('compatibility/1','compatibility/42'))
    Write-LiltFixture '虚拟线伪装成候选' ($fixture.Replace('"bus":"HDAUDIO"','"bus":"ROOT"'))
    $aggregate=& $measure -Path @($work,$written[0]) -Json
    $data=$aggregate|ConvertFrom-Json
    if($aggregate -match 'NEVER_EXPORT_THIS|\.json|S-1-5-|\{[A-Fa-f0-9-]{36}\}' -or
        $data.files -ne 15 -or $data.invalidFiles -ne 11 -or $data.reports -ne 3 -or $data.scanErrors -ne 1 -or
        $data.emptyReports -ne 1+$single.emptyReports -or $data.missingEnglish -ne 1+$single.missingEnglish -or
        $data.unknownRuntime -ne 1+$single.unknownRuntime -or $data.inputs -ne 4+$single.inputs -or
        $data.candidates -ne 3+$single.candidates -or $data.skipped -ne 1+$single.skipped -or
        $data.registered -ne $single.registered -or $data.graphVerified -or $data.gameVerified -or
        $data.byBus.HFP.candidates -lt 2 -or $data.byBus.HDAUDIO.candidates -lt 1 -or $data.skipReasons.ModeInUse -lt 1){
        throw 'Aggregate must preserve inventory counts, discard inconsistent claims and omit free text.'
    }
    Write-Host 'PASS. One real inventory, three simulated reports and eleven invalid inputs. No recording or installation.'
}finally{
    foreach($item in $written){if(Test-Path -LiteralPath $item -PathType Leaf){Remove-Item -LiteralPath $item}}
    [IO.Directory]::Delete($work,$false)
}
