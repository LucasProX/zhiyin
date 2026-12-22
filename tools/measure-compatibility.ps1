#Requires -Version 7.0
# Read only explicitly supplied JSON files or one flat report directory.
# Never forward raw JSON, file names or free text into the aggregate.
[CmdletBinding()]
param([Parameter(Mandatory,Position=0)][string[]]$Path,[switch]$Json)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
$headers=@('schema','platform','windowsBuild','webViewRegistered','desktopEnglishRegistered',
    'inventoryOnly','captureStarted','graphVerified','gameVerified','settingsChanged','installAttempted',
    'error','registered','candidates','inputs')
$columns=@('bus','driverFamily','category','strategy','reason','canAttempt','graphVerified')
$buses=@('USB','HDAUDIO','INTELAUDIO','HFP','BTHLEDEVICE','ROOT','Other')
$families=@('usbaudio','usbaudio2','hdaudbus','hdaudio','bthhfaud','other')
$skips=@('IncompletePilotModes','PilotIdentityMismatch','PilotRawUnavailable','DriverIdentityChanged',
    'ContainerMismatch','DriverIdentityUnavailable','UnverifiedHfpPair','UnownedWave','NativeWaveConflict',
    'ReceiptOrSettingsChanged','MissingEndpointOrFxStore','Inactive','UnsupportedBusOrJack','OwnerSidUnsupported',
    'DifferentOwnerOrDeviceOrSchema','EndpointEffectsChanged','DifferentImage','EnhancementsDisabled',
    'HandsFreeProxyMismatch','DifferentAssociation','AlternateEffectSet','ExistingEffectPackOrComponent',
    'ExistingOrUnknownEffects','UnownedRegistration','SharedRegistrationChanged','IncompleteBinding',
    'UnknownBinding','OtherOwnerOrUnknownBinding','LegacyAudioEffects','CompositeModeInUse','ModeInUse',
    'ConflictingAdjacentEffects','MalformedAdjacentEffect','MalformedAdjacentModes','InventoryUnavailable')
$strategies=@('Dedicated','NativeWaveMfx','RegisteredMfx','NativeHfp','CaptureEndpointOnly','NoEffectStore','Legacy',
    'CompositeMfx','OccupiedMfx','PreserveAdjacentEffects','VacantMfx','Unsupported','Unknown')
function Read-LiltFields([System.Text.Json.JsonElement]$Element,[string[]]$Names) {
    $fields=[Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
    foreach($pair in $Element.EnumerateObject()){
        if($pair.Name -cnotin $Names -or $fields.ContainsKey($pair.Name)){throw 'Unknown or duplicate property'}
        $value=switch($pair.Value.ValueKind.ToString()){
            'String' { $pair.Value.GetString() }
            'True' { $true }
            'False' { $false }
            'Number' { $pair.Value.GetInt32() }
            'Null' { $null }
            'Array' { if($pair.Name -cne 'inputs'){throw 'Unexpected list'}; $pair.Value }
            default {throw 'Invalid property'}
        }
        $fields.Add($pair.Name,$value)
    }
    if($fields.Count -ne $Names.Count){throw 'Incomplete record'}
    return $fields
}
function Read-LiltReport([IO.FileInfo]$File) {
    if($File.Length -gt 524288 -or $File.Length -lt 2 -or ($File.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Unexpected file'}
    $content=[IO.File]::ReadAllText($File.FullName,[Text.UTF8Encoding]::new($false,$true))
    $options=[System.Text.Json.JsonDocumentOptions]::new()
    $options.MaxDepth=5
    $doc=[System.Text.Json.JsonDocument]::Parse($content,$options)
    try {
        $r=Read-LiltFields $doc.RootElement $headers
        if($r.schema -isnot [string] -or $r.platform -isnot [string] -or
            $r.schema -cne 'lilt-compatibility/1' -or $r.platform -cne 'windows-x64' -or
            $r.windowsBuild -isnot [int] -or $r.windowsBuild -lt 0 -or $r.registered -isnot [int] -or
            $r.candidates -isnot [int] -or $r.error -isnot [string] -or $r.error -cnotin @('','InventoryUnavailable') -or
            $r.inputs -isnot [System.Text.Json.JsonElement] -or $r.inputs.GetArrayLength() -gt 256){throw 'Invalid header'}
        foreach($k in 'inventoryOnly','captureStarted','graphVerified','gameVerified','settingsChanged','installAttempted'){
            if($r[$k] -isnot [bool] -or $r[$k] -ne ($k -ceq 'inventoryOnly')){throw 'Inconsistent preflight scope'}
        }
        foreach($k in 'webViewRegistered','desktopEnglishRegistered'){
            if($null -ne $r[$k] -and $r[$k] -isnot [bool]){throw 'Invalid runtime status'}
        }
        $linked=0;$possible=0
        $entries=foreach($item in $r.inputs.EnumerateArray()){
            $row=Read-LiltFields $item $columns
            foreach($k in 'bus','driverFamily','strategy','category','reason'){
                if($row[$k] -isnot [string]){throw 'Unexpected classification type'}
            }
            if($row.bus -cnotin $buses -or $row.driverFamily -cnotin $families -or $row.strategy -cnotin $strategies -or
                $row.graphVerified -isnot [bool] -or $row.graphVerified -or $row.canAttempt -isnot [bool] -or
                $row.canAttempt -ne ($row.category -ceq 'Candidate')){throw 'Invalid input'}
            switch -CaseSensitive ($row.category){
                'Pilot' {
                    if($row.reason -cne 'ProtectedStarPilot' -or $row.strategy -cne 'Dedicated' -or $row.bus -cne 'USB'){throw 'Invalid pilot'}
                    $linked++
                }
                'Bound' {
                    if($row.reason -cne 'AudioGraphNotVerified' -or $row.strategy -cnotin @('NativeWaveMfx','RegisteredMfx') -or
                        $row.bus -cnotin @('HFP','USB','HDAUDIO','INTELAUDIO') -or
                        ($row.strategy -ceq 'NativeWaveMfx' -and $row.bus -cne 'HFP')){throw 'Invalid binding'}
                    $linked++
                }
                'Candidate' {
                    $bt=$row.bus -ceq 'HFP'
                    if($bt -and !(($row.reason -ceq 'PassiveHandsFreeWithMicrosoftProxy' -and $row.strategy -ceq 'NativeHfp') -or
                        ($row.reason -ceq 'HeadsetCaptureOnly' -and $row.strategy -ceq 'CaptureEndpointOnly'))){throw 'Invalid HFP candidate'}
                    if(!$bt -and ($row.reason -cne 'NeedsVerifiedDllAndLiveTest' -or $row.bus -cnotin @('USB','HDAUDIO','INTELAUDIO') -or
                        $row.strategy -cnotin @('VacantMfx','PreserveAdjacentEffects'))){throw 'Invalid wired candidate'}
                    $possible++
                }
                'Skipped' {if($row.reason -cnotin $skips){throw 'Unknown reason'}}
                default {throw 'Unknown category'}
            }
            [pscustomobject]@{bus=$row.bus;category=$row.category;reason=$row.reason}
        }
        if($linked -ne $r.registered -or $possible -ne $r.candidates -or ($r.error -and $r.inputs.GetArrayLength() -gt 0)){throw 'Invalid totals'}
        return [pscustomobject]@{rows=@($entries | Where-Object { $null -ne $_ }); failed=[bool]$r.error
            noWebView=($false -eq $r.webViewRegistered -and $null -ne $r.webViewRegistered)
            noEnglish=($false -eq $r.desktopEnglishRegistered -and $null -ne $r.desktopEnglishRegistered)
            unknownRuntime=($null -eq $r.webViewRegistered -or $null -eq $r.desktopEnglishRegistered)}
    }finally{$doc.Dispose()}
}
$files=[Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
foreach($source in $Path){
    $entry=Get-Item -LiteralPath $source -Force
    if($entry -is [IO.DirectoryInfo]){
        foreach($f in Get-ChildItem -LiteralPath $entry.FullName -Filter '*.json' -File){$null=$files.Add($f.FullName)}
    }elseif($entry -is [IO.FileInfo] -and $entry.Extension -eq '.json'){$null=$files.Add($entry.FullName)}
    else{throw '请选择检查器保存的 JSON 文件或报告目录。'}
}
if(!$files.Count){throw '没有找到 JSON 报告。'}
$summary=[ordered]@{schema='lilt-inventory-summary/1';files=$files.Count;reports=0;invalidFiles=0;scanErrors=0;emptyReports=0
    missingWebView=0;missingEnglish=0;unknownRuntime=0;inputs=0;registered=0;candidates=0;skipped=0
    graphVerified=$false;gameVerified=$false;byBus=@{};skipReasons=@{}}
foreach($file in $files){
    try{$r=Read-LiltReport ([IO.FileInfo]::new($file))}catch{$summary.invalidFiles++;continue}
    if($r.failed){$summary.scanErrors++;continue}
    $summary.reports++
    if(!$r.rows.Count){$summary.emptyReports++}
    if($r.noWebView){$summary.missingWebView++}
    if($r.noEnglish){$summary.missingEnglish++}
    if($r.unknownRuntime){$summary.unknownRuntime++}
    foreach($row in $r.rows){
        $summary.inputs++
        if(!$summary.byBus.ContainsKey($row.bus)){$summary.byBus[$row.bus]=[ordered]@{registered=0;candidates=0;skipped=0}}
        $key=switch($row.category){
            'Skipped' {
                if(!$summary.skipReasons.ContainsKey($row.reason)){$summary.skipReasons[$row.reason]=0}
                $summary.skipReasons[$row.reason]++
                'skipped'
            }
            'Candidate' {'candidates'}
            default {'registered'}
        }
        $summary.byBus[$row.bus][$key]++
        $summary[$key]++
    }
}
if($Json){$summary | ConvertTo-Json -Depth 5;return}
"有效报告 $($summary.reports) 份，其中无输入 $($summary.emptyReports) 份。扫描失败 $($summary.scanErrors) 份，格式异常 $($summary.invalidFiles) 份。"
"共 $($summary.inputs) 个输入。已登记 $($summary.registered) 个，可尝试适配 $($summary.candidates) 个，跳过 $($summary.skipped) 个。"
"未找到 WebView2 的报告有 $($summary.missingWebView) 份，未找到英语语音的有 $($summary.missingEnglish) 份，运行环境信息不全的有 $($summary.unknownRuntime) 份。"
foreach($bus in ($summary.byBus.Keys|Sort-Object)){
    $b=$summary.byBus[$bus]
    "$bus  已登记 $($b.registered)  候选 $($b.candidates)  跳过 $($b.skipped)"
}
foreach($reason in ($summary.skipReasons.Keys|Sort-Object)){"跳过 $($summary.skipReasons[$reason]) 个  $reason"}
'只统计报告和输入，匿名报告无法区分重复电脑。未测录音通道和游戏，不据此计算兼容率。'
