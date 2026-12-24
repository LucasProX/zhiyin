#Requires -Version 7.0
# Build-time preparation for the multilingual Windows x64 package.
# Only resources under engine/languages listed in Engine.sha256 may be installed.
[CmdletBinding()]
param([switch]$VerifyOnly, [switch]$RuntimeOnly)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (!$IsWindows) { throw 'Run with PowerShell 7 on Windows.' }
$project = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$engine = Join-Path $project 'engine'
$base = Join-Path $engine 'languages'
$manifest = Join-Path $PSScriptRoot 'installer\Engine.sha256'
$expected = [ordered]@{}
foreach ($line in Get-Content -LiteralPath $manifest) {
    if ($line -cnotmatch '^([0-9A-F]{64})  engine\\languages\\(.+)$') { continue }
    $name = $Matches[2].Replace('\','/')
    $hash = $Matches[1]
    if ($name -cnotmatch '^(?:[a-zA-Z0-9_-]+/)*[a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_-]+)*$' -or $expected.Contains($name)) {
        throw "Invalid language manifest entry $name"
    }
    $expected.Add($name, $hash)
}
if ($expected.Count -ne 54) { throw 'The engine manifest changed. Review the language sources.' }
if ($RuntimeOnly) {
    foreach ($name in @($expected.Keys)) {
        if ($name -notmatch '^(?:runtime/.+|translation/(?:Argos-MIT\.txt|NOTICE\.md|OPUS-MT-CC-BY-4\.0\.txt))$' -or
            $name -match '^runtime/(?:_ext\..+|ctranslate2\.dll|cudnn64_9\.dll|libiomp5md\.dll|vcruntime140(?:_1)?\.dll)$') {
            $expected.Remove($name)
        }
    }
    if ($expected.Count -ne 15) { throw 'Check the language runtime allowlist.' }
}

function Assert-LiltLanguageFile([string]$Path, [string]$Sha256) {
    $file = Get-Item -LiteralPath $Path -Force
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -cne $Sha256) {
        throw "Unexpected file or SHA-256 mismatch at $Path. Existing files were left untouched."
    }
}
function Test-LiltLanguageDirectory([string]$Path) {
    if (Test-Path -LiteralPath $Path) {
        $dir = Get-Item -LiteralPath $Path -Force
        if (!$dir.PSIsContainer -or ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Unexpected directory link or file at $Path"
        }
    }
}
# Validate all existing files before doing any downloads. Never follow links
# into a different installation, or overwrite an unrecognized resource.
Test-LiltLanguageDirectory $engine
Test-LiltLanguageDirectory $base
$missing = @(
    foreach ($name in $expected.Keys) {
        $path = Join-Path $base $name
        $parent = Split-Path -Parent $path
        while ($parent -ne $base) {
            Test-LiltLanguageDirectory $parent
            $parent = Split-Path -Parent $parent
            if (!$parent) { throw "Unsafe path $name" }
        }
        if (Test-Path -LiteralPath $path) { Assert-LiltLanguageFile $path $expected[$name] }
        else { $name }
    }
)
if (!$missing.Count) { Write-Host "Verified $($expected.Count) multilingual resources."; return }
if ($VerifyOnly) { throw "Missing language resources: $($missing -join ', ')" }

$cache = Join-Path $project '.local\language-sources'
Test-LiltLanguageDirectory (Join-Path $project '.local')
Test-LiltLanguageDirectory $cache
$null = [IO.Directory]::CreateDirectory($cache)
$stage = Join-Path $cache ([guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $stage
$curl = Join-Path ([Environment]::SystemDirectory) 'curl.exe'
$tar = Join-Path ([Environment]::SystemDirectory) 'tar.exe'
function Get-LiltLanguageSource([string]$Url, [string]$Hash) {
    if ($Url -cnotmatch '^https://' -or $Hash -cnotmatch '^[A-F0-9]{64}$') { throw 'Invalid source' }
    $archive = Join-Path $cache $Hash
    if (!(Test-Path -LiteralPath $archive)) {
        $partial = Join-Path $stage ($Hash + '.part')
        Write-Host "Fetching $Url"
        & $curl --disable --fail --location --silent --show-error --proto '=https' --proto-redir '=https' --retry 2 --connect-timeout 20 --max-time 900 --output $partial --url $Url
        if ($LASTEXITCODE) { throw "Download failed for $Url" }
        Assert-LiltLanguageFile $partial $Hash
        [IO.File]::Move($partial, $archive)
    }
    Assert-LiltLanguageFile $archive $Hash
    return $archive
}

# Archive member roots are fixed by the corresponding upstream version.
$sources = @{
    python = @('https://www.python.org/ftp/python/3.12.10/python-3.12.10-embed-amd64.zip', '4ACBED6DD1C744B0376E3B1CF57CE906F9DC9E95E68824584C8099A63025A3C3')
    ct2 = @('https://files.pythonhosted.org/packages/ec/4c/0ecd260233290bee4b2facec4d8e755e57d8781d68f276e1248433993c9f/ctranslate2-4.6.0-cp312-cp312-win_amd64.whl', '511CDF810A5BF6A2CEC735799E5CD47966E63F8F7688FDEE1B97FED621ABDA00')
    sp = @('https://files.pythonhosted.org/packages/2d/81/92df5673c067148c2545b1bfe49adfd775bcc3a169a047f5a0e6575ddaca/sentencepiece-0.2.1-cp312-cp312-win_amd64.whl', '4CDC7C36234FDA305E85C32949C5211FAAF8DD886096C7CEA289DDC12A2D02DE')
    es = @('https://argos-net.com/v1/translate-en_es-1_0.argosmodel', 'D698D0EF87AD70D5D184B7FA6965905BF4368F09A2BB9FFB165A79BAC96AF0C4')
    zh = @('https://argos-net.com/v1/translate-en_zh-1_9.argosmodel', '433E7C4F034D87FBE2353161E05F18646D7999452F801A4E1F0378522B9850AB')
    piper = @('https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/vits-piper-es_ES-davefx-medium-int8.tar.bz2', '8BB8AC1CEFB727CAEC9BD9C6C3185C673C8B42C53BD29BB25D5A7715DAC37125')
}
$licenses = @{
    'runtime/CTranslate2-LICENSE.txt' = 'https://raw.githubusercontent.com/OpenNMT/CTranslate2/v4.6.0/LICENSE'
    'runtime/SentencePiece-LICENSE.txt' = 'https://raw.githubusercontent.com/google/sentencepiece/v0.2.1/LICENSE'
    'translation/Argos-MIT.txt' = 'https://raw.githubusercontent.com/argosopentech/argos-translate/v1.9.6/LICENSE'
    'voices/eSpeak-COPYING.txt' = 'https://raw.githubusercontent.com/espeak-ng/espeak-ng/1.52.0/COPYING'
}
$localNotices = @{
    'translation/OPUS-MT-CC-BY-4.0.txt' = 'notes\licenses\PocketTTS-CC-BY-4.0.txt'
    'translation/NOTICE.md' = 'notes\SpanishTranslation.md'
}
$pocket = 'https://huggingface.co/haex-space/pocket-tts-sherpa-onnx/resolve/d8f5915ed8bd94e1aa3dbd5a219360b3bb966190'
$archives = @{}
try {
    $voice = @($missing | Where-Object { $_.StartsWith('voices/') -and !$licenses.ContainsKey($_) })
    if ($voice.Count) {
        $archive = Get-LiltLanguageSource $sources.piper[0] $sources.piper[1]
        $members = @($voice | ForEach-Object { 'vits-piper-es_ES-davefx-medium-int8/' + $_.Substring(7) })
        $folder = Join-Path $stage 'voices'
        $null = [IO.Directory]::CreateDirectory($folder)
        & $tar -xf $archive -C $folder --strip-components 1 @members
        if ($LASTEXITCODE) { throw 'Cannot extract the required Spanish voice files.' }
    }
    foreach ($name in $missing) {
        $dest = Join-Path $stage $name
        $null = [IO.Directory]::CreateDirectory((Split-Path -Parent $dest))
        if ($localNotices.ContainsKey($name)) {
            $text = [IO.File]::ReadAllText((Join-Path $project $localNotices[$name]))
            [IO.File]::WriteAllText($dest, $text.Replace([string][char]13, ''), [Text.UTF8Encoding]::new($false))
        } elseif ($licenses.ContainsKey($name) -or $name.StartsWith('pocket-es/')) {
            $url = if ($licenses.ContainsKey($name)) { $licenses[$name] }
                elseif ($name -eq 'pocket-es/README.md') { "$pocket/README.md" }
                else { "$pocket/es/" + $name.Substring(10) }
            $source = Get-LiltLanguageSource $url $expected[$name]
            [IO.File]::Copy($source, $dest)
        } elseif (!$name.StartsWith('voices/')) {
            switch -Regex ($name) {
                '^runtime/(sentencepiece/.+)$' { $kind = 'sp'; $member = $Matches[1]; break }
                '^runtime/(_ext\..+|ctranslate2\.dll|cudnn64_9\.dll|libiomp5md\.dll)$' { $kind = 'ct2'; $member = 'ctranslate2/' + $Matches[1]; break }
                '^runtime/(.+)$' { $kind = 'python'; $member = $Matches[1]; break }
                '^translation/es/(.+)$' { $kind = 'es'; $member = 'en_es/' + $Matches[1]; break }
                '^translation/zh/(.+)$' { $kind = 'zh'; $member = 'translate-en_zh-1_9/' + $Matches[1]; break }
                default { throw "No source for $name" }
            }
            if (!$archives.ContainsKey($kind)) {
                $path = Get-LiltLanguageSource $sources[$kind][0] $sources[$kind][1]
                $archives[$kind] = [IO.Compression.ZipFile]::OpenRead($path)
            }
            $entry = $archives[$kind].GetEntry($member)
            if (!$entry) { throw "Missing archive member $member" }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $dest, $false)
        }
        Assert-LiltLanguageFile $dest $expected[$name]
    }
    # Place each file only after the entire missing set has passed verification.
    foreach ($name in $missing) {
        $dest = Join-Path $base $name
        $null = [IO.Directory]::CreateDirectory((Split-Path -Parent $dest))
        [IO.File]::Move((Join-Path $stage $name), $dest)
    }
    Write-Host "Verified $($expected.Count) multilingual resources. Added $($missing.Count) missing files."
} finally {
    foreach ($archive in $archives.Values) { $archive.Dispose() }
    $actual = (Resolve-Path -LiteralPath $stage).Path
    if ($actual -ceq $stage -and (Split-Path -Parent $actual) -ceq $cache -and
        (Split-Path -Leaf $actual) -cmatch '^[a-f0-9]{32}$' -and
        !((Get-Item -LiteralPath $actual).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        Remove-Item -LiteralPath $actual -Recurse -Force
    }
}

