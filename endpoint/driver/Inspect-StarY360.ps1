#Requires -Version 7.0
# Read-only hardware qualification. Never starts a capture stream or changes a device.
[CmdletBinding()]
param(
    # Observe a rebuilding graph. This switch never qualifies a package for building.
    [switch]$ObserveTrial,
    [string]$ExpectedParent
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$expected = 'USB\VID_0D8C&PID_0012&REV_0100&MI_00'
$category = '{6994AD04-93EF-11D0-A3CC-00A0C9223196}'
$micPin = '{DFF21BE1-F70F-11D0-B917-00A0C9223196}'
$speakerPin = '{DFF21CE1-F70F-11D0-B917-00A0C9223196}'
function Read-LiltPnpValue([string]$Instance, [string]$Key) {
    (Get-PnpDeviceProperty -InstanceId $Instance -KeyName "DEVPKEY_Device_$Key" -ErrorAction Stop).Data
}
if ([Environment]::OSVersion.Version.Build -lt 26100 -or [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'This candidate targets Windows 11 24H2 x64 and newer.'
}
$matchesById = @(Get-PnpDevice -PresentOnly -Class MEDIA | Where-Object {
    $_.InstanceId -like 'USB\VID_0D8C&PID_0012&MI_00\*' -and
        (Read-LiltPnpValue $_.InstanceId 'HardwareIds') -contains $expected
})
if ($matchesById.Count -ne 1) { throw "Expected exactly one present $expected device. Found $($matchesById.Count)." }
$device = $matchesById[0]
$parent = $device.InstanceId
if ($ExpectedParent -and $parent -ne $ExpectedParent) { throw 'Star Y360 USB instance changed.' }
if ($device.Status -ne 'OK' -or $device.FriendlyName -ne 'Star Y360' -or
    (Read-LiltPnpValue $parent 'DriverInfPath') -ne 'wdma_usb.inf' -or
    (Read-LiltPnpValue $parent 'Service') -ne 'usbaudio') { throw 'Unexpected USB audio device or base driver.' }
$children = @(Read-LiltPnpValue $parent 'Children')
$capture = @($children | Where-Object { $_ -like 'SWD\MMDEVAPI\{0.0.1.*' })
$render = @($children | Where-Object { $_ -like 'SWD\MMDEVAPI\{0.0.0.*' })
if ($capture.Count -ne 1 -or $render.Count -ne 1) {
    throw 'Expected exactly one capture and one render endpoint on the verified USB device.'
}
$root = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio'
$audioInterface = '##?#' + $parent.Replace('\','#') + '#' + $category
$base = "HKLM:\SYSTEM\CurrentControlSet\Control\DeviceClasses\$category\$audioInterface\#GLOBAL\Device Parameters"
if (-not (Test-Path -LiteralPath $base)) { throw 'Expected USB KSCATEGORY_AUDIO GLOBAL interface missing.' }
$expectedKsPath = '\\?\' + $parent.Replace('\','#') + '#' + $category + '\global'
function Read-LiltPin([string]$Id, [string]$Side, [string]$Pin) {
    $flow = if ($Side -eq 'Capture') { '1' } else { '0' }
    $prefix = "SWD\MMDEVAPI\{0.0.$flow.00000000}."
    $guid = [guid]::Empty
    if (-not $Id.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase) -or
        $Id.Length -ne ($prefix.Length + 38) -or
        -not [guid]::TryParseExact($Id.Substring($prefix.Length),'B',[ref]$guid) -or
        $guid -eq [guid]::Empty) { throw "$Side endpoint ID is malformed." }
    if ((Read-LiltPnpValue $Id 'Parent') -ne $parent) { throw "$Side parent mismatch" }
    $path = "$root\$Side\$($guid.ToString('B'))"
    $deviceKey = Get-Item -LiteralPath $path
    try {
        if ($deviceKey.GetValue('DeviceState') -ne 1) { throw "$Side endpoint is not active." }
    } finally { $deviceKey.Dispose() }
    $props = Get-Item -LiteralPath "$path\Properties"
    try {
        $instance = [string]$props.GetValue('{233164c8-1b2c-4c7d-bc68-b671687a2567},1')
        # This device exposes "{2}." before the KS symbolic link. Do not accept
        # an arbitrary leading string or a different USB device with the same VID/PID.
        if ($instance -ne ('{2}.' + $expectedKsPath) -or
            $props.GetValue('{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},8') -ne $Pin) {
            throw "$Side interface or physical pin type mismatch"
        }
        [pscustomobject]@{
            Id=$Id.Substring('SWD\MMDEVAPI\'.Length).ToLowerInvariant()
            KsInstance=$instance; KsPath=$instance.Substring(4); Path=$path
        }
    } finally { $props.Dispose() }
}
function Get-LiltEngineFormat([string]$Path) {
    $props = Get-Item -LiteralPath "$Path\Properties"
    try { $format = $props.GetValue('{e4870e26-3cc5-4cd2-ba46-ca0a9a70ed04},0') }
    finally { $props.Dispose() }
    # Endpoint Builder publishes the default format asynchronously. The OEM
    # PCM16 property describes another format and must not be substituted.
    if ($null -eq $format) { return 'Pending' }
    if ($format -isnot [byte[]] -or $format.Length -lt 48 -or
        [BitConverter]::ToUInt16($format,8) -ne 65534 -or
        [BitConverter]::ToUInt16($format,10) -ne 1 -or [BitConverter]::ToUInt32($format,12) -ne 48000 -or
        [BitConverter]::ToUInt16($format,22) -ne 32 -or
        [guid]::new([byte[]]$format[32..47]) -ne [guid]'00000003-0000-0010-8000-00aa00389b71') {
        return 'Unexpected'
    }
    return '48000 Hz, mono, float32'
}
$source = Read-LiltPin $capture[0] 'Capture' $micPin
$sink = Read-LiltPin $render[0] 'Render' $speakerPin
$endpoint = $source.Id
$formatDeadline = [DateTime]::UtcNow.AddSeconds(6)
do {
    $mix = Get-LiltEngineFormat $source.Path
    if ($ObserveTrial -or $mix -ne 'Pending') { break }
    Start-Sleep -Milliseconds 300
} while ([DateTime]::UtcNow -lt $formatDeadline)
if (-not $ObserveTrial -and $mix -eq 'Pending') {
    throw 'Windows has not published the capture engine format yet. Repeat the read-only inspection after re-enumeration.'
}
if (-not $ObserveTrial -and $mix -eq 'Unexpected') {
    throw 'Expected the verified 48 kHz mono float engine format.'
}
function Test-ExactLiltFx([string]$Path) {
    $parent=Get-Item -LiteralPath $Path -ErrorAction SilentlyContinue
    if(!$parent -or $parent.ValueCount -ne 0 -or $parent.SubKeyCount -ne 1 -or $parent.GetSubKeyNames()[0] -ne '0'){return $false}
    $sub=Get-Item -LiteralPath "$Path\0" -ErrorAction SilentlyContinue
    if(!$sub -or $sub.ValueCount -ne 3 -or $sub.SubKeyCount -ne 0){return $false}
    $assoc='{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},0'
    $mode='{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},6'
    $list='{D3993A3F-99C2-4402-B5EC-A92A0367664B},6'
    $modes='{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3} {98951333-B9CD-48B1-A0A3-FF40682D73F7} {FC1CFC9B-B9D6-4CFA-B5E0-4BB2166878B2} {4780004E-7133-41D8-8C74-660DADD2C0EE}'
    return ($sub.GetValue($assoc) -eq '{DFF21BE1-F70F-11D0-B917-00A0C9223196}' -and
        $sub.GetValue($mode) -eq '{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}' -and
        ($sub.GetValue($list) -join ' ') -eq $modes -and $sub.GetValueKind($list) -eq 'MultiString' -and
        $sub.GetValueKind($assoc) -eq 'String' -and $sub.GetValueKind($mode) -eq 'String')
}
$previousFx=Test-Path -LiteralPath "$base\FX"
if($previousFx -and !(Test-ExactLiltFx "$base\FX")){throw 'Another custom interface FX store exists. Do not overwrite it.'}
$inbox = @(Get-ChildItem -LiteralPath "$base\MSFX" | ForEach-Object { $_.GetValue('{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},0') })
if ($inbox.Count -ne 4 -or @($inbox | Where-Object { $_ -notmatch '^\{DFF21CE[1246]-F70F-11D0-B917-00A0C9223196\}$' }).Count) {
    throw 'Inbox FX no longer match the verified render-only configuration.'
}
$fx = Get-Item -LiteralPath "$($source.Path)\FxProperties" -ErrorAction SilentlyContinue
$voiceKey = '{9e6136e0-57ab-4949-b57a-3627be142855},100'
$disableKey = '{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5'
$mfxKey = '{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},6'
$voice = $registered = $disabled = $false
$values = @()
if ($fx) {
    try {
        $voice = [string]$fx.GetValue($voiceKey) -like '*VocaEffectPack*'
        $disabled = $fx.GetValue($disableKey,0) -ne 0
        $registered = $fx.GetValue($mfxKey) -is [string] -and
            $fx.GetValue($mfxKey) -eq '{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}' -and $fx.GetValueKind($mfxKey) -eq 'String'
        $values = @(foreach ($name in ($fx.GetValueNames() | Sort-Object)) {
            $data = $fx.GetValue($name,$null,[Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
            if ($data -is [byte[]]) { $data = [Convert]::ToBase64String($data) }
            [pscustomobject]@{ Name=$name; Kind=$fx.GetValueKind($name).ToString(); Value=$data }
        })
    } finally { $fx.Dispose() }
}
if (-not $ObserveTrial -and (-not $fx -or $disabled -or
    @($values | Where-Object { $_.Name -notin @($voiceKey,$disableKey) }).Count)) {
    throw 'Capture effects are unavailable, changed or disabled. Reassess before building.'
}
[pscustomobject]@{
    HardwareId=$expected; CaptureId=$endpoint; DeviceName=$device.FriendlyName
    Endpoint=$endpoint; RenderId=$sink.Id; KsInstance=$source.KsInstance; KsPath=$source.KsPath
    Parent=$parent; Pin=$micPin; Driver='wdma_usb.inf'; Version=Read-LiltPnpValue $parent 'DriverVersion'
    MixFormat=$mix; SpeakerPin=$speakerPin; InboxRenderStores=$inbox.Count
    VoiceClarityPresent=$voice; FxAvailable=($null -ne $fx); FxValues=$values
    EffectRegistered=$registered; EffectsDisabled=$disabled
    HardwareMatch=(-not $ObserveTrial); PriorLiltInterface=$previousFx; InstallAuthorized=$false
}
