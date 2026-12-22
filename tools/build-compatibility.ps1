#Requires -Version 7.0
# Independent, unsigned local preflight. No driver, installer or audio access.
[CmdletBinding()]
param([ValidateSet('adaptive','verification','distribution')][string]$OutputFolder='adaptive',[switch]$Preview)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$root=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$src=Join-Path $root 'endpoint\driver\universal'
$dest=(New-Item -ItemType Directory -Force -Path (Join-Path $root "target\$OutputFolder")).FullName
$exe=Join-Path $dest $(if($OutputFolder -eq 'distribution'){'zhiyin.Compatibility.exe'}else{'Lilt.Compatibility.exe'})
if ($Preview) {$exe=Join-Path $dest 'Compatibility.Preview.exe'}
$fx=Join-Path ([Environment]::GetFolderPath('Windows')) 'Microsoft.NET\Framework64\v4.0.30319'
$references=[Collections.Generic.List[Microsoft.CodeAnalysis.MetadataReference]]::new()
foreach($name in @('mscorlib','System','System.Core','System.Web.Extensions','System.Web','System.Security','System.Xml','System.Runtime.Serialization','System.Drawing','System.Windows.Forms')) {
    $references.Add([Microsoft.CodeAnalysis.MetadataReference]::CreateFromFile((Join-Path $fx ($name+'.dll'))))
}
$trees=[Collections.Generic.List[Microsoft.CodeAnalysis.SyntaxTree]]::new()
$options=[Microsoft.CodeAnalysis.CSharp.CSharpParseOptions]::Default
if ($Preview) { $options=$options.WithPreprocessorSymbols([string[]]@('COMPAT_PREVIEW')) }
foreach($name in @('CapturePlan','HaloWave','InventoryReader','TrialJournal','Adaptive','DriverInventory','Compatibility')) {
    $path=Join-Path $src ($name+'.cs')
    $trees.Add([Microsoft.CodeAnalysis.CSharp.CSharpSyntaxTree]::ParseText([IO.File]::ReadAllText($path),$options,$name+'.cs'))
}

$settings=[Microsoft.CodeAnalysis.CSharp.CSharpCompilationOptions]::new([Microsoft.CodeAnalysis.OutputKind]::WindowsApplication).
    WithPlatform([Microsoft.CodeAnalysis.Platform]::X64).WithOptimizationLevel([Microsoft.CodeAnalysis.OptimizationLevel]::Release).WithDeterministic($true)
$compilation=[Microsoft.CodeAnalysis.CSharp.CSharpCompilation]::Create('zhiyin.Compatibility',$trees,$references,$settings)
$output=[IO.MemoryStream]::new()
$icon=[IO.File]::OpenRead((Join-Path $root 'assets\lilt.ico'))
try {
    $resources=$compilation.CreateDefaultWin32Resources($true,$false,$null,$icon)
    $result=$compilation.Emit($output,$null,$null,$resources,$null)
    if(!$result.Success){ throw (($result.Diagnostics | ForEach-Object {$_.ToString()}) -join [Environment]::NewLine) }
    [IO.File]::WriteAllBytes($exe,$output.ToArray())
} finally {$icon.Dispose();$output.Dispose()}
$json=(& $exe --report | Out-String).Trim()
if($LASTEXITCODE -ne 0 -or !$json){throw 'Could not read the local compatibility report.'}
$data=$json|ConvertFrom-Json
if(!$data.inventoryOnly -or $data.graphVerified -or $data.captureStarted -or $data.settingsChanged -or $data.installAttempted -or
    $data.error -or $json -match '(?i)S-1-5-|\{[a-f0-9-]{36}\}|\\\\|[A-F0-9]{64}|"name"|"id"|"serial"|"fingerprint"|"stamp"'){throw 'Read-only or redaction check failed.'}
if($Preview){
    $path=Join-Path $root '.local\compatibility-preview.png'
    & $exe --preview $path | Out-Null
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $path)) {throw 'Preview rendering failed.'}
}
Write-Output $json
