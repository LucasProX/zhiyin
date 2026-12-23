#Requires -Version 7.0
# Build from the same verified allow-list as the MSI, never a recursive copy of the workspace.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Work,[Parameter(Mandatory)][object[]]$Files,[Parameter(Mandatory)][string]$Version)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$project=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..\..')).Path
$target=Join-Path $project 'target'
$dest=Join-Path $target 'direct-payload'
foreach($folder in @($target,$dest)){
    $item=New-Item -ItemType Directory -Force -Path $folder
    if($item.Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Unexpected link at $folder"}
}
if($Version -notmatch '^\d+\.\d+\.\d+$' -or $Files[0].Relative -cne 'zhiyin.exe'){throw 'Invalid direct bundle header.'}
$payload=Join-Path $Work 'payload.deflate'
$index=Join-Path $Work 'payload.tsv'
$rows=[Collections.Generic.List[string]]::new()
Write-Host "Preparing standalone zhiyin.exe from $($Files.Count) verified files."
$out=[IO.File]::Open($payload,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
try{
    foreach($file in $Files){
        $path=Join-Path $Work $file.Id
        $inputFile=[IO.File]::OpenRead($path)
        try{
            $hash=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($inputFile))
            if($hash -cne $file.Hash -or $inputFile.Length -ne $file.Length){throw "Payload changed at $($file.Relative)"}
            $inputFile.Position=0
            $offset=$out.Position
            $z=[IO.Compression.DeflateStream]::new($out,[IO.Compression.CompressionLevel]::Optimal,$true)
            try{ $inputFile.CopyTo($z,262144) } finally { $z.Dispose() }
            $length=$out.Position-$offset
            $rows.Add((@($file.Hash,$file.Length,$length,$file.Relative) -join [char]9))
        }finally{$inputFile.Dispose()}
    }
    $total=$out.Position
}finally{$out.Dispose()}
$header=@('ZHIYIN1',$Version,$total,(Get-FileHash -LiteralPath $payload).Hash) -join [char]9
[IO.File]::WriteAllLines($index,(@($header)+$rows.ToArray()),[Text.UTF8Encoding]::new($false))
foreach($name in 'payload.deflate','payload.tsv'){
    $path=Join-Path $dest $name
    if((Test-Path -LiteralPath $path) -and ((Get-Item -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint)){throw "Unexpected link at $path"}
    [IO.File]::Move((Join-Path $Work $name),$path,$true)
}
Write-Host "Packed $total bytes. Target folder: $dest"
