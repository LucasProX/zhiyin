#Requires -Version 7.0
#Requires -RunAsAdministrator
# Bounded helper for Test-HaloOnDevice.ps1 only. No user programs, audio
# streams, services, policy changes or default switches. The opt-in refresh
# targets only the verified, idle Halo HFP parent instance.
[CmdletBinding(PositionalBinding=$false)]
param(
    [Parameter(Mandatory)][ValidatePattern('\A[0-9a-f]{32}\z')][string]$Run,
    [Parameter(Mandatory)][ValidatePattern('\A[0-9a-f]{40}\z')][string]$Thumb,
    [Parameter(Mandatory)][ValidatePattern('\A[0-9a-f]{64}\z')][string]$DllHash,
    [Parameter(Mandatory)][ValidatePattern('\A[0-9a-f-]{36}\z')][string]$EndpointGuid,
    [switch]$RefreshHalo,
    [ValidatePattern('\A[0-9a-f]{32}\z')][string]$RetryFrom
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
$env:PSModulePath="$PSHOME\Modules;$([Environment]::SystemDirectory)\WindowsPowerShell\v1.0\Modules"
$base=[Environment]::GetFolderPath('ProgramFiles')
$root=Join-Path $base "Lilt-Halo-$Run"
$work=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot "..\..\..\.local\hfp-trials\$Run"))
$id='{0.0.1.00000000}.'+[guid]::ParseExact($EndpointGuid,'D').ToString('B')
$library=Join-Path $base 'Lilt\Audio\LiltCaptureUniversal.dll'
$setup=Join-Path $root 'Set-LiltCapture.ps1'
$log=Join-Path $root 'status.log'
$reviewed=[ordered]@{
    'HaloDevice.ps1'='5DE81D3F8D8A4148311EF0B1E407FD966CFF8558393DBEB57B945A711894BFFF'
    'HaloWave.cs'='F13DD02B121C58D184977DBF3F20CC7A4B8E94369BE7DD2ACF93CAA5FCF37725'
    'CapturePlan.cs'='472E98ABEE009B11567152F74595E24FDC793DE651207DE795F0514C74F73462'
    'RegistryTransaction.cs'='315CA938EEB997A6BD5981A787941BAB5DE06DB6A7B6826071148E78E1E4C02C'
    'TrialJournal.cs'='77AD362625B399B6389000FAD534A96F60B278E8C09D6BF1ACF90CD3F524FE9A'
    'Set-LiltCapture.ps1'='A34C3EDD74A4D11D5AB706F8654CF64DB7230EBE844140264E48E875AD1AFE13'
    '..\TrialAudioState.cs'='7278E8EE12778B176854B41974317BBB757B228ABA1A0AE5F24C819F16521846'
    '..\TrialTrace.ps1'='77F45D3C285A5DF91DA8818855B62072E9F29C59DBDFE7F2446C48F32E6BF05C'
}
function Write-ProgressLine([string]$Message) {
    [IO.File]::AppendAllText($log,$Message+[Environment]::NewLine,[Text.Encoding]::UTF8)
}
function Assert-PlainItem([string]$Path) {
    $info=Get-Item -LiteralPath $Path -Force
    if ($info.LinkType -or ($info.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Blocked an unexpected link.' }
}
function Assert-TrialDefaults {
    if (([LiltTrialAudioState]::ReadRoleIds() -join '|') -ne $defaults) { throw 'A default audio role changed.' }
}
function Read-HaloFx([bool]$AllowMicPin=$false) {
    $key=[Microsoft.Win32.Registry]::LocalMachine.OpenSubKey($fxPath,$false)
    if (!$key) { throw 'Missing Halo effects store.' }
    try {
        $state=@(foreach ($name in ($key.GetValueNames() | Sort-Object)) {
            if ($name -in @([Lilt.Deployment.CapturePlan]::Effect,[Lilt.Deployment.CapturePlan]::Modes)) { continue }
            $data=$key.GetValue($name,$null,'DoNotExpandEnvironmentNames')
            if ($AllowMicPin -and $name -eq [Lilt.Deployment.CapturePlan]::Category -and $data -eq [Lilt.Deployment.CapturePlan]::HfpNode) {
                $data=[Lilt.Deployment.CapturePlan]::AnyNode
            }
            [ordered]@{Name=$name; Type=[int]$key.GetValueKind($name); Data=$data}
        })
        return ConvertTo-Json -InputObject $state -Depth 4 -Compress
    } finally { $key.Dispose() }
}
function Assert-Binding([string]$Status) {
    $r=& $setup -EndpointId $id -ExpectedSha256 $DllHash
    if ($r.Name -cne '花再 Halo Soundbar Hands-Free' -or !$r.HandsFree -or $r.Status -ne $Status) {
        throw "Halo check expected $Status, got $($r.Status) $($r.Reason)."
    }
    if ((Read-HaloFx ($waveInstalled -and $Status -eq 'Bound')) -cne $originalFx) { throw 'Original effects changed.' }
}
function Remove-HaloTrust {
    if (!$script:trustAdded) { return }
    $store=[Security.Cryptography.X509Certificates.X509Store]::new('Root','LocalMachine')
    try {
        $store.Open('ReadWrite,OpenExistingOnly')
        foreach ($entry in $store.Certificates.Find('FindByThumbprint',$Thumb,$false)) {
            if ([Convert]::ToBase64String($entry.RawData) -ceq [Convert]::ToBase64String($cert.RawData)) { $store.Remove($entry) }
        }
        if ($store.Certificates.Find('FindByThumbprint',$Thumb,$false).Count) { throw 'Root trust removal failed.' }
        $script:trustAdded=$false
        Write-ProgressLine 'TEMPORARY_ROOT_REMOVED'
    } finally { $store.Dispose() }
}
function Remove-EmptyHaloRoots {
    $tree=[Lilt.Deployment.RegistryTransaction]::OpenHaloJournal($id)
    try {
        foreach ($path in $emptyRoots) {
            $node=$tree.Read($path)
            if (!$node) { continue }
            if ($node.Count -or $node.Children.Count) { throw 'Nonempty binding root left unchanged.' }
            $tree.Remove($path,[Lilt.Deployment.Node]::new(),$true)
        }
        $tree.Commit()
    } finally { $tree.Dispose() }
}
function Protect-NewTrialItem([string]$Path) {
    # New files/directories only. Preserve the inherited Program Files ACL.
    Assert-PlainItem $Path
    $acl=Get-Acl -LiteralPath $Path
    $admin=[Security.Principal.SecurityIdentifier]::new([Security.Principal.WellKnownSidType]::BuiltinAdministratorsSid,$null)
    if ($acl.GetOwner([Security.Principal.SecurityIdentifier]) -ne $admin) {
        $acl.SetOwner($admin)
        Set-Acl -LiteralPath $Path -AclObject $acl
    }
    [Lilt.Deployment.RegistryTransaction]::RequireProtected((Get-Acl -LiteralPath $Path).Sddl,$true)
}
if ([IO.Path]::GetDirectoryName($root) -ne $base -or (Test-Path -LiteralPath $root)) { throw 'Unexpected staging directory.' }
Assert-PlainItem $base
$null=New-Item -ItemType Directory -Path $root
$created=[Collections.Generic.List[string]]::new()
$directories=[Collections.Generic.Stack[string]]::new()
$trace=$cert=$defaults=$originalFx=$null
$waveInstalled=$refreshAttempted=$installed=$trustAdded=$copyCreated=$ok=$attempted=$false
$exitCode=1
try {
    Write-ProgressLine 'HALO_TRIAL_STARTED'
    Assert-PlainItem $root
    foreach ($file in $reviewed.Keys) {
        $src=Join-Path $PSScriptRoot $file
        Assert-PlainItem $src
        $code=[IO.File]::ReadAllText($src).Replace([string][char]13+[char]10,[string][char]10)
        $bytes=[Text.Encoding]::UTF8.GetBytes($code)
        if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)) -cne $reviewed[$file]) {
            throw "Unexpected helper source $file"
        }
        $path=Join-Path $root ([IO.Path]::GetFileName($file))
        $output=[IO.File]::Open($path,'CreateNew','Write','None')
        $created.Add($path)
        try { $output.Write($bytes,0,$bytes.Length) } finally { $output.Dispose() }
    }
    Add-Type -Path (Join-Path $root 'TrialAudioState.cs')
    $null=& $setup -EndpointId $id
    [Lilt.Deployment.RegistryTransaction]::RequireProtected((Get-Acl -LiteralPath $base).Sddl,$true)
    $fxPath=[Lilt.Deployment.CapturePlan]::Capture+'\'+[Lilt.Deployment.CapturePlan]::GuidPart($id)+'\FxProperties'
    $originalFx=Read-HaloFx
    Assert-Binding 'Candidate'
    $defaults=[LiltTrialAudioState]::ReadRoleIds() -join '|'
    if (![LiltTrialAudioState]::IsCaptureIdle($id)) { throw 'Halo input is busy.' }
    $emptyRoots=@(foreach ($p in @('SOFTWARE\Lilt\Capture\Bindings','SOFTWARE\Lilt\Capture','SOFTWARE\Lilt')) {
        if (!(Test-Path -LiteralPath "HKLM:\$p")) { $p }
    })
    if ($emptyRoots.Count -ne 3) { throw 'Preexisting registration root. Refusing shared changes.' }
    if ($RefreshHalo) {
        . "$root\HaloDevice.ps1"
        $read=[Lilt.Deployment.RegistryTransaction]::new($false)
        try {
            $wave=[Lilt.Deployment.HaloWave]::Resolve($read,$id)
            if ($wave.Active($read)) { throw 'Existing HFP interface effect.' }
        } finally { $read.Dispose() }
        $pair=Get-HaloPair $wave
        Assert-HaloPairIdle $pair
        $playback=Read-HaloPlaybackFx $pair
        Write-ProgressLine 'HALO_EXACT_INSTANCE_IDLE_PLAYBACK_SAVED'
    }
    Write-ProgressLine 'EXACT_HALO_IDLE_SIX_ROLES_AND_NATIVE_FX_SAVED'
    foreach ($f in @($work,"$work\Lilt-$Thumb.cer","$work\LiltCaptureUniversal.dll")) { Assert-PlainItem $f }
    $cert=[Security.Cryptography.X509Certificates.X509Certificate2]::new([IO.File]::ReadAllBytes("$work\Lilt-$Thumb.cer"))
    $ekus=@($cert.Extensions | Where-Object {$_.Oid.Value -eq '2.5.29.37'} | ForEach-Object {$_.EnhancedKeyUsages} | ForEach-Object {$_.Value})
    $bc=@($cert.Extensions | Where-Object {$_.Oid.Value -eq '2.5.29.19'})
    $ku=@($cert.Extensions | Where-Object {$_.Oid.Value -eq '2.5.29.15'})
    $imageRun=if ($RetryFrom) { $RetryFrom } else { $Run }
    if ($cert.HasPrivateKey -or $cert.Thumbprint -ne $Thumb -or $cert.Subject -cne "CN=Lilt Halo Local Test $imageRun" -or
        $cert.Issuer -ne $cert.Subject -or $cert.NotAfter -gt (Get-Date).AddHours(4) -or $cert.NotAfter -lt (Get-Date) -or
        $ekus.Count -ne 1 -or $ekus[0] -ne '1.3.6.1.5.5.7.3.3' -or $bc.Count -ne 1 -or $bc[0].CertificateAuthority -or
        $ku.Count -ne 1 -or $ku[0].KeyUsages.ToString() -ne 'DigitalSignature') { throw 'Unexpected signing certificate.' }
    $payload=[IO.File]::ReadAllBytes("$work\LiltCaptureUniversal.dll")
    if ($payload.Length -gt 32MB -or $payload.Length -lt 4096 -or
        [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($payload)) -cne $DllHash) { throw 'Image pin mismatch.' }
    if ($RetryFrom) {
        $prior=Join-Path $base "Lilt-Halo-$RetryFrom"
        $priorLog=Join-Path $prior 'status.log'
        if (!$RefreshHalo -or $RetryFrom -eq $Run) { throw 'Invalid retry.' }
        foreach ($path in @("$base\Lilt","$base\Lilt\Audio",$library,$prior,$priorLog)) {
            Assert-PlainItem $path
            [Lilt.Deployment.RegistryTransaction]::RequireProtected((Get-Acl -LiteralPath $path).Sddl,$true)
        }
        $priorLines=@(Get-Content -LiteralPath $priorLog)
        if ($priorLines -notcontains 'ROLLBACK_CONFIRMED_NATIVE_FX_INTACT' -or $priorLines -notcontains 'TRANSACTION_END 3' -or
            !($priorLines -match '^FILE_REVIEW_REQUIRED ') -or
            (Get-FileHash -LiteralPath $library).Hash -cne $DllHash -or
            @(Get-ChildItem -LiteralPath $prior -Force).Count -ne 1 -or
            @(Get-ChildItem -LiteralPath "$base\Lilt" -Force).Count -ne 1 -or
            @(Get-ChildItem -LiteralPath "$base\Lilt\Audio" -Force).Count -ne 1) { throw 'Unable to verify the previous exact image and rollback record.' }
        $priorCopy=Join-Path ([IO.Path]::GetDirectoryName($work)) "$RetryFrom\status.log"
        Assert-PlainItem $priorCopy
        if ([IO.File]::ReadAllText($priorCopy).Trim() -cne [IO.File]::ReadAllText($priorLog).Trim()) { throw 'Prior log not archived.' }
        $directories.Push("$base\Lilt")
        $directories.Push("$base\Lilt\Audio")
        $copyCreated=$true
        Write-ProgressLine 'REUSING_EXACT_LOCAL_IMAGE_NO_REPLACEMENT'
    } else {
        if (Test-Path -LiteralPath "$base\Lilt") { throw 'Refusing to overwrite an existing installation.' }
        foreach ($path in @("$base\Lilt","$base\Lilt\Audio")) {
            $null=New-Item -ItemType Directory -Path $path
            $directories.Push($path)
            Protect-NewTrialItem $path
        }
        $out=[IO.File]::Open($library,'CreateNew','Write','None')
        $copyCreated=$true
        try { $out.Write($payload,0,$payload.Length) } finally { $out.Dispose() }
        Protect-NewTrialItem $library
    }
    $signer=[Security.Cryptography.X509Certificates.X509Certificate]::CreateFromSignedFile($library)
    try { if ($signer.GetCertHashString() -ne $Thumb) { throw 'Signer mismatch.' } } finally { $signer.Dispose() }
    try {
        . "$root\TrialTrace.ps1"
        $trace=Start-LiltTrialTrace $root $Run 'Halo'
        Write-ProgressLine 'PRIVATE_STAGE_TRACE_STARTED'
    } catch { Write-ProgressLine 'PRIVATE_STAGE_TRACE_UNAVAILABLE' }
    Assert-TrialDefaults
    Assert-Binding 'Candidate'
    if (![LiltTrialAudioState]::IsCaptureIdle($id)) { throw 'Halo input became busy.' }
    try {
        $store=[Security.Cryptography.X509Certificates.X509Store]::new('Root','LocalMachine')
        try {
            $store.Open('ReadWrite,OpenExistingOnly')
            if ($store.Certificates.Find('FindByThumbprint',$Thumb,$false).Count) { throw 'Unexpected pre-existing trust.' }
            $trustAdded=$true
            $store.Add($cert)
        } finally { $store.Dispose() }
        $attempted=$true
        $result=& $setup -Apply -HaloJournal -EndpointId $id -ExpectedSha256 $DllHash
        $installed=$true
        if ($result.Status -ne 'Registered') { throw 'Registration did not finish.' }
    } finally { Remove-HaloTrust }
    Assert-Binding 'Bound'
    Assert-TrialDefaults
    if ($RefreshHalo) {
        Assert-HaloPairIdle $pair
        Invoke-HaloWaveChange $wave $false
        $waveInstalled=$true
        Write-ProgressLine 'HALO_WAVE_MIC_ONLY_WITH_MICROSOFT_PROXY'
        $refreshAttempted=$true
        Restart-HaloWave $wave $pair
        Assert-TrialDefaults
        if ((Read-HaloPlaybackFx $pair) -cne $playback) { throw 'Playback effects changed during refresh.' }
        Assert-Binding 'Bound'
        Write-ProgressLine 'HALO_PLAYBACK_INTACT_CAPTURE_BOUND'
    }
    Write-ProgressLine 'READY_FOR_STANDARD_USER_CHECK'
    $watch=[Diagnostics.Stopwatch]::StartNew()
    do {
        if ([IO.File]::Exists("$work\failed")) { throw 'Standard-user verification failed.' }
        if ([IO.File]::Exists("$work\passed")) {
            if (![LiltTrialAudioState]::IsCaptureIdle($id)) { throw 'Halo check left an open stream.' }
            Assert-Binding 'Bound'
            Assert-TrialDefaults
            if ((Get-FileHash -LiteralPath $library).Hash -cne $DllHash) { throw 'Installed image changed.' }
            if ($RefreshHalo) {
                Assert-SameHaloPair $pair (Get-HaloPair $wave)
                if ((Read-HaloPlaybackFx $pair) -cne $playback) { throw 'Playback effects changed during verification.' }
            }
            Write-ProgressLine 'LIVE_VERIFIED_NATIVE_FX_AND_SIX_ROLES_UNCHANGED'
            $ok=$true
            $exitCode=0
            break
        }
        Start-Sleep -Milliseconds 150
    } while ($watch.Elapsed.TotalSeconds -lt 100)
    if (!$ok) { throw 'Standard-user check timed out.' }
} catch {
    Write-ProgressLine ("FAILED line=$($_.InvocationInfo.ScriptLineNumber) "+$_.Exception.Message+' '+$_.ScriptStackTrace.Replace([string][char]10,' '))
} finally {
    try { Remove-HaloTrust } catch { Write-ProgressLine 'RETRY_TRUST_CLEANUP' }
    if (!$ok -and $attempted) {
        try {
            if ($waveInstalled) {
                Invoke-HaloWaveChange $wave $true
                $waveInstalled=$false
                Write-ProgressLine 'HALO_WAVE_REMOVED'
            }
            $preview=& $setup -Restore -EndpointId $id
            if ($preview.Status -eq 'WouldRestore' -or ($installed -and $refreshAttempted -and $preview.Reason -eq 'EndpointEffectsChanged')) {
                $removed=& $setup -Apply -HaloJournal -Restore -EndpointId $id
                if ($removed.Status -ne 'Restored') { throw 'Rollback did not finish.' }
                $installed=$false
            } elseif ($installed -or $preview.Reason -ne 'NotBound') { throw 'Unexpected binding on rollback.' }
            Remove-EmptyHaloRoots
            if ($refreshAttempted) {
                Restart-HaloWave $wave $pair
                if ((Read-HaloPlaybackFx $pair) -cne $playback) { throw 'Playback effects differ after rollback.' }
            }
            foreach ($p in @([Lilt.Deployment.CapturePlan]::Com,[Lilt.Deployment.CapturePlan]::Apo,'SOFTWARE\Lilt')) {
                if (Test-Path -LiteralPath "HKLM:\$p") { throw 'Unexpected registration remains.' }
            }
            $fx=Get-Item -LiteralPath "HKLM:\$fxPath"
            if ($fx.GetValueNames() -contains [Lilt.Deployment.CapturePlan]::Effect -or
                $fx.GetValueNames() -contains [Lilt.Deployment.CapturePlan]::Modes -or (Read-HaloFx) -cne $originalFx) {
                throw 'Effect post-image mismatch.'
            }
            Write-ProgressLine 'ROLLBACK_CONFIRMED_NATIVE_FX_INTACT'
        } catch { $exitCode=3; Write-ProgressLine "REGISTRY_REVIEW_REQUIRED $($_.Exception.Message)" }
    }
    if (!$ok -and !$installed -and $exitCode -ne 3) {
        try {
            if ($copyCreated) {
                Assert-PlainItem $library
                if ((Get-FileHash -LiteralPath $library).Hash -cne $DllHash) { throw 'Modified DLL left untouched.' }
                $until=[DateTime]::UtcNow.AddSeconds(12)
                do {
                    try { [IO.File]::Delete($library); break }
                    catch { if ([DateTime]::UtcNow -ge $until) { throw }; Start-Sleep -Milliseconds 300 }
                } while ($true)
            }
            while ($directories.Count) { [IO.Directory]::Delete($directories.Pop(),$false) }
            Write-ProgressLine 'NO_TRIAL_IMAGE_REMAINS'
        } catch { $exitCode=3; Write-ProgressLine "FILE_REVIEW_REQUIRED $($_.Exception.Message)" }
    }
    if ($defaults) {
        try { Assert-TrialDefaults; Write-ProgressLine 'SIX_DEFAULTS_UNCHANGED' }
        catch { $exitCode=3; Write-ProgressLine 'DEFAULTS_CHANGED_EXTERNALLY' }
    }
    try { Remove-HaloTrust } catch { $exitCode=4; Write-ProgressLine 'TRUST_REVIEW_REQUIRED' }
    if ($cert) { $cert.Dispose() }
    if ($trace) {
        try { Stop-LiltTrialTrace $trace } catch { Write-ProgressLine "TRACE_READ_FAILED $($_.Exception.Message)" }
    }
    if ($RetryFrom -and ($ok -or ($copyCreated -and ![IO.File]::Exists($library)))) {
        # Only retire previously archived retry logs for this identical image.
        # Enumerate the private trial receipts read-only. Reconstruct and verify
        # each protected full path before deleting only its single status file.
        try {
            $localRoot=[IO.Path]::GetDirectoryName($work)
            foreach ($receipt in (Get-ChildItem -LiteralPath $localRoot -Directory -Force)) {
                if ($receipt.Name -notmatch '\A[a-f0-9]{32}\z' -or $receipt.Name -eq $Run -or $receipt.LinkType) { continue }
                $old=Join-Path $base ("Lilt-Halo-"+$receipt.Name)
                $oldLog=Join-Path $old 'status.log'
                $archived=Join-Path $receipt.FullName 'status.log'
                $meta=Join-Path $receipt.FullName 'trial.json'
                if ($old -eq $root -or $old -eq $prior -or [IO.Path]::GetDirectoryName($old) -ne $base -or
                    ![IO.File]::Exists($oldLog) -or ![IO.File]::Exists($archived) -or ![IO.File]::Exists($meta)) { continue }
                foreach ($entry in @($old,$oldLog,$archived,$meta)) { Assert-PlainItem $entry }
                $oldRecord=[IO.File]::ReadAllText($meta) | ConvertFrom-Json -AsHashtable
                if ($oldRecord.Run -cne $receipt.Name -or $oldRecord.RetryFrom -cne $RetryFrom -or $oldRecord.Hash -cne $DllHash -or
                    $oldRecord.Guid -ne $EndpointGuid -or $oldRecord.Thumb -ne $Thumb -or
                    @(Get-ChildItem -LiteralPath $old -Force).Count -ne 1) { continue }
                $saved=[IO.File]::ReadAllText($oldLog).Trim()
                if (!$saved.EndsWith('TRANSACTION_END 3') -or !$saved.Contains('HALO_WAVE_REMOVED') -or
                    $saved -cne [IO.File]::ReadAllText($archived).Trim()) { continue }
                [IO.File]::Delete($oldLog)
                [IO.Directory]::Delete($old,$false)
            }
            [IO.File]::Delete($priorLog)
            [IO.Directory]::Delete($prior,$false)
        }
        catch { Write-ProgressLine 'PREVIOUS_ARCHIVED_LOG_CLEANUP_PENDING' }
    }
    Write-ProgressLine "TRANSACTION_END $exitCode"
    $until=[DateTime]::UtcNow.AddSeconds(12)
    while (![IO.File]::Exists("$work\log-read") -and [DateTime]::UtcNow -lt $until) { Start-Sleep -Milliseconds 150 }
    foreach ($file in $created) { [IO.File]::Delete($file) }
    if ([IO.File]::Exists("$work\log-read") -and $exitCode -lt 3) {
        [IO.File]::Delete($log)
        [IO.Directory]::Delete($root,$false)
    }
}
exit $exitCode
