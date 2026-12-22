#requires -Version 7.0
# Private build tools for the Windows 11 x64 endpoint package.
# No kit installation, driver staging, signing, trust changes or admin rights.
# Usage from NewApp
#   $wdk = & .\tools\prepare-endpoint-wdk.ps1
#   & $wdk.InfVerif /h /v $infPath
#   & $wdk.Inf2Cat "/driver:$packagePath" /os:10_GE_X64 /verbose
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'WDK verification tools require Windows.' }
$base = Join-Path (Split-Path -Parent $PSScriptRoot) '.local\wdk'
$bin = Join-Path $base 'bin'
$version = '10.0.26100.6584'
$author = '566A31882BE208BE4422F7CFD66ED09F5D4524A5994F50CCC8B05EC0528C1353'
$source = "https://api.nuget.org/v3-flatcontainer/microsoft.windows.wdk.x64/$version/microsoft.windows.wdk.x64.$version.nupkg"
foreach ($dir in @($base, $bin)) {
    $item = New-Item -ItemType Directory -Force -Path $dir
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Unexpected link at $dir." }
}

function Get-LiltPinnedBuildFile([string]$Name, [string]$Uri, [string]$Digest) {
    $file = Join-Path $base $Name
    if (Test-Path -LiteralPath $file) {
        if ((Get-Item -LiteralPath $file -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Unexpected link at $file."
        }
        if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -eq $Digest) { return $file }
    }
    $tmp = Join-Path $base ([guid]::NewGuid().ToString('N') + '.download')
    try {
        Write-Verbose "Downloading $Uri"
        & curl.exe --proto '=https' --proto-redir '=https' --fail --silent --show-error --location --retry 3 --max-time 600 --output $tmp $Uri
        if ($LASTEXITCODE -ne 0 -or (Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash -ne $Digest) {
            throw "Download failed or SHA-256 mismatch for $Name."
        }
        [IO.File]::Move($tmp, $file, $true)
    } finally {
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
    }
    return $file
}

function Assert-LiltMicrosoftSignature([string]$File) {
    $sig = Get-AuthenticodeSignature -LiteralPath $File
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notlike 'CN=Microsoft Corporation, O=Microsoft Corporation,*') {
        throw "Microsoft Authenticode verification failed for $File ($($sig.Status))."
    }
}

$nuget = Get-LiltPinnedBuildFile 'nuget.exe' 'https://dist.nuget.org/win-x86-commandline/v6.14.0/nuget.exe' '92DBED160DDEE0F64B901E907439E021211B428E57C089ECC12FC38DCC4BD9A5'
Assert-LiltMicrosoftSignature $nuget
$package = Get-LiltPinnedBuildFile 'wdk.nupkg' $source 'C393D03DFB640B5C92F546B32F6770EF68CD3AAF691956E7D66D8E2C28A1B55E'
# NuGet checks the signed package contents, the Microsoft author and the
# NuGet.org countersignature including their timestamps. The five Inf2Cat
# binaries inside this release use Microsoft's internal tools certificate,
# whose root is not normally trusted by Windows. Do not install that root.
$validation = & $nuget verify -All $package -CertificateFingerprint $author -ForceEnglishOutput -NonInteractive -Verbosity normal 2>&1
if ($LASTEXITCODE -ne 0 -or
    $validation -notcontains "Successfully verified package 'Microsoft.Windows.WDK.x64.$version'." -or
    $validation -notcontains 'Signature type: Author' -or
    $validation -notcontains 'Signature type: Repository') {
    throw "WDK package verification failed.$([Environment]::NewLine)$($validation -join [Environment]::NewLine)"
}
$validation | Set-Content -LiteralPath (Join-Path $base 'package-verification.txt') -Encoding utf8NoBOM
Write-Verbose "Verified Microsoft.Windows.WDK.x64 $version and NuGet.org countersignature."
# This is the exact NuGet directory spelling, including the doubled slash.
$members = @(
    'c/tools//10.0.26100.0/x64/infverif.exe'
    'c/bin/10.0.26100.0/x64/stampinf.exe'
    'c/bin/10.0.26100.0/x86/Inf2Cat.exe'
    'c/bin/10.0.26100.0/x86/Microsoft.UniversalStore.HardwareWorkflow.Cabinets.dll'
    'c/bin/10.0.26100.0/x86/Microsoft.UniversalStore.HardwareWorkflow.Catalogs.dll'
    'c/bin/10.0.26100.0/x86/Microsoft.UniversalStore.HardwareWorkflow.InfReader.dll'
    'c/bin/10.0.26100.0/x86/Microsoft.UniversalStore.HardwareWorkflow.SubmissionBuilder.dll'
    'c/bin/10.0.26100.0/x86/WindowsProtectedFiles.xml'
)
$zip = [IO.Compression.ZipFile]::OpenRead($package)
try {
    foreach ($member in $members) {
        $entry = $zip.GetEntry($member)
        if (-not $entry) { throw "Missing WDK member $member." }
        $target = Join-Path $bin ([IO.Path]::GetFileName($member))
        $stream = $entry.Open()
        try { $expected = (Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
        finally { $stream.Dispose() }
        if (Test-Path -LiteralPath $target) {
            if ((Get-Item -LiteralPath $target -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "Unexpected link at $target."
            }
            if ((Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash -eq $expected) { continue }
        }
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true)
        if ((Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash -ne $expected) {
            throw "Extracted file does not match signed content: $member."
        }
    }
} finally { $zip.Dispose() }

$tools = [pscustomobject]@{
    Version = $version
    Bin = $bin
    InfVerif = Join-Path $bin 'infverif.exe'
    Inf2Cat = Join-Path $bin 'Inf2Cat.exe'
    StampInf = Join-Path $bin 'stampinf.exe'
}
Assert-LiltMicrosoftSignature $tools.InfVerif
Assert-LiltMicrosoftSignature $tools.StampInf
$verifyHelp = & $tools.InfVerif /? 2>&1
if (-not ($verifyHelp -match 'Driver Package INF Verifier')) { throw 'Cannot start InfVerif.' }
$catalogHelp = & $tools.Inf2Cat /? 2>&1
if ($LASTEXITCODE -ne 0 -or -not ($catalogHelp -match '10_GE_X64')) { throw 'Inf2Cat lacks Windows 11 24H2 x64 support.' }
$tools
