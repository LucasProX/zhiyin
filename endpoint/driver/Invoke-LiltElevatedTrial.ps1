#Requires -Version 7.0
#Requires -RunAsAdministrator
# One bounded UAC transaction. Do NOT invoke on its own. No test mode, no
# reboot, no forced removal, no new service and no change to audio protection.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{32}$')][string]$Run,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{40}$')][string]$Thumb,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}$')][string]$DllHash,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}$')][string]$ExtCatHash,
    [Parameter(Mandatory)][ValidatePattern('^[a-f0-9]{64}$')][string]$ApoCatHash
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
$env:PSModulePath="$PSHOME\Modules;$env:windir\System32\WindowsPowerShell\v1.0\Modules"
$base=[Environment]::GetFolderPath('ProgramFiles')
$root=[IO.Path]::GetFullPath((Join-Path $base "Lilt-Y360-$Run"))
if([IO.Path]::GetDirectoryName($root) -ne $base -or [IO.Directory]::Exists($root)){throw 'Unexpected staging path.'}
$work=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot "..\..\.local\endpoint-qa\test-$Run"))
$machine=[Environment]::GetFolderPath('Windows')
$pnputil=Join-Path $machine 'System32\pnputil.exe'
$sign=Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\bin\10.0.26100.0\x64\signtool.exe'
$files=[ordered]@{
    'extension\LiltY360Ext.inf'='4E4A043B91FC5289FB02A389F9F3BAC93BAB188157B60065C43B505FCD7F64FD'
    'extension\LiltY360Ext.cat'=$ExtCatHash
    'component\LiltCapture.inf'='FD5BB4D3825EFF05A7D7275EB3796EBDD90731E4BDD1B438B2827715DC5EFAC3'
    'component\LiltCapture.cat'=$ApoCatHash
    'component\lilt_capture_mfx_2.dll'=$DllHash
}
$log=Join-Path $root 'status.log'
$created=New-Object 'System.Collections.Generic.List[string]'
$added=New-Object 'System.Collections.Generic.List[string]'
$ok=$false
$stageAttempted=$false
$restartPending=$false
$interfaceChecked=$false
$exitCode=1
$cert=$null
$trialTrace=$null
function Write-ProgressLine([string]$Message) {
    [IO.File]::AppendAllText($log,($Message+[Environment]::NewLine),[Text.Encoding]::UTF8)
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
function Get-ExactLiltInf([string]$Part) {
    $expected=if($Part -eq 'extension'){$files['extension\LiltY360Ext.inf']}else{$files['component\LiltCapture.inf']}
    $length=(Get-Item -LiteralPath (Join-Path $root $(if($Part -eq 'extension'){'extension\LiltY360Ext.inf'}else{'component\LiltCapture.inf'}))).Length
    foreach($inf in (Get-ChildItem -LiteralPath "$machine\INF" -Filter 'oem*.inf' -File)) {
        if($inf.Name -match '^oem[0-9]+\.inf$' -and $inf.Length -eq $length -and (Get-FileHash -LiteralPath $inf.FullName).Hash -eq $expected) {
            $inf.Name
        }
    }
}
function Remove-TemporaryTrust {
    foreach($which in @('TrustedPublisher','Root')) {
        if(!$added.Contains($which)){continue}
        $store=[Security.Cryptography.X509Certificates.X509Store]::new($which,'LocalMachine')
        try {
            $store.Open('ReadWrite,OpenExistingOnly')
            foreach($found in $store.Certificates.Find('FindByThumbprint',$Thumb,$false)){
                if([Convert]::ToBase64String($found.RawData) -ceq [Convert]::ToBase64String($cert.RawData)){$store.Remove($found)}
            }
            if($store.Certificates.Find('FindByThumbprint',$Thumb,$false).Count){throw "Could not remove temporary $which certificate."}
            $null=$added.Remove($which)
            Write-ProgressLine "Removed temporary $which trust"
        } catch {Write-ProgressLine "Trust cleanup error: $($_.Exception.Message)"}
        finally {$store.Dispose()}
    }
}
function Invoke-LiltDriverOperation([string[]]$Options) {
    $output=& $pnputil @Options 2>&1
    $status=$LASTEXITCODE
    Write-ProgressLine ("PnPUtil $($Options[0]) status=$status "+($output -join ' '))
    return $status
}
$null=New-Item -ItemType Directory -Path $root
try {
    Write-ProgressLine 'UAC transaction started'
    foreach($tool in @($pnputil,$sign)){
        $sig=Get-AuthenticodeSignature -LiteralPath $tool
        if($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation,'){throw "Microsoft tool verification failed for $tool"}
    }
    foreach($part in @('extension','component')){
        $null=New-Item -ItemType Directory -Path (Join-Path $root $part)
    }
    foreach($path in $files.Keys){
        $src=Join-Path $work "signed\$path"
        $dest=Join-Path $root $path
        [IO.File]::Copy($src,$dest,$false)
        $created.Add($dest)
        if((Get-FileHash -LiteralPath $dest).Hash -ne $files[$path]){throw "Staged hash mismatch for $path"}
    }
    $cert=[Security.Cryptography.X509Certificates.X509Certificate2]::new([IO.File]::ReadAllBytes((Join-Path $work "Lilt-$Thumb.cer")))
    $ekus=@($cert.Extensions | Where-Object {$_.Oid.Value -eq '2.5.29.37'} | ForEach-Object {$_.EnhancedKeyUsages} | ForEach-Object {$_.Value})
    $bc=@($cert.Extensions | Where-Object {$_.Oid.Value -eq '2.5.29.19'})
    $ku=@($cert.Extensions | Where-Object {$_.Oid.Value -eq '2.5.29.15'})
    if($cert.HasPrivateKey -or $cert.Thumbprint -ne $Thumb -or $cert.Subject -notmatch '^CN=Lilt Star Y360 Local Test [a-f0-9]{32}$' -or
       $cert.Issuer -ne $cert.Subject -or $cert.NotAfter -gt (Get-Date).AddHours(48) -or $cert.NotAfter -lt (Get-Date) -or
       $ekus.Count -ne 1 -or $ekus[0] -ne '1.3.6.1.5.5.7.3.3' -or $bc.Count -ne 1 -or $bc[0].CertificateAuthority -or
       $ku.Count -ne 1 -or $ku[0].KeyUsages.ToString() -ne 'DigitalSignature'){throw 'Only the one-time code-signing public certificate is allowed.'}
    foreach($part in @('extension','component')){
        if(@(Get-ExactLiltInf $part).Count -ne 0){throw 'An identical package was present before this session.'}
    }
    $current=@(Get-PnpDevice -PresentOnly -Class MEDIA | Where-Object { $_.InstanceId -like 'USB\VID_0D8C&PID_0012&MI_00\*' })
    if($current.Count -ne 1 -or $current[0].Status -ne 'OK' -or $current[0].FriendlyName -ne 'Star Y360'){throw 'Device changed before installation.'}
    $ids=(Get-PnpDeviceProperty -InstanceId $current[0].InstanceId -KeyName 'DEVPKEY_Device_HardwareIds').Data
    if($ids -notcontains 'USB\VID_0D8C&PID_0012&REV_0100&MI_00'){throw 'Incorrect USB hardware revision.'}
    $class='{6994AD04-93EF-11D0-A3CC-00A0C9223196}'
    $interface='##?#'+$current[0].InstanceId.Replace('\','#')+'#'+$class
    $key="HKLM:\SYSTEM\CurrentControlSet\Control\DeviceClasses\$class\$interface\#GLOBAL\Device Parameters"
    if(!(Test-Path -LiteralPath $key) -or ((Test-Path -LiteralPath "$key\FX") -and !(Test-ExactLiltFx "$key\FX"))){throw 'Existing unrelated audio effects or missing audio interface.'}
    $interfaceChecked=$true
    foreach($which in @('Root','TrustedPublisher')){
        $store=[Security.Cryptography.X509Certificates.X509Store]::new($which,'LocalMachine')
        try {
            $store.Open('ReadWrite,OpenExistingOnly')
            if($store.Certificates.Find('FindByThumbprint',$Thumb,$false).Count){throw 'Refusing to use existing trust.'}
            $added.Add($which)
            $store.Add($cert)
        } finally {$store.Dispose()}
    }
    Write-ProgressLine 'Temporary public certificate imported'
    foreach($part in @('component','extension')){
        $name=if($part -eq 'component'){'LiltCapture'}else{'LiltY360Ext'}
        $cat=Join-Path $root "$part\$name.cat"
        $signed=Get-AuthenticodeSignature -LiteralPath $cat
        if($signed.Status -ne 'Valid' -or $signed.SignerCertificate.Thumbprint -ne $Thumb){throw "CAT signature check failed for $part ($($signed.Status))"}
        foreach($file in $files.Keys){
            if(!$file.StartsWith("$part\") -or $file.EndsWith('.cat')){continue}
            $out=& $sign verify /q /pa /c $cat (Join-Path $root $file) 2>&1
            if($LASTEXITCODE -ne 0){throw "Catalog verification failed for $file $out"}
        }
    }
    Write-ProgressLine 'Both catalogs and all members verified'
    try {
        # Load only the reviewed bytes, without reopening an unprivileged path.
        $traceSource=[IO.File]::ReadAllText((Join-Path $PSScriptRoot 'TrialTrace.ps1')).Replace("`r`n","`n")
        $traceHash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($traceSource)))
        if($traceHash -cne '77F45D3C285A5DF91DA8818855B62072E9F29C59DBDFE7F2446C48F32E6BF05C'){throw 'Unexpected ETW helper.'}
        . ([scriptblock]::Create($traceSource))
        $trialTrace=Start-LiltTrialTrace -Directory $root -TrialId $Run
        Write-ProgressLine 'LILT_ETW_STARTED'
    } catch {Write-ProgressLine 'LILT_ETW_UNAVAILABLE'}
    $stageAttempted=$true
    $code=Invoke-LiltDriverOperation @('/add-driver',"$root\component\LiltCapture.inf")
    if($code -ne 0 -or @(Get-ExactLiltInf 'component').Count -ne 1){throw 'Audio component staging failed.'}
    $code=Invoke-LiltDriverOperation @('/add-driver',"$root\extension\LiltY360Ext.inf",'/install')
    if($code -eq 3010){$restartPending=$true;Write-ProgressLine 'Windows requested a restart. Check for an active child before deciding.'}
    if($code -notin @(0,3010) -or @(Get-ExactLiltInf 'extension').Count -ne 1){throw 'Extension install failed.'}
    # Let PnP finish installing the component on the newly created child.
    $deadline=[DateTime]::UtcNow.AddSeconds(12)
    do {
        $child=@(Get-PnpDevice -PresentOnly | Where-Object { $_.FriendlyName -like 'Lilt Star Y360*' -and $_.Status -eq 'OK' } | Where-Object {
            (Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName DEVPKEY_Device_HardwareIds -ErrorAction SilentlyContinue).Data -contains 'SWC\VEN_LILT&CID_Y360_CAPTURE_MFX'
        })
        if($child.Count -eq 1){break}
        Start-Sleep -Milliseconds 500
    } while([DateTime]::UtcNow -lt $deadline)
    if($child.Count -ne 1){throw 'The Lilt PnP child did not start.'}
    Remove-TemporaryTrust
    if($added.Count){throw 'Unable to remove temporary trust before verification.'}
    Write-ProgressLine 'READY_FOR_STANDARD_USER_CHECK'
    $deadline=[DateTime]::UtcNow.AddSeconds(85)
    do {
        if([IO.File]::Exists("$work\failed")){throw 'Live verification failed; starting rollback.'}
        if([IO.File]::Exists("$work\passed")){
            $ok=$true
            $exitCode=0
            Write-ProgressLine 'Live verification passed without temporary trust'
            break
        }
        Start-Sleep -Milliseconds 200
    } while([DateTime]::UtcNow -lt $deadline)
    if(!$ok){throw 'Live verification timed out.'}
} catch {
    Write-ProgressLine ("FAILED at line $($_.InvocationInfo.ScriptLineNumber) "+$_.Exception.Message)
} finally {
    Remove-TemporaryTrust
    if(!$ok -and $stageAttempted) {
        foreach($part in @('extension','component')){
            try {
                foreach($published in @(Get-ExactLiltInf $part)){
                    Write-ProgressLine "Rollback of this session's $published"
                    $code=Invoke-LiltDriverOperation @('/delete-driver',$published,'/uninstall')
                    if($code -ne 0){Write-ProgressLine "Rollback needs attention: $published ($code)"}
                }
                if(@(Get-ExactLiltInf $part).Count){Write-ProgressLine "ROLLBACK_INCOMPLETE $part";$exitCode=3}
                else {Write-ProgressLine "No test $part INF remains"}
            } catch {Write-ProgressLine "ROLLBACK_INCOMPLETE $($_.Exception.Message)";$exitCode=3}
        }
    }
    # Generic USB drivers can leave extension AddReg values behind when
    # device teardown is vetoed. Only undo this exact, otherwise empty
    # microphone subkey, and only after this trial's two packages are gone.
    if(!$ok -and $stageAttempted -and $interfaceChecked -and $exitCode -ne 3){
        try {
            if((Test-Path -LiteralPath "$key\FX") -and (Test-ExactLiltFx "$key\FX")){
                $parentKey=[Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($key.Substring(6),$true)
                if(!$parentKey){throw 'Cannot open the verified USB device parameters.'}
                try {
                    $effect=$parentKey.OpenSubKey('FX',$true)
                    try {
                        if(!(Test-ExactLiltFx "$key\FX")){throw 'Effect properties changed during cleanup.'}
                        $effect.DeleteSubKey('0',$false)
                        $empty=$effect.ValueCount -eq 0 -and $effect.SubKeyCount -eq 0
                    } finally {$effect.Dispose()}
                    if($empty){$parentKey.DeleteSubKey('FX',$false)}
                    Write-ProgressLine 'Removed only the three exact Lilt microphone association values left by PnP'
                } finally {$parentKey.Dispose()}
            }
        } catch {Write-ProgressLine "FX_CLEANUP_INCOMPLETE $($_.Exception.Message)";$exitCode=3}
    }
    Remove-TemporaryTrust
    if($added.Count){$exitCode=4; Write-ProgressLine 'TRUST_CLEANUP_INCOMPLETE'}
    if($cert){$cert.Dispose()}
    if($null -ne $trialTrace){
        try {Stop-LiltTrialTrace $trialTrace}
        catch {Write-ProgressLine 'LILT_ETW_READ_OR_CLEANUP_FAILED'}
    }
    Write-ProgressLine "TRANSACTION_END $exitCode"
    $until=[DateTime]::UtcNow.AddSeconds(12)
    while(![IO.File]::Exists("$work\log-read") -and [DateTime]::UtcNow -lt $until){Start-Sleep -Milliseconds 200}
    # Only files created by this instance in its own Program Files directory.
    if([IO.Path]::GetDirectoryName($root) -eq $base -and [IO.Path]::GetFileName($root) -ceq "Lilt-Y360-$Run"){
        foreach($file in $created){[IO.File]::Delete($file)}
        foreach($part in @('extension','component')){
            $path=Join-Path $root $part
            if([IO.Directory]::Exists($path)){[IO.Directory]::Delete($path,$false)}
        }
        if([IO.File]::Exists("$work\log-read") -and $exitCode -lt 3){
            [IO.File]::Delete($log)
            [IO.Directory]::Delete($root,$false)
        }
    }
}
exit $exitCode
