# Run without arguments to verify the official package without opening its installer.
param([switch]$OpenInstaller)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# Limit module auto-loading to the built-ins for this PowerShell host.
$env:PSModulePath = Join-Path $PSHOME 'Modules'
$uri = 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip'
$sha = 'BC44E8974191A5A2427D6C979E2DAB08DBB09925F3F435DFA2F0BA3E45B6EB90'
$signer = 'A77952D93229D0EC36E2543081EEA7D125732B9C'
$root = [IO.Path]::GetFullPath((Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Temp'))
$leaf = 'Lilt-Cable-' + [Guid]::NewGuid().ToString('N')
$stage = Join-Path $root $leaf
$created = $false
$code = 10
try {
    if (-not [Environment]::Is64BitProcess) { throw '64-bit Windows required' }
    $dir = New-Item -ItemType Directory -Path $stage
    if ($dir.FullName -ne $stage -or $dir.Parent.FullName -ne $root) { throw 'Invalid stage' }
    $created = $true
    $archive = Join-Path $stage 'Pack46.zip'
    $payload = Join-Path $stage 'Driver'

    $code = 11
    $curl = Join-Path ([Environment]::SystemDirectory) 'curl.exe'
    & $curl -q --proto '=https' --proto-redir '=https' --fail --silent --show-error --location --max-time 50 --max-filesize 4194304 --output $archive $uri
    if ($LASTEXITCODE -ne 0) { throw 'Download failed' }

    $code = 12
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $archive).Hash -ne $sha) { throw 'Unknown archive' }
    Expand-Archive -LiteralPath $archive -DestinationPath $payload
    $installer = Join-Path $payload 'VBCABLE_Setup_x64.exe'
    $catalog = Join-Path $payload 'vbaudio_cable64_win10.cat'
    $appSignature = Get-AuthenticodeSignature -LiteralPath $installer
    $driverSignature = Get-AuthenticodeSignature -LiteralPath $catalog
    if ($appSignature.Status -ne 'Valid' -or $appSignature.SignerCertificate.Thumbprint -ne $signer -or
        $driverSignature.Status -ne 'Valid' -or
        $driverSignature.SignerCertificate.Subject -notlike 'CN=Microsoft Windows Hardware Compatibility Publisher,*') {
        throw 'Unknown publisher'
    }

    if ($OpenInstaller) {
        # Only the original vendor wizard requests elevation. Never automate its prompts.
        $code = 13
        $wizard = Start-Process -FilePath $installer -WorkingDirectory $payload -Verb RunAs -PassThru -Wait
        $code = 14
        if ($wizard.ExitCode -ne 0) { throw 'Wizard did not complete' }
    }
    $code = 0
} catch {
    [Console]::Error.WriteLine($_.Exception.Message)
} finally {
    if ($created -and (Test-Path -LiteralPath $stage -PathType Container)) {
        $actual = Get-Item -LiteralPath $stage -Force
        if ($actual.FullName -eq $stage -and $actual.Parent.FullName -eq $root -and
            $actual.Name -eq $leaf -and -not ($actual.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            Remove-Item -LiteralPath $actual.FullName -Force -Recurse -ErrorAction SilentlyContinue
        }
    }
}
exit $code
