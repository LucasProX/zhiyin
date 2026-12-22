#Requires -Version 7.0
# No parameter set self-elevates. Inventory uses OpenSubKey(read-only) only.
[CmdletBinding(PositionalBinding = $false)]
param(
    [string]$EndpointId,
    [switch]$Restore,
    [switch]$Apply,
    [switch]$HaloJournal,
    [string]$ExpectedSha256,
    [switch]$Json
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64' -or
    [Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne 'X64') {
    throw 'Use Windows x64 and native 64-bit PowerShell 7.'
}
if ($Apply -and !$EndpointId) { throw 'Apply requires one explicit capture EndpointId.' }
if ($ExpectedSha256 -and $ExpectedSha256 -notmatch '\A[0-9a-f]{64}\z') { throw 'Invalid SHA-256.' }
if ($Apply -and !$Restore -and !$ExpectedSha256) { throw 'Apply requires the trusted release SHA-256.' }
if (-not ('Lilt.Deployment.CapturePlan' -as [type])) {
    Add-Type -Path (Join-Path $PSScriptRoot 'CapturePlan.cs'), (Join-Path $PSScriptRoot 'RegistryTransaction.cs'), (Join-Path $PSScriptRoot 'TrialJournal.cs'), (Join-Path $PSScriptRoot 'HaloWave.cs')
}
if ($EndpointId) { [void][Lilt.Deployment.CapturePlan]::GuidPart($EndpointId) }
$programs = [Environment]::GetFolderPath('ProgramFiles')
$library = Join-Path $programs 'Lilt\Audio\LiltCaptureUniversal.dll'
$pin = $ExpectedSha256.ToUpperInvariant()
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$source = $hive = $null
try {
    $sid = $identity.User.Value
    if ($Apply) {
        if (-not [Security.Principal.WindowsPrincipal]::new($identity).IsInRole(
            [Security.Principal.WindowsBuiltInRole]::Administrator) -or
            ![Lilt.Deployment.RegistryTransaction]::IsConsoleOwner($sid, [Diagnostics.Process]::GetCurrentProcess().SessionId)) {
            throw 'Elevate as the active console user. Alternate credentials and service accounts cannot own this binding.'
        }
        if (!$Restore) {
            # There is deliberately no path parameter or unsigned development fallback.
            foreach ($file in @($programs, (Join-Path $programs 'Lilt'), (Join-Path $programs 'Lilt\Audio'), $library)) {
                $entry = Get-Item -LiteralPath $file -Force
                if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Reparse point blocked: $file" }
                [Lilt.Deployment.RegistryTransaction]::RequireProtected((Get-Acl -LiteralPath $file).Sddl, $true)
            }
            $source = [IO.File]::Open($library, 'Open', 'Read', 'Read')
            if ($source.Length -lt 4096 -or $source.Length -gt 32MB) {
                throw 'Unexpected file size.'
            }
            if ((Get-FileHash -InputStream $source -Algorithm SHA256).Hash -cne $pin) { throw 'Image SHA-256 differs from pin.' }
            $auth = Get-AuthenticodeSignature -LiteralPath $library
            if ($auth.Status -ne 'Valid' -or $auth.SignatureType -ne 'Authenticode' -or !$auth.SignerCertificate) {
                throw 'A trusted embedded Authenticode signature is required.'
            }
            $source.Position = 0
            $pe = [Reflection.PortableExecutable.PEReader]::new($source, [Reflection.PortableExecutable.PEStreamOptions]::LeaveOpen)
            try {
                if ($pe.PEHeaders.CoffHeader.Machine -ne 'Amd64' -or !$pe.PEHeaders.IsDll) {
                    throw 'Expected a native x64 DLL.'
                }
            } finally { $pe.Dispose() }
            # A mix-up guard only. The SHA-256 pin authenticates the exact build.
            $source.Position = 0
            $reader = [IO.BinaryReader]::new($source, [Text.Encoding]::ASCII, $true)
            try {
                $data = [Text.Encoding]::ASCII.GetString($reader.ReadBytes([int]$source.Length))
                if (!$data.Contains("LILT_UNIVERSAL_CAPTURE_MFX_V1`0") -or !$data.Contains("DllGetClassObject`0")) {
                    throw 'Expected the universal device build, not a lab or pilot image.'
                }
            } finally { $reader.Dispose() }
        }
    }
    if ($HaloJournal) {
        if (!$Apply -or !$EndpointId) { throw 'The explicit Halo journal requires one operation and one target.' }
        $probe = [Lilt.Deployment.RegistryTransaction]::new($false)
        try {
            $pre = [Lilt.Deployment.CapturePlan]::Evaluate($probe,$EndpointId,$sid,$library,$pin,$Restore.IsPresent,$false,$true)
            if (!$pre.HandsFree -or $pre.Name -cne '花再 Halo Soundbar Hands-Free' -or
                $pre.Status -ne $(if ($Restore){'WouldRestore'}else{'Candidate'})) { throw 'The exact Halo endpoint was not verified.' }
            $filter=[Lilt.Deployment.HaloWave]::Resolve($probe,$EndpointId)
            if ($filter.Active($probe)) { throw 'Remove the matching Wave association through the Halo helper first.' }
        } finally { $probe.Dispose() }
        $hive = [Lilt.Deployment.RegistryTransaction]::OpenHaloJournal($EndpointId)
    } else {
        $hive = [Lilt.Deployment.RegistryTransaction]::new($Apply.IsPresent)
    }
    if ($Apply) { $hive.CheckAncestors(!$Restore) }
    $targets = if ($EndpointId) { $EndpointId } else {
        $root = if ($Restore) { [Lilt.Deployment.CapturePlan]::Bindings } else { [Lilt.Deployment.CapturePlan]::Capture }
        $index = $hive.Read($root)
        if ($index) {
            foreach ($name in $index.Children) {
                if (!$Restore) {
                    $entry = $hive.Read("$root\$name")
                    if (!$entry -or !$entry.Has('DeviceState', [Lilt.Deployment.Field]::Int(1))) { continue }
                }
                [Lilt.Deployment.CapturePlan]::Prefix + $name
            }
        }
    }
    $reports = @(foreach ($id in $targets) {
        [Lilt.Deployment.CapturePlan]::Evaluate($hive, $id, $sid, $library, $pin, $Restore.IsPresent, $Apply.IsPresent, $HaloJournal.IsPresent)
    })
    if ($Apply) {
        if ($reports.Count -ne 1 -or $reports[0].Status -notin @('Registered','Restored')) {
            throw "No changes committed. $($reports[0].Reason)"
        }
        if ($HaloJournal) {
            $after = [Lilt.Deployment.CapturePlan]::Evaluate($hive,$EndpointId,$sid,$library,$pin,$false,$false)
            if (!$after.HandsFree -or $after.Name -cne '花再 Halo Soundbar Hands-Free' -or
                (!$Restore -and $after.Status -ne 'Bound') -or
                ($Restore -and ($hive.Read([Lilt.Deployment.CapturePlan]::Bindings+'\'+[Lilt.Deployment.CapturePlan]::GuidPart($EndpointId))))) {
                throw 'Halo postflight failed, reverting the journal.'
            }
        }
        $hive.Commit()
    }
    if ($Json) { ConvertTo-Json -InputObject $reports -Depth 3 -Compress } else { $reports }
} finally {
    if ($hive) { $hive.Dispose() }
    if ($source) { $source.Dispose() }
    $identity.Dispose()
}
