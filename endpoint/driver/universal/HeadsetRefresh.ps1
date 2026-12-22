# Loaded from the trial's source pins. Enumerate only, except inside the
# explicitly authorized restart function. No shared Wave or service changes.
function Get-LiltHeadsetPair([string]$Capture) {
    $ProgressPreference='SilentlyContinue'
    $guid=[Lilt.Deployment.CapturePlan]::GuidPart($Capture)
    $h=[Lilt.Deployment.RegistryTransaction]::new($false)
    try{
        $p=$h.Read([Lilt.Deployment.CapturePlan]::Capture+'\'+$guid+'\Properties')
        $d=[Lilt.Deployment.DriverInventory]::Get($Capture)
        $ks=$p.Text([Lilt.Deployment.CapturePlan]::Ks)
        if($p.Text([Lilt.Deployment.CapturePlan]::Product) -cne [Lilt.Deployment.HeadsetGuard]::Product -or
            $p.Text([Lilt.Deployment.CapturePlan]::Jack) -ne [Lilt.Deployment.CapturePlan]::HeadsetNode -or !$d -or
            $d.Validate($Capture,$ks,$true) -or $d.Parent -notmatch '\ABTHHFENUM\\BTHHFPAUDIO\\[0-9a-f]+(?:&[0-9a-f]+){3}\z'){
            throw 'Unexpected headset PnP identity.'
        }
        $media=Get-PnpDevice -PresentOnly -InstanceId $d.Parent
        if($media.InstanceId -ne $d.Parent -or $media.Class -ne 'MEDIA' -or $media.Status -ne 'OK' -or
            $media.FriendlyName -cne [Lilt.Deployment.HeadsetGuard]::Product){throw 'Unexpected HFP media instance.'}
        $prefix='SWD\MMDEVAPI\'
        $playback=@(foreach($item in Get-PnpDevice -Class AudioEndpoint -PresentOnly){
            if($item.Status -ne 'OK' -or !$item.InstanceId.StartsWith($prefix+'{0.0.0.00000000}.',[StringComparison]::OrdinalIgnoreCase)){continue}
            $container=Get-PnpDeviceProperty -InstanceId $item.InstanceId -KeyName 'DEVPKEY_Device_ContainerId'
            $parsed=[guid]::Empty
            if($container.InstanceId -ne $item.InstanceId -or ![guid]::TryParse([string]$container.Data,[ref]$parsed) -or
                $parsed -ne [guid]$d.Container){continue}
            $ep=$item.InstanceId.Substring($prefix.Length)
            if($ep -notmatch '\A\{0\.0\.0\.00000000\}\.\{[a-f0-9-]{36}\}\z'){throw 'Unexpected playback endpoint ID.'}
            $root='SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\'+$ep.Split('.')[-1]
            $meta=$h.Read($root)
            if($null -ne $meta -and $meta.Has('DeviceState',[Lilt.Deployment.Field]::Int(1))){$ep}
        })
        $playback=@($playback|Sort-Object -Unique)
        $paired=@($d.Children|Where-Object {$_.StartsWith($prefix+'{0.0.0.00000000}.',[StringComparison]::OrdinalIgnoreCase)})
        if($paired.Count -ne 1 -or $playback.Count -ne 2 -or $playback -notcontains $paired[0].Substring($prefix.Length)){
            throw 'Expected the original HFP and stereo playback endpoints.'
        }
        [pscustomobject]@{Capture=$Capture;Parent=$d.Parent;Container=$d.Container;Playback=$playback;Version=$d.Version}
    }finally{$h.Dispose()}
}
function Assert-LiltHeadsetIdle($Pair){
    $roles=[LiltTrialAudioState]::ReadRoleIds()
    foreach($ep in @($Pair.Capture)+$Pair.Playback){
        if($roles -contains $ep){throw 'The headset is a default audio endpoint.'}
    }
    foreach($out in $Pair.Playback){
        if(![LiltTrialAudioState]::IsIdle($Pair.Capture,$out)){throw 'The headset is busy.'}
    }
    if(![LiltTrialAudioState]::AllCaptureIdle($Pair.Capture)){throw 'A recording client is active.'}
}
function Assert-SameHeadset($Pair){
    $now=Get-LiltHeadsetPair $Pair.Capture
    if($now.Parent -ne $Pair.Parent -or $now.Container -ne $Pair.Container -or $now.Version -cne $Pair.Version -or
        ($now.Playback -join '|') -ne ($Pair.Playback -join '|')){throw 'Headset identity changed.'}
    Assert-LiltHeadsetIdle $now
}
function Restart-LiltHeadsetPhone($Pair){
    $tool=Join-Path ([Environment]::SystemDirectory) 'pnputil.exe'
    $sig=Get-AuthenticodeSignature -LiteralPath $tool
    if($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notlike 'CN=Microsoft Windows, O=Microsoft Corporation,*'){
        throw 'Unexpected PnPUtil publisher.'
    }
    Assert-SameHeadset $Pair
    $PSNativeCommandUseErrorActionPreference=$false
    $null=& $tool /restart-device $Pair.Parent 2>&1
    $rc=$LASTEXITCODE
    Write-ProgressLine "HEADSET_HFP_INSTANCE_REFRESH result=$rc"
    if($rc -ne 0){throw "Unable to refresh this hands-free instance ($rc)."}
    $until=[DateTime]::UtcNow.AddSeconds(22)
    do{
        Start-Sleep -Milliseconds 650
        try{Assert-SameHeadset $Pair;return}catch{$why=$_.Exception.GetBaseException().Message}
    }while([DateTime]::UtcNow -lt $until)
    throw "The exact hands-free instance did not return in time. $why"
}
