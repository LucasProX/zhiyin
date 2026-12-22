#Requires -Version 7.0
# Maintainer utility. Recreate the catalog from a frozen Argos index, never from user files.
# A refresh needs about 4 GB of downloads. -Extract also stages models for offline QA.
# -Smoke additionally exercises the bundled text worker with a fixed synthetic prompt.
[CmdletBinding()]
param([switch]$Extract,[switch]$Refresh,[switch]$Smoke)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$project = Split-Path -Parent $PSScriptRoot
if($Smoke){$Extract=$true}
$root = (New-Item -ItemType Directory -Force -Path (Join-Path $project '.local\poly-text')).FullName
$out = Join-Path $project 'src\catalog_text.rs'
$revision = 'ff90de60728f7c1338ff6b75974e4c89b2442d22'
$indexHash = 'A65AE909A97DDC89A01CBF0596932DC6415DF9815A11D85FE8240B367926B7B0'
$index = Join-Path $root 'upstream.json'
$curl = Join-Path ([Environment]::SystemDirectory) 'curl.exe'
if(!(Test-Path -LiteralPath $index)){
    & $curl --disable --silent --fail --show-error --location --proto '=https' --proto-redir '=https' --max-filesize 1048576 --output $index --url "https://raw.githubusercontent.com/argosopentech/argospm-index/$revision/index.json"
    if($LASTEXITCODE){throw 'Could not fetch translation catalog.'}
}
if((Get-FileHash -LiteralPath $index).Hash -cne $indexHash){throw 'Unexpected index revision.'}
$entries = @(Get-Content -LiteralPath $index -Raw | ConvertFrom-Json | Where-Object {
    $_.from_code -ceq 'en' -and $_.to_code -cnotin 'zh','es','ru','en'
} | Sort-Object to_code)
$current = if(Test-Path -LiteralPath $out){[IO.File]::ReadAllText($out)}else{''}
if(!$Refresh -and !$current){throw 'First generation requires -Refresh. Review all new pins before publishing.'}
$rows = @($entries | ForEach-Object -Parallel {
    $ErrorActionPreference = 'Stop'
    $entry = $_
    $lang = if($entry.to_code -ceq 'nb'){'no'}else{$entry.to_code}
    $version = $entry.package_version
    $url = $entry.links[0]
    if($lang -cnotmatch '^[a-z]{2}$' -or $version -cnotmatch '^\d+(\.\d+)+$' -or
       $url -cnotmatch '^https://argos-net\.com/v1/translate-en_[a-z]{2}-[\d_]+\.argosmodel$'){throw 'Unexpected model name.'}
    $file = Join-Path $using:root ([IO.Path]::GetFileName($url))
    if(!(Test-Path -LiteralPath $file)){
        $temp = "$file.$([guid]::NewGuid().ToString('N')).part"
        & $using:curl --disable --silent --fail --show-error --location --proto '=https' --proto-redir '=https' --max-filesize 300000000 --retry 2 --connect-timeout 20 --max-time 480 --output $temp --url $url
        if($LASTEXITCODE){throw "Could not fetch $lang"}
        [IO.File]::Move($temp,$file)
    }
    $sha = (Get-FileHash -LiteralPath $file).Hash
    $existing = $using:current
    if(!$using:Refresh -and !$existing.Contains($sha)){throw "Unrecognized archive $lang"}
    $archive = [IO.Compression.ZipFile]::OpenRead($file)
    try {
        $notices = @('README.md','metadata.json')
        $metadata = @($archive.Entries | Where-Object FullName -clike '*/metadata.json')
        if($metadata.Count -ne 1){throw "Invalid metadata $lang"}
        $prefix = $metadata[0].FullName.Split('/')[0]
        if($prefix -cnotmatch '^[a-z0-9_-]+$'){throw "Invalid package root $lang"}
        $reader = [IO.StreamReader]::new($metadata[0].Open())
        try {$m = $reader.ReadToEnd() | ConvertFrom-Json}finally{$reader.Dispose()}
        if($m.from_code -cne 'en' -or $m.to_code -cne $entry.to_code){throw "Language mismatch $lang"}
        $names = @('sentencepiece.model','bpe.model','model/config.json','model/model.bin','model/shared_vocabulary.json','model/shared_vocabulary.txt')
        $found = @($names | Where-Object {$archive.GetEntry("$prefix/$_")})
        if(@($found -like '*.model').Count -ne 1 -or @($found -like 'model/shared_vocabulary.*').Count -ne 1 -or $found -notcontains 'model/model.bin'){throw "Unsupported model $lang"}
        $pins = foreach($name in ($found+$notices)){
            $item = $archive.GetEntry("$prefix/$name")
            if(!$item -or $item.Length -lt 1 -or $item.Length -gt 400000000){throw "Unexpected member $name for $lang"}
            $stream = $item.Open()
            try {$digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($stream))}finally{$stream.Dispose()}
            if($using:Extract){
                $path = Join-Path $using:root "models\$lang\$name"
                [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
                if(!(Test-Path -LiteralPath $path)){
                    [IO.Compression.ZipFileExtensions]::ExtractToFile($item,$path,$false)
                }
                if((Get-FileHash -LiteralPath $path).Hash -cne $digest){throw "Unexpected cached contents for $lang $name"}
            }
            if($name -notin $notices){'            ("'+$name+'", '+$item.Length+', "'+$digest+'"),'}
        }
        $id = 'en-'+$lang+'-'+$version
        $lines = @(
            '        "'+$lang+'" => ("'+$id+'", Archive {'
            '            url: "'+$url+'",'
            '            bytes: '+(Get-Item -LiteralPath $file).Length+','
            '            sha: "'+$sha+'",'
            '            prefix: "'+$prefix+'",'
            '            notices: &["README.md", "metadata.json"],'
            '        }, &['
            $pins
            '        ]),'
        )
        [pscustomobject]@{Code=$lang;Body=$lines}
    }finally{$archive.Dispose()}
} -ThrottleLimit 4)
if($rows.Count -ne $entries.Count -or @($rows.Code | Sort-Object -Unique).Count -ne $entries.Count){throw 'Incomplete or duplicate catalog.'}
$rows = $rows | Sort-Object Code
$contents = @(
    '// Generated by tools/collect-translation-models.ps1. Do not edit the pins manually.'
    '// Argos package index '+$revision+'. The original zh, es and ru archives remain in packs.rs.'
    'const TEXT_CODES: &[&str] = &['
    foreach($code in $rows.Code){'    "'+$code+'",'}
    '];'
    ''
    'fn extra_text(lang: &str) -> Option<(&''static str, Archive, &''static [Pin])> {'
    '    Some(match lang {'
    foreach($row in $rows){$row.Body}
    '        _ => return None,'
    '    })'
    '}'
    ''
) -join [char]10
if($Refresh){
    [IO.File]::WriteAllText($out,$contents,[Text.UTF8Encoding]::new($false))
}elseif($current.Replace(([string][char]13+[char]10),[string][char]10) -cne $contents){throw 'Generated data does not match catalog.'}
Write-Host "Verified $($rows.Count) translation models."
if($Smoke){
    $runtime=Join-Path $project 'engine\languages\runtime'
    $worker=Join-Path $project 'src\translate_local.py'
    $results=@($rows | ForEach-Object -Parallel {
        $lang=$_.Code
        $folder=Join-Path $using:root "models\$lang"
        $prompt='There are two people on the left. I need help.'
        $speech=$prompt | & "$using:runtime\python.exe" -I -S -B -X utf8 $using:worker $lang $folder "$using:runtime\_ext.cp312-win_amd64.pyd"
        if($LASTEXITCODE -or !$speech -or $speech -match '<unk>|@@|▁' -or $speech -notmatch '\p{L}'){
            throw "Text inference failed for $lang"
        }
        [pscustomobject]@{lang=$lang;text=$speech}
    } -ThrottleLimit 3)
    if($results.Count -ne $rows.Count){throw 'Incomplete text inference checks.'}
    $results | Sort-Object lang | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $root 'smoke.json') -Encoding utf8
    Write-Host "Received text from $($results.Count) models. Review translations separately for meaning."
}
