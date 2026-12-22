#Requires -Version 7.0
#Requires -RunAsAdministrator
# Development recovery after an interrupted post-rollback refresh. Only
# available in the original, fully detached state, never changes registration.
[CmdletBinding()]
param([Parameter(Mandatory)][ValidatePattern('\A[0-9a-f-]{36}\z')][string]$EndpointGuid)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
$env:PSModulePath="$PSHOME\Modules;$([Environment]::SystemDirectory)\WindowsPowerShell\v1.0\Modules"
$id='{0.0.1.00000000}.'+[guid]::ParseExact($EndpointGuid,'D').ToString('B')
$base=[Environment]::GetFolderPath('ProgramFiles')
$reviewed=@{
    'HaloDevice.ps1'='5DE81D3F8D8A4148311EF0B1E407FD966CFF8558393DBEB57B945A711894BFFF'
    '..\TrialAudioState.cs'='7278E8EE12778B176854B41974317BBB757B228ABA1A0AE5F24C819F16521846'
    'HaloWave.cs'='F13DD02B121C58D184977DBF3F20CC7A4B8E94369BE7DD2ACF93CAA5FCF37725'
    'CapturePlan.cs'='472E98ABEE009B11567152F74595E24FDC793DE651207DE795F0514C74F73462'
    'RegistryTransaction.cs'='315CA938EEB997A6BD5981A787941BAB5DE06DB6A7B6826071148E78E1E4C02C'
    'Set-LiltCapture.ps1'='A34C3EDD74A4D11D5AB706F8654CF64DB7230EBE844140264E48E875AD1AFE13'
    '..\TrialTrace.ps1'='77F45D3C285A5DF91DA8818855B62072E9F29C59DBDFE7F2446C48F32E6BF05C'
    'TrialJournal.cs'='77AD362625B399B6389000FAD534A96F60B278E8C09D6BF1ACF90CD3F524FE9A'
}
function Read-VerifiedSource([string]$File) {
    $text=[IO.File]::ReadAllText((Join-Path $PSScriptRoot $File)).Replace([string][char]13+[char]10,[string][char]10)
    if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($text))) -cne $reviewed[$File]) {
        throw "Source changed: $File"
    }
    $text
}
function Write-ProgressLine([string]$Message) { Write-Host $Message }
Add-Type -TypeDefinition (Read-VerifiedSource '..\TrialAudioState.cs')
# No deployer is run. Compile only the reviewed registration reader.
$policy=Read-VerifiedSource 'CapturePlan.cs'
$hive=Read-VerifiedSource 'RegistryTransaction.cs'
$journal=Read-VerifiedSource 'TrialJournal.cs'
$waveCode=Read-VerifiedSource 'HaloWave.cs'
$ns='namespace Lilt.Deployment'
Add-Type -TypeDefinition ("using System.Collections.Generic; using System.Text.RegularExpressions; using System.Linq;"+[Environment]::NewLine+
    $hive+[Environment]::NewLine+$policy.Substring($policy.IndexOf($ns))+[Environment]::NewLine+
    $journal.Substring($journal.IndexOf($ns))+[Environment]::NewLine+$waveCode.Substring($waveCode.IndexOf($ns)))
. ([scriptblock]::Create((Read-VerifiedSource 'HaloDevice.ps1')))
$who=[Security.Principal.WindowsIdentity]::GetCurrent().User.Value
if (![Lilt.Deployment.RegistryTransaction]::IsConsoleOwner($who,[Diagnostics.Process]::GetCurrentProcess().SessionId)) { throw 'Active console required.' }
$read=[Lilt.Deployment.RegistryTransaction]::new($false)
function Assert-HaloDetached {
    $target=[Lilt.Deployment.HaloWave]::Resolve($read,$id)
    if ($target.Active($read) -or $null -ne $read.Read([Lilt.Deployment.CapturePlan]::Com) -or
        $null -ne $read.Read([Lilt.Deployment.CapturePlan]::Apo) -or $null -ne $read.Read('SOFTWARE\Lilt')) { throw 'Not detached.' }
    $report=[Lilt.Deployment.CapturePlan]::Evaluate($read,$id,$who,'','',$false,$false)
    if ($report.Status -ne 'Candidate' -or !$report.HandsFree) { throw 'Expected the native proxy only.' }
    return $target
}
try {
    $wave=Assert-HaloDetached
    $pair=Get-HaloPair $wave
    $roles=[LiltTrialAudioState]::ReadRoleIds() -join '|'
    $playback=Read-HaloPlaybackFx $pair
    Restart-HaloWave $wave $pair
    $null=Assert-HaloDetached
    if (([LiltTrialAudioState]::ReadRoleIds() -join '|') -ne $roles -or (Read-HaloPlaybackFx $pair) -cne $playback) {
        throw 'Audio verification failed.'
    }
} finally { $read.Dispose() }
exit 0
