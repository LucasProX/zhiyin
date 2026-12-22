#Requires -Version 7.0
# Dot-source only. No machine trust, installation, timestamp server or PFX.
using namespace System.Security.Cryptography
using namespace System.Security.Cryptography.X509Certificates

function New-LiltHaloSignature {
    [CmdletBinding()]
    param([Parameter(Mandatory)][ValidatePattern('\A[0-9a-f]{32}\z')][string]$Run)
    New-LiltTrialSignature -Run $Run -Profile Halo
}

function New-LiltTrialSignature {
    [CmdletBinding()]
    param([Parameter(Mandatory)][ValidatePattern('\A[0-9a-f]{32}\z')][string]$Run,
          [Parameter(Mandatory)][ValidateSet('Halo','Headset')][string]$Profile)
    Set-StrictMode -Version Latest
    $ErrorActionPreference = 'Stop'
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    try {
        if (!$IsWindows -or [Security.Principal.WindowsPrincipal]::new($identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
            throw 'Use an unelevated Windows desktop session.'
        }
    } finally { $identity.Dispose() }
    $local = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..\.local'))
    $trialFolder,$buildFolder,$marker,$filename=if($Profile -ceq 'Headset'){
        'headset-trials','headset-apo','LILT_HEADSET_CAPTURE_MFX_V1','LiltHeadset.dll'
    }elseif($Profile -ceq 'Halo'){
        'hfp-trials','universal-apo','LILT_UNIVERSAL_CAPTURE_MFX_V1','LiltCaptureUniversal.dll'
    }else{throw 'Unknown signing profile.'}
    $root = Join-Path $local "$trialFolder\$Run"
    $image = Join-Path $local "$buildFolder\release\lilt_capture_apo.dll"
    foreach ($path in @($local,"$local\$trialFolder",$root,"$local\$buildFolder","$local\$buildFolder\release",$image)) {
        $entry = Get-Item -LiteralPath $path -Force
        # Cargo exposes the read-only output as a hard link to its build directory.
        # Only the separate CreateNew copy below is ever passed to SignTool.
        if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            ($entry.LinkType -and !($path -eq $image -and $entry.LinkType -eq 'HardLink'))) { throw 'Unexpected link in a trial.' }
    }
    $payload = [IO.File]::ReadAllBytes($image)
    $text = [Text.Encoding]::ASCII.GetString($payload)
    if ($payload.Length -lt 4096 -or $payload.Length -gt 32MB -or
        !$text.Contains($marker+[char]0) -or !$text.Contains('DllGetClassObject'+[char]0) -or
        (Get-AuthenticodeSignature -LiteralPath $image).Status -ne 'NotSigned') {
        throw 'Rebuild the matching unsigned capture APO first.'
    }
    $dll = Join-Path $root $filename
    $copy = [IO.File]::Open($dll,'CreateNew','Write','None')
    try { $copy.Write($payload,0,$payload.Length) } finally { $copy.Dispose() }
    $pin = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($payload))
    $tool = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\bin\10.0.26100.0\x64\signtool.exe'
    $publisher = Get-AuthenticodeSignature -LiteralPath $tool
    if ($publisher.Status -ne 'Valid' -or $publisher.SignerCertificate.Subject -notlike 'CN=Microsoft Corporation, O=Microsoft Corporation,*') {
        throw 'Microsoft Windows SDK SignTool publisher validation failed.'
    }
    $nonce = $Run
    $keyName = "Lilt-$Profile-$nonce"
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
        $request = [CertificateRequest]::new("CN=Lilt $Profile Local Test $nonce",$rsa,[HashAlgorithmName]::SHA256,[RSASignaturePadding]::Pkcs1)
        $request.CertificateExtensions.Add([X509BasicConstraintsExtension]::new($false,$false,0,$true))
        $request.CertificateExtensions.Add([X509KeyUsageExtension]::new([X509KeyUsageFlags]::DigitalSignature,$true))
        $uses = [OidCollection]::new()
        $null = $uses.Add([Oid]::new('1.3.6.1.5.5.7.3.3'))
        $request.CertificateExtensions.Add([X509EnhancedKeyUsageExtension]::new($uses,$true))
        $now = [DateTimeOffset]::UtcNow
        $cert = $request.CreateSelfSigned($now.AddMinutes(-5),$now.AddHours(3))
        $thumb = $cert.Thumbprint
        $store.Add($cert)
        $PSNativeCommandUseErrorActionPreference = $false
        if ((Get-FileHash -LiteralPath $dll).Hash -cne $pin) { throw 'Image changed before signing.' }
        $log = & $tool sign /q /s My /sha1 $thumb /fd SHA256 $dll 2>&1
        if ($LASTEXITCODE -ne 0) { throw "SignTool failed. $($log -join ' ')" }
        $signature = Get-AuthenticodeSignature -LiteralPath $dll
        if (!$signature.SignerCertificate -or $signature.SignerCertificate.Thumbprint -ne $thumb -or
            $signature.SignatureType -ne 'Authenticode') { throw 'Expected the unique embedded signature.' }
        $publicPath = Join-Path $root "Lilt-$thumb.cer"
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
    [pscustomobject]@{ Thumbprint=$thumb; CertificatePath=$publicPath; Hash=(Get-FileHash -LiteralPath $dll).Hash }
}
