# The parent and its active input must resolve to one specific HFP Wave
# interface. A generic HWID match alone can never request a PnP operation.
function Get-HaloPair([Lilt.Deployment.HaloWave]$Wave) {
    $media=Get-PnpDevice -PresentOnly -InstanceId $Wave.MediaId
    if ($media.InstanceId -ne $Wave.MediaId -or $media.Class -ne 'MEDIA' -or $media.Status -ne 'OK' -or
        $media.FriendlyName -cne '花再 Halo Soundbar Hands-Free') { throw 'The Halo media node is unavailable.' }
    $prefix='SWD\MMDEVAPI\'
    $details=@{}
    foreach ($value in (Get-PnpDeviceProperty -InstanceId $Wave.MediaId -KeyName @(
        'DEVPKEY_Device_Children','DEVPKEY_Device_Service','DEVPKEY_Device_DriverInfPath',
        'DEVPKEY_Device_HardwareIds','DEVPKEY_Device_ContainerId'))) {
        $details[$value.KeyName]=$value.Data
    }
    $container=$details['DEVPKEY_Device_ContainerId']
    $children=@($details['DEVPKEY_Device_Children'])
    $outputs=@($children | Where-Object { $_ -like 'SWD\MMDEVAPI\{0.0.0.00000000}.{*}' })
    if ($details['DEVPKEY_Device_Service'] -ne 'BthHFAud' -or
        $details['DEVPKEY_Device_DriverInfPath'] -ne 'microsoft_bluetooth_hfp.inf' -or
        $details['DEVPKEY_Device_HardwareIds'] -notcontains 'BTHHFENUM\BthHFPAudio' -or
        !$container -or [guid]$container -eq [guid]::Empty -or $children.Count -ne 2 -or
        $children -notcontains ($prefix+$Wave.EndpointId) -or $outputs.Count -ne 1) {
        throw 'The Halo driver, instance, capture or container changed.'
    }
    $eps=@(Get-PnpDevice -Class AudioEndpoint -PresentOnly | Where-Object {
        $_.Status -eq 'OK' -and $_.InstanceId -like 'SWD\MMDEVAPI\{0.0.0.00000000}.{*}' -and $_.FriendlyName -like '*花再 Halo Soundbar*'
    })
    $render=@($eps | ForEach-Object {
            $one=Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName 'DEVPKEY_Device_ContainerId'
            if ($one.Data -ne $container -or $one.InstanceId -ne $_.InstanceId) { return }
            $key=$_.InstanceId.Substring($prefix.Length)
            if ($key -notmatch '^\{0\.0\.0\.00000000\}\.\{[a-f0-9-]{36}\}$') { throw 'Invalid output identity.' }
            $path='SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\'+$key.Split('.')[-1]
            $reg=[Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($path,$false)
            try { if ($reg -and $reg.GetValue('DeviceState') -eq 1) { $key } } finally { if ($reg) { $reg.Dispose() } }
        } | Sort-Object -Unique)
    if (!$render.Count -or $render -notcontains $outputs[0].Substring($prefix.Length)) {
        throw 'The active HFP output could not be verified.'
    }
    $defaults=[LiltTrialAudioState]::ReadRoleIds()
    foreach ($ep in @($Wave.EndpointId)+$render) {
        if ($defaults -contains $ep) { throw 'A default endpoint must never be refreshed by this trial.' }
    }
    [pscustomobject]@{Capture=$Wave.EndpointId; Render=$render; Container=$container; Media=$media.InstanceId}
}
function Assert-HaloPairIdle($Pair) {
    foreach ($out in $Pair.Render) {
        if (![LiltTrialAudioState]::IsIdle($Pair.Capture,$out)) { throw 'An application is using Halo audio.' }
    }
}
function Read-HaloPlaybackFx($Pair) {
    $values=@(foreach ($out in $Pair.Render) {
        $path='SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\'+$out.Split('.')[-1]+'\FxProperties'
        $key=[Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($path,$false)
        if (!$key) { throw 'Playback effect store unavailable.' }
        try {
            foreach ($name in ($key.GetValueNames() | Sort-Object)) {
                [ordered]@{Id=$out; Name=$name; Kind=[int]$key.GetValueKind($name); Data=$key.GetValue($name,$null,'DoNotExpandEnvironmentNames')}
            }
        } finally { $key.Dispose() }
    })
    return ConvertTo-Json -InputObject $values -Compress -Depth 4
}
function Assert-SameHaloPair($Original,$Current) {
    if ($Current.Media -ne $Original.Media -or $Current.Container -ne $Original.Container -or
        $Current.Capture -ne $Original.Capture -or ($Current.Render -join '|') -ne ($Original.Render -join '|')) {
        throw 'The Halo endpoint identities changed. No further instance will be targeted.'
    }
}
function Invoke-HaloWaveChange([Lilt.Deployment.HaloWave]$Wave,[bool]$Restore) {
    $hive=[Lilt.Deployment.RegistryTransaction]::OpenWaveJournal($Wave)
    try {
        if ($Restore) { $Wave.Restore($hive) } else { $Wave.Install($hive) }
        $hive.Commit()
    } finally { $hive.Dispose() }
}
function Restart-HaloWave([Lilt.Deployment.HaloWave]$Wave,$Pair) {
    $tool=Join-Path ([Environment]::SystemDirectory) 'pnputil.exe'
    $sig=Get-AuthenticodeSignature -LiteralPath $tool
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notlike 'CN=Microsoft Windows, O=Microsoft Corporation,*') {
        throw 'PnPUtil signature mismatch.'
    }
    $ready=$false
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        try {
            $now=Get-HaloPair $Wave
            Assert-SameHaloPair $Pair $now
            Assert-HaloPairIdle $now
            $ready=$true
        } catch {
            if ($timer.Elapsed.TotalSeconds -gt 12) { throw }
            Start-Sleep -Milliseconds 450
        }
    } until ($ready)
    $PSNativeCommandUseErrorActionPreference=$false
    $null=& $tool /restart-device $Wave.MediaId 2>&1
    $code=$LASTEXITCODE
    Write-ProgressLine "HALO_INSTANCE_REFRESH result=$code"
    if ($code -ne 0) { throw "Windows did not refresh this specific Halo instance ($code)." }
    $watch=[Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 450
        try {
            $current=Get-HaloPair $Wave
            Assert-SameHaloPair $Pair $current
            Assert-HaloPairIdle $current
            return
        } catch { $why=$_.Exception.Message }
    } while ($watch.Elapsed.TotalSeconds -lt 17)
    throw "Halo reactivation timed out: $why"
}
