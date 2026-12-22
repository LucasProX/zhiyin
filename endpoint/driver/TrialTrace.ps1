# Private, nonpersistent ETW diagnostics for the current elevated PnP trial.
# Never enable system audio providers or read event payloads.
function Start-LiltTrialTrace([string]$Directory,[string]$TrialId,[ValidateSet('Y360','Halo','Headset')][string]$Profile='Y360') {
    $safeBase=[Environment]::GetFolderPath('ProgramFiles')
    if($TrialId -notmatch '^[a-f0-9]{32}$' -or
       $Directory -cne [IO.Path]::Combine($safeBase,"Lilt-$Profile-$TrialId") -or
       ([IO.File]::GetAttributes($Directory) -band [IO.FileAttributes]::ReparsePoint)){
        throw 'Invalid trace staging directory.'
    }
    $tool=[IO.Path]::Combine([Environment]::SystemDirectory,'logman.exe')
    $sig=Get-AuthenticodeSignature -LiteralPath $tool
    if($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notlike 'CN=Microsoft Windows, O=Microsoft Corporation,*'){
        throw 'Unexpected logman publisher.'
    }
    $trace=[pscustomobject]@{
        Tool=$tool
        Session=("Lilt-$Profile-"+[guid]::NewGuid().ToString('N'))
        File=[IO.Path]::Combine($Directory,'lilt-apo.etl')
        Provider=if($Profile -ceq 'Headset'){'{EC046554-2E71-452E-8BD1-A389164C7F9B}'}else{'{EDAFED91-4E9E-4C3E-9A6F-36777A737373}'}
    }
    if([IO.File]::Exists($trace.File)){throw 'Trace file already exists.'}
    $PSNativeCommandUseErrorActionPreference=$false
    $null=& $trace.Tool create trace $trace.Session -p $trace.Provider 0x1 4 -o $trace.File -f bincirc -max 8 -ets 2>&1
    if($LASTEXITCODE -ne 0){
        if([IO.File]::Exists($trace.File)){[IO.File]::Delete($trace.File)}
        throw 'Trial trace did not start.'
    }
    return $trace
}

function Stop-LiltTrialTrace($Trace) {
    $PSNativeCommandUseErrorActionPreference=$false
    $stopped=$false
    try {
        for($attempt=0;$attempt -lt 3;$attempt++){
            $null=& $Trace.Tool stop $Trace.Session -ets 2>&1
            if($LASTEXITCODE -eq 0){$stopped=$true;break}
            Start-Sleep -Milliseconds 150
        }
        if(!$stopped){Write-ProgressLine 'LILT_ETW_STOP_FAILED';return}
        $provider=[guid]$Trace.Provider
        $count=0
        try {
            Microsoft.PowerShell.Diagnostics\Get-WinEvent -Oldest -Path $Trace.File -ErrorAction Stop |
                ForEach-Object {
                    $eventRecord=$_
                    try {
                        if($eventRecord.ProviderId -eq $provider -and $eventRecord.Level -le 4 -and
                           ($eventRecord.Keywords -band 1) -and $null -ne $eventRecord.ProcessId){
                            $count++
                            Write-ProgressLine ("LILT_ETW seq={0} pid={1} id={2}" -f $count,[uint32]$eventRecord.ProcessId,[uint16]$eventRecord.Id)
                        }
                    } finally { $eventRecord.Dispose() }
                }
        } catch {
            if($_.FullyQualifiedErrorId -notlike 'NoMatchingEventsFound*'){throw}
        }
        if(!$count){Write-ProgressLine 'LILT_ETW_NO_EVENTS'}
    } finally {
        if([IO.File]::Exists($Trace.File)){[IO.File]::Delete($Trace.File)}
    }
}
