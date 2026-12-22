#Requires -Version 7.0
# Read-only. No candidate code is loaded. No signing, staging or trust changes.
[CmdletBinding()]
param([Parameter(Mandatory)][ValidateNotNullOrEmpty()][string]$Folder)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw '需要 Windows 的签名验证服务。' }

function Assert-LiltPackageDirectory([string]$Path, [string[]]$Directories, [string[]]$Files) {
    $root = Get-Item -LiteralPath $Path -Force
    if ($root -isnot [IO.DirectoryInfo] -or ($root.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "请提供实际文件夹，不能使用链接或重解析点。$Path"
    }
    $items = @(Get-ChildItem -LiteralPath $root.FullName -Force)
    foreach ($item in $items) {
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            ($item.PSIsContainer -and $item.Name -notin $Directories) -or
            (-not $item.PSIsContainer -and ($item.Name -notin $Files -or $item.Length -eq 0))) {
            throw "候选包包含多余项目、空文件或链接。$($item.FullName)"
        }
    }
    $expected = @($Directories) + @($Files)
    $names = @($items | ForEach-Object { $_.Name })
    foreach ($name in $expected) {
        if ($name -notin $names) { throw "候选包缺少 $name，所在目录为 $Path" }
    }
    if ($names.Count -ne $expected.Count) { throw "候选包存在同名项目。$Path" }
}

function Invoke-LiltSignatureCheck([string]$Tool, [string]$Label, [string[]]$Options) {
    # Capture native diagnostics and also reject a warning exit code (2).
    $PSNativeCommandUseErrorActionPreference = $false
    $details = & $Tool verify /q @Options 2>&1
    if ($LASTEXITCODE -ne 0) {
        throw "$Label 未通过 SignTool 验证，退出码 $LASTEXITCODE。$([Environment]::NewLine)$($details -join [Environment]::NewLine)"
    }
}

$scope = Import-PowerShellDataFile -LiteralPath "$PSScriptRoot\StarY360Scope.psd1"
Assert-LiltPackageDirectory $Folder @('extension','component') @('Verification.json')
$root = (Get-Item -LiteralPath $Folder -Force).FullName
$manifest = Get-Content -LiteralPath "$root\Verification.json" -Raw | ConvertFrom-Json -AsHashtable
if ($manifest.Profile -ne 'Star Y360 non-RAW MFX' -or $manifest.Target -ne 'Windows 11 x64 26100' -or
    $manifest.Files -isnot [array] -or $manifest.Files.Count -ne 5) {
    throw 'Verification.json 与预期的 Star Y360 构建清单不一致。'
}
$recorded = @{}
foreach ($row in $manifest.Files) {
    if ($row.Path -isnot [string] -or $row.SHA256 -isnot [string] -or
        $row.SHA256 -notmatch '^[a-f0-9]{64}$' -or $recorded.ContainsKey($row.Path)) {
        throw 'Verification.json 存在非法或重复的文件记录。'
    }
    # Paths from this unsigned build receipt are keys only, never opened.
    $recorded[$row.Path] = $row.SHA256
}

$packages = foreach ($kind in @('extension','component')) {
    $inf = $scope[$kind].file
    $cat = [IO.Path]::ChangeExtension($inf,'.cat')
    $members = @($inf)
    if ($kind -eq 'component') { $members += 'lilt_capture_mfx_2.dll' }
    $dir = Join-Path $root $kind
    Assert-LiltPackageDirectory $dir @() ($members + $cat)
    # Signing changes the CAT bytes. Only member hashes must match the receipt.
    if (-not $recorded.ContainsKey("$kind\$cat")) { throw "清单没有记录 $kind\$cat。" }
    foreach ($member in $members) {
        $hash = (Get-FileHash -LiteralPath "$dir\$member" -Algorithm SHA256).Hash
        if ($member -eq $inf -and $hash -ne $scope[$kind].sha) {
            throw "$inf 与已审核的硬件匹配、麦克风节点和效果注册配置不一致。"
        }
        if ($hash -ne $recorded["$kind\$member"]) { throw "$member 与构建清单的 SHA-256 不一致。" }
    }
    $path = Join-Path $dir $cat
    $signature = Get-AuthenticodeSignature -LiteralPath $path
    [pscustomobject]@{ Catalog=$path; Directory=$dir; Members=$members; Signature=$signature }
}
$failures = @(foreach ($package in $packages) {
    $name = [IO.Path]::GetFileName($package.Catalog)
    $sig = $package.Signature
    if ($sig.Status -eq 'NotSigned') { "$name 未签名（NotSigned）" }
    elseif ($sig.Status -ne 'Valid' -or $null -eq $sig.SignerCertificate) {
        "$name 未通过本机信任验证（$($sig.Status)）。$($sig.StatusMessage)"
    }
})
if ($failures.Count) { throw "拒绝候选包。$($failures -join '。')。" }

# Resolve only the installed SDK tool. Never search PATH or the candidate tree.
$sdk = Join-Path ([Environment]::GetFolderPath('ProgramFilesX86')) 'Windows Kits\10\bin'
$tool = Join-Path $sdk '10.0.26100.0\x64\signtool.exe'
if (-not (Test-Path -LiteralPath $tool -PathType Leaf)) { throw "找不到 Windows SDK 的 SignTool。$tool" }
$publisher = Get-AuthenticodeSignature -LiteralPath $tool
if ($publisher.Status -ne 'Valid' -or $publisher.SignerCertificate.Subject -notlike 'CN=Microsoft Corporation, O=Microsoft Corporation,*') {
    throw "无法验证 SignTool 的微软签名。$tool"
}
$results = foreach ($package in $packages) {
    $cat = $package.Catalog
    Invoke-LiltSignatureCheck $tool $cat @('/pa',$cat)
    foreach ($member in $package.Members) {
        # Explicit /c, no /a or /pa fallback. Use the Windows Driver policy.
        $file = Join-Path $package.Directory $member
        Invoke-LiltSignatureCheck $tool "$member 在 $([IO.Path]::GetFileName($cat)) 中的成员资格" @('/o','2:10.0.26100','/c',$cat,$file)
    }
    [pscustomobject]@{
        Catalog=[IO.Path]::GetFileName($cat); Members=$package.Members
        Signer=$package.Signature.SignerCertificate.Subject
        Thumbprint=$package.Signature.SignerCertificate.Thumbprint
        SHA256=(Get-FileHash -LiteralPath $cat -Algorithm SHA256).Hash
    }
}
[pscustomobject]@{
    Folder=$root; Verified=$true; Catalogs=$results; Platform='2:10.0.26100'
    Installed=$false; InstallAuthorized=$false
}
