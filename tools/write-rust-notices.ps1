# Called from the project root by both distributions.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Folder,[switch]$Pilot,[switch]$Distribution,[switch]$Launcher)
$ErrorActionPreference='Stop'
if($Pilot -and $Distribution){throw 'Select only the features used to build this binary.'}
$flags=if($Distribution){@('--features','distribution','--offline')}elseif($Pilot){@('--features','star-pilot','--offline')}else{@()}
Copy-Item -LiteralPath (Join-Path $PSScriptRoot '..\LICENSE') -Destination $Folder -Force
$notices = Join-Path $folder 'ThirdPartyNotices.txt'
if($Launcher){
    $flags=@('--manifest-path',(Join-Path $PSScriptRoot 'launcher\Cargo.toml'),'--offline')
    $notices=Join-Path $folder 'LauncherNotices.txt'
}
$runtimeIds = (& cargo tree @flags --locked --target x86_64-pc-windows-msvc --edges normal --prefix none --format '{p}' | ForEach-Object {$_ -replace ' \(\*\)$',''} | Sort-Object -Unique)
if ($LASTEXITCODE -ne 0) {throw 'Could not enumerate dependencies'}
$meta = & cargo metadata @flags --locked --filter-platform x86_64-pc-windows-msvc --format-version 1 | ConvertFrom-Json -Depth 90
if ($LASTEXITCODE -ne 0) {throw 'Could not read dependency notices'}
$content = [Text.StringBuilder]::new()
$rootName=if($Launcher){'zhiyin-launcher'}else{'lilt'}
$version=($meta.packages | Where-Object name -eq $rootName | Select-Object -First 1).version
[void]$content.AppendLine("zhiyin $version · Rust components and licenses")
foreach ($pkg in $meta.packages | Sort-Object name,version) {
    $id = "$($pkg.name) v$($pkg.version)"
    if ($pkg.name -in @('lilt','lilt-endpoint-core','zhiyin-launcher') -or $id -notin $runtimeIds) {continue}
    [void]$content.AppendLine("`r`n============================================================")
    [void]$content.AppendLine("$id   $($pkg.license)")
    [void]$content.AppendLine("https://crates.io/crates/$($pkg.name)/$($pkg.version)")
    $base = Split-Path -Parent $pkg.manifest_path
    foreach ($doc in Get-ChildItem -LiteralPath $base -File | Where-Object { $_.Name -match '^(LICENSE|NOTICE|COPYING|LICENCE)(\.|-|_|$)' -and $_.Extension -ne '.spdx' }) {
        [void]$content.AppendLine([IO.File]::ReadAllText($doc.FullName))
    }
}
[IO.File]::WriteAllText($notices, $content.ToString())
