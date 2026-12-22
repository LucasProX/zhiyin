#Requires -Version 7.0
# Dot-source only. No machine trust, installation, timestamp server or PFX.
using namespace System.Security.Cryptography
using namespace System.Security.Cryptography.X509Certificates

function New-LiltLocalSignature {
    [CmdletBinding()]
    param([Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Folder)
    Set-StrictMode -Version Latest
    $ErrorActionPreference = 'Stop'
    if (-not $IsWindows -or -not [IO.Path]::IsPathFullyQualified($Folder)) {
        throw 'Specify the absolute path of a private Windows candidate copy.'
    }
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    if ([Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'Run local signing as the desktop user without elevation.'
    }
    $local = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\.local'))
    $root = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($Folder))
    $originals = Join-Path $local 'y360-candidates'
    if (-not $root.StartsWith("$local\",[StringComparison]::OrdinalIgnoreCase) -or
        $root.StartsWith("$originals\",[StringComparison]::OrdinalIgnoreCase)) {
        throw 'Sign a separate copy under .local, outside the original y360-candidates directory.'
    }
    function Assert-LiltPlainItem([string]$Path, [bool]$Directory) {
        $item = Get-Item -LiteralPath $Path -Force
        if ($item.PSIsContainer -ne $Directory -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            $item.LinkType -or (-not $Directory -and $item.Length -eq 0)) {
            throw "Refusing a link, empty file, or unexpected item at $Path."
        }
    }
    $dir = $root
    while ($dir -ne $local) {
        Assert-LiltPlainItem $dir $true
        $dir = [IO.Path]::GetDirectoryName($dir)
    }
    Assert-LiltPlainItem $local $true
    Assert-LiltPlainItem $originals $true
    $receipt = Join-Path $root 'Verification.json'
    Assert-LiltPlainItem $receipt $false
    $digest = (Get-FileHash -LiteralPath $receipt).Hash
    $original = $null
    foreach ($candidate in (Get-ChildItem -LiteralPath $originals -Directory -Force)) {
        if ($candidate.Name -notmatch '^unsigned-[0-9a-f]{32}$' -or $candidate.LinkType) { continue }
        $record = Join-Path $candidate.FullName 'Verification.json'
        if (-not [IO.File]::Exists($record)) { continue }
        Assert-LiltPlainItem $record $false
        if ((Get-FileHash -LiteralPath $record).Hash -eq $digest) {
            $original = $candidate.FullName
            break
        }
    }
    if (-not $original) { throw 'No matching original WDK verification receipt in this project.' }
    $manifest = Get-Content -LiteralPath $receipt -Raw | ConvertFrom-Json -AsHashtable
    if ($manifest.Profile -ne 'Star Y360 non-RAW MFX' -or $manifest.Target -ne 'Windows 11 x64 26100' -or
        $manifest.Wdk -ne '10.0.26100.6584' -or $manifest.Files -isnot [array] -or $manifest.Files.Count -ne 5) {
        throw 'Expected the verified five-file Star Y360 WDK build.'
    }
    $scope = Import-PowerShellDataFile -LiteralPath "$PSScriptRoot\StarY360Scope.psd1"
    $hashes = @{}
    foreach ($entry in $manifest.Files) {
        if ($entry.Path -isnot [string] -or $entry.SHA256 -isnot [string] -or
            $entry.SHA256 -notmatch '^[0-9A-F]{64}$' -or $hashes.ContainsKey($entry.Path)) {
            throw 'Invalid or duplicate entry in the build receipt.'
        }
        $hashes[$entry.Path] = $entry.SHA256
    }
    $dll = 'component\lilt_capture_mfx_2.dll'
    $release = Join-Path $local 'y360-apo-target\release\lilt_capture_apo.dll'
    if ((Get-FileHash -LiteralPath $release).Hash -ne $hashes[$dll]) { throw 'Rebuild the current device-only release DLL.' }
    $pilot = & "$PSScriptRoot\Inspect-StarY360.ps1"
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($release))
    if (-not $pilot.HardwareMatch -or -not $text.Contains($pilot.KsInstance) -or $text.Contains($pilot.CaptureId) -or
        -not $text.Contains($identity.User.Value) -or $text.Contains('LILT_LAB_SECTION')) {
        throw 'The current release must be bound to this microphone and desktop user.'
    }
    if (@(Get-ChildItem -LiteralPath $root -Force).Count -ne 3) { throw 'Unexpected candidate root contents.' }
    $cats = [ordered]@{}
    foreach ($part in @('extension','component')) {
        $inf = $scope[$part].file
        $cat = [IO.Path]::ChangeExtension($inf,'.cat')
        $files = @($inf,$cat)
        if ($part -eq 'component') { $files += 'lilt_capture_mfx_2.dll' }
        if ($hashes["$part\$inf"] -ne $scope[$part].sha) { throw "Unreviewed INF scope for $inf." }
        foreach ($base in @($original,$root)) {
            $sub = Join-Path $base $part
            Assert-LiltPlainItem $sub $true
            if (@(Get-ChildItem -LiteralPath $sub -Force).Count -ne $files.Count) { throw "Unexpected contents of $sub." }
            foreach ($name in $files) {
                $file = Join-Path $sub $name
                Assert-LiltPlainItem $file $false
                if ((Get-FileHash -LiteralPath $file).Hash -ne $hashes["$part\$name"]) { throw "Build mismatch for $file." }
            }
        }
        $cms = [Pkcs.SignedCms]::new()
        $cms.Decode([IO.File]::ReadAllBytes("$root\$part\$cat"))
        if ($cms.ContentInfo.ContentType.Value -ne '1.3.6.1.4.1.311.10.1' -or
            $cms.SignerInfos.Count -ne 0 -or $cms.Certificates.Count -ne 0) { throw "Expected an unsigned WDK catalog for $part." }
        $cats["$part\$cat"] = [Convert]::ToBase64String($cms.ContentInfo.Content)
    }

    $tool = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\bin\10.0.26100.0\x64\signtool.exe'
    $publisher = Get-AuthenticodeSignature -LiteralPath $tool
    if ($publisher.Status -ne 'Valid' -or $publisher.SignerCertificate.Subject -notlike 'CN=Microsoft Corporation, O=Microsoft Corporation,*') {
        throw 'Microsoft Windows SDK SignTool publisher validation failed.'
    }
    $nonce = [guid]::NewGuid().ToString('N')
    $keyName = "Lilt-Y360-$nonce"
    $parameters = [CngKeyCreationParameters]::new()
    $parameters.Provider = [CngProvider]::MicrosoftSoftwareKeyStorageProvider
    $parameters.ExportPolicy = [CngExportPolicies]::None
    $parameters.KeyUsage = [CngKeyUsages]::Signing
    $parameters.Parameters.Add([CngProperty]::new('Length',[BitConverter]::GetBytes([int]3072),[CngPropertyOptions]::None))
    $store = [X509Store]::new([StoreName]::My,[StoreLocation]::CurrentUser)
    $key = $rsa = $cert = $thumb = $null
    try {
        $store.Open([OpenFlags]::ReadWrite -bor [OpenFlags]::OpenExistingOnly)
        $key = [CngKey]::Create([CngAlgorithm]::Rsa,$keyName,$parameters)
        if ($key.IsMachineKey -or $key.ExportPolicy -ne [CngExportPolicies]::None -or $key.KeySize -ne 3072) {
            throw 'Invalid private key scope, export policy or size.'
        }
        $rsa = [RSACng]::new($key)
        $request = [CertificateRequest]::new("CN=Lilt Star Y360 Local Test $nonce",$rsa,[HashAlgorithmName]::SHA256,[RSASignaturePadding]::Pkcs1)
        $request.CertificateExtensions.Add([X509BasicConstraintsExtension]::new($false,$false,0,$true))
        $request.CertificateExtensions.Add([X509KeyUsageExtension]::new([X509KeyUsageFlags]::DigitalSignature,$true))
        $uses = [OidCollection]::new()
        $null = $uses.Add([Oid]::new('1.3.6.1.5.5.7.3.3'))
        $request.CertificateExtensions.Add([X509EnhancedKeyUsageExtension]::new($uses,$true))
        $now = [DateTimeOffset]::UtcNow
        $cert = $request.CreateSelfSigned($now.AddMinutes(-5),$now.AddHours(47))
        $thumb = $cert.Thumbprint
        $store.Add($cert)
        $PSNativeCommandUseErrorActionPreference = $false
        foreach ($relative in $cats.Keys) {
            $path = Join-Path $root $relative
            Assert-LiltPlainItem $path $false
            if ((Get-FileHash -LiteralPath $path).Hash -ne $hashes[$relative]) { throw "Catalog changed before signing $relative." }
            $log = & $tool sign /q /s My /sha1 $thumb /fd SHA256 $path 2>&1
            if ($LASTEXITCODE -ne 0) { throw "SignTool could not sign $relative. $($log -join ' ')" }
            $signed = [Pkcs.SignedCms]::new()
            $signed.Decode([IO.File]::ReadAllBytes($path))
            if ($signed.SignerInfos.Count -ne 1 -or $signed.SignerInfos[0].Certificate.Thumbprint -ne $thumb -or
                $signed.SignerInfos[0].DigestAlgorithm.Value -ne '2.16.840.1.101.3.4.2.1' -or
                [Convert]::ToBase64String($signed.ContentInfo.Content) -cne $cats[$relative]) {
                throw "Unexpected signer or modified catalog payload in $relative."
            }
            # Verify the CMS signature mathematically. Machine trust is a separate gate.
            $signed.CheckSignature($true)
        }
        foreach ($member in $hashes.Keys) {
            if (-not $cats.Contains($member) -and (Get-FileHash -LiteralPath (Join-Path $root $member)).Hash -ne $hashes[$member]) {
                throw "Package member changed while signing $member."
            }
        }
        $publicPath = Join-Path ([IO.Path]::GetDirectoryName($root)) "Lilt-$thumb.cer"
        $output = [IO.File]::Open($publicPath,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try { $output.Write($cert.RawData,0,$cert.RawData.Length) } finally { $output.Dispose() }
    } finally {
        # Revoke access to this single, randomly named key even on a signing error.
        try {
            if ($rsa) { $rsa.Dispose() }
            if ($key) {
                try { $key.Delete() } finally { $key.Dispose() }
                if ([CngKey]::Exists($keyName,$parameters.Provider)) { throw "Private key cleanup failed for $keyName." }
            }
        } finally {
            try {
                if ($cert) {
                    $store.Remove($cert)
                    if ($store.Certificates.Find([X509FindType]::FindByThumbprint,$thumb,$false).Count) {
                        throw "Personal certificate cleanup failed for $thumb."
                    }
                }
            } finally {
                if ($cert) { $cert.Dispose() }
                $store.Dispose()
            }
        }
    }
    [pscustomobject]@{ Thumbprint=$thumb; CertificatePath=$publicPath }
}
