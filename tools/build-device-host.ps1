#Requires -Version 7.0
# Compile for the inbox 64-bit .NET Framework. No PowerShell or SDK is required at runtime.
[CmdletBinding()]
param([ValidateSet('adaptive','verification','distribution')][string]$OutputFolder='adaptive',[string]$SignedCapture)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$root=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$src=Join-Path $root 'endpoint\driver\universal'
$dest=New-Item -ItemType Directory -Path (Join-Path $root "target\$OutputFolder") -Force
$exe=Join-Path $dest.FullName $(if($OutputFolder -eq 'distribution'){'zhiyin.DeviceHost.exe'}else{'Lilt.DeviceHost.exe'})
$fx=Join-Path ([Environment]::GetFolderPath('Windows')) 'Microsoft.NET\Framework64\v4.0.30319'
$pin=''
$resources=[Collections.Generic.List[Microsoft.CodeAnalysis.ResourceDescription]]::new()
if ($SignedCapture) {
    $file=Get-Item -LiteralPath $SignedCapture
    if ($file.Attributes -band [IO.FileAttributes]::ReparsePoint -or $file.Length -lt 4096 -or $file.Length -gt 32MB) { throw 'Unexpected capture library.' }
    $handle=[IO.File]::Open($file.FullName,'Open','Read','Read')
    try {
        $auth=Get-AuthenticodeSignature -LiteralPath $file.FullName
        if ($auth.Status -ne 'Valid' -or $auth.SignatureType -ne 'Authenticode' -or !$auth.SignerCertificate) {throw 'A trusted embedded signature is required for a provisioning build.'}
        $bytes=[IO.File]::ReadAllBytes($file.FullName)
        $pin=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes))
        $data=[Text.Encoding]::ASCII.GetString($bytes)
        if (!$data.Contains('LILT_UNIVERSAL_CAPTURE_MFX_V1'+[char]0) -or !$data.Contains('DllGetClassObject'+[char]0)) {throw 'Unexpected APO build.'}
        $resources.Add([Microsoft.CodeAnalysis.ResourceDescription]::new('Lilt.Device.Image',[Func[IO.Stream]]{[IO.MemoryStream]::new($bytes,$false)},$false))
    } finally {$handle.Dispose()}
}
$references=[Collections.Generic.List[Microsoft.CodeAnalysis.MetadataReference]]::new()
foreach($name in @('mscorlib','System','System.Core','System.Web.Extensions','System.Web','System.Security','System.Xml','System.Runtime.Serialization')) {
    $references.Add([Microsoft.CodeAnalysis.MetadataReference]::CreateFromFile((Join-Path $fx ($name+'.dll'))))
}
$trees=[Collections.Generic.List[Microsoft.CodeAnalysis.SyntaxTree]]::new()
$options=[Microsoft.CodeAnalysis.CSharp.CSharpParseOptions]::Default.WithPreprocessorSymbols([string[]]@('ADAPTIVE'))
foreach($name in @('CapturePlan','HaloWave','InventoryReader','RegistryTransaction','TrialJournal','Adaptive','DriverInventory','DeviceHost','CaptureImage')) {
    $path=Join-Path $src ($name+'.cs')
    $trees.Add([Microsoft.CodeAnalysis.CSharp.CSharpSyntaxTree]::ParseText([IO.File]::ReadAllText($path),$options,$name+'.cs'))
}
$trees.Add([Microsoft.CodeAnalysis.CSharp.CSharpSyntaxTree]::ParseText('namespace Lilt.Deployment { internal static class BuildPin { internal const string Value="'+$pin+'"; } }'))
$settings=[Microsoft.CodeAnalysis.CSharp.CSharpCompilationOptions]::new([Microsoft.CodeAnalysis.OutputKind]::ConsoleApplication).
    WithPlatform([Microsoft.CodeAnalysis.Platform]::X64).WithOptimizationLevel([Microsoft.CodeAnalysis.OptimizationLevel]::Release).WithDeterministic($true)
$compilation=[Microsoft.CodeAnalysis.CSharp.CSharpCompilation]::Create('zhiyin.DeviceHost',$trees,$references,$settings)
$output=[IO.MemoryStream]::new()
try {
    $result=$compilation.Emit($output,$null,$null,$null,$resources)
    if(!$result.Success){ throw (($result.Diagnostics | ForEach-Object {$_.ToString()}) -join [Environment]::NewLine) }
    [IO.File]::WriteAllBytes($exe,$output.ToArray())
} finally {$output.Dispose()}
$data=& $exe --inventory | Out-String | ConvertFrom-Json
if($LASTEXITCODE -ne 0 -or !$data.inventoryOnly -or $data.graphVerified -or $data.captureStarted -or $data.canInstall -ne [bool]$SignedCapture) {throw 'Device host preflight failed.'}
Write-Host "Built x64 device host. Signed payload included = $($data.canInstall). No system changes."
$data.devices | Format-Table name,bus,driver,version,state,reason | Out-Host
