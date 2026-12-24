#Requires -Version 7.0
# Standalone Windows x64 EXE or per-user MSI. Never downloads, signs, installs, starts
# the GUI, provisions a microphone, or reads Lilt's user data directory.
[CmdletBinding()]
param(
    [ValidateSet('Exe','Msi','Payload')][string]$Format='Msi',
    [ValidateSet('distribution')][string]$Source='distribution',
    [switch]$PublicPreview=$true,
    [switch]$CheckAdminImage=$true
)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
Set-StrictMode -Version Latest
if(!$IsWindows -or ![Environment]::Is64BitProcess){throw 'Use 64-bit PowerShell 7 on Windows.'}
$project=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$installer=Join-Path $PSScriptRoot 'installer'
$local=Join-Path $project '.local'
$work=Join-Path $local ('offline-msi-'+[guid]::NewGuid().ToString('N'))
if(!$PublicPreview){throw 'Only the virtual microphone client is distributed.'}
$packageDir=Join-Path $project 'dist\windows'
$appName='zhiyin'
$bin=Join-Path $project "target\$Source"
$system=[Environment]::SystemDirectory
$oldPath=$env:Path
function New-LiltOfflineFolder([string]$Path){
    $folder=New-Item -ItemType Directory -Path $Path -Force
    if ($folder.Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Unexpected link at $Path"}
    $folder.FullName
}
function Assert-LiltHash([string]$Path,[string]$Hash){
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -cne $Hash){throw "Checksum mismatch at $Path"}
}
function Get-LiltOfflineReport([string]$App,[string[]]$Arguments){
    $value=(& $App @Arguments | Out-String).Trim()
    if($LASTEXITCODE -ne 0 -or !$value){throw "Failed to run $App $Arguments"}
    $value | ConvertFrom-Json
}
function Test-LiltOfflineImage([string]$Folder,[object[]]$Entries){
    if(@(Get-ChildItem -LiteralPath $Folder -Recurse -File -Force).Count -ne $Entries.Count){throw 'Unexpected payload files.'}
    foreach($entry in $Entries){Assert-LiltHash (Join-Path $Folder $entry.Relative) $entry.Hash}
    $app=Join-Path $Folder "$appName.exe"
    $userData=$env:LOCALAPPDATA
    try {
        # Keep every diagnostic isolated from the user's preferences,
        # downloaded models and encrypted voice sample.
        $env:LOCALAPPDATA=New-LiltOfflineFolder (Join-Path $work 'fixture-user')
        $route=Get-LiltOfflineReport $app @('--check-virtual')
        if($route.virtualOnly -ne $true -or $route.enginePresent -ne $true -or
           $route.captureStarted -ne $false -or $route.defaultsChanged -ne $false -or
           $route.cableAvailable -isnot [bool]){
            throw 'The package must support virtual routing without capturing audio or changing defaults.'
        }
        $catalog=Get-LiltOfflineReport $app @('--check-catalog')
        $nInputs=@($catalog | Where-Object input).Count
        $nOutputs=@($catalog | Where-Object output).Count
        $nPersonal=@($catalog | Where-Object personal).Count
        if($nInputs -ne 99 -or $nOutputs -ne 43 -or $nPersonal -ne 7){
            throw "Unexpected language catalog ($nInputs, $nOutputs, $nPersonal)."
        }
        Write-Host "Verified virtual-only routing and language catalog. Cable available = $($route.cableAvailable)."
        if($route.recognitionReady -ne $false -or $route.defaultDownloadBytes -ne 190970585){
            throw 'A clean install must request the shared recognition model only for English.'
        }
        Write-Host 'Verified a model-free first run with no microphone capture or automatic downloads.'
    }finally{$env:LOCALAPPDATA=$userData}
}
function Add-LiltOfflineFile([string]$Path,[string]$Relative,[string]$Expected){
    if($Relative -notmatch '^(?:[a-zA-Z0-9_-]+\\)*[a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_-]+)*$' -or
        $Relative -match '\.(?:sys|cat|inf|pfx|cer|wav|pdb)$' -or $Relative -in $fileNames){throw "Invalid payload name $Relative"}
    $item=Get-Item -LiteralPath $Path
    if($item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or !$item.Length){throw "Invalid source $Path"}
    $seq=$files.Count+1
    $id='F{0:D5}' -f $seq
    $stage=Join-Path $work $id
    Copy-Item -LiteralPath $item.FullName -Destination $stage
    $actual=(Get-FileHash -LiteralPath $stage).Hash
    if($Expected -and $actual -cne $Expected){throw "Unverified file $Relative"}
    $files.Add([pscustomobject]@{Id=$id;Sequence=$seq;Relative=$Relative;Length=$item.Length;Hash=$actual})
    $fileNames.Add($Relative)
}
function Write-LiltNotices {
    $env:Path="$Home\.cargo\bin;$env:Path"
    & (Join-Path $PSScriptRoot 'write-rust-notices.ps1') -Folder $work -Distribution
    Add-LiltOfflineFile (Join-Path $work 'ThirdPartyNotices.txt') 'ThirdPartyNotices.txt'
    foreach($name in @('LICENSE','LICENSE-PERSONAL.md','LICENSE-SPEECH.txt','notes\SpanishTranslation.md','notes\SpanishVoices.md','notes\licenses\FunASR-MODEL-LICENSE.txt',
        'notes\licenses\ONNX-Runtime-MIT.txt','notes\licenses\ONNX-Runtime-Notices.txt',
        'notes\licenses\PocketTTS-CC-BY-4.0.txt','notes\licenses\Sherpa-ONNX-Apache-2.0.txt')){
        Add-LiltOfflineFile (Join-Path $project $name) $name
    }
    if($Format -ne 'Msi'){
        Add-LiltOfflineFile (Join-Path $installer 'Direct.txt') 'zhiyin.txt'
        & (Join-Path $PSScriptRoot 'write-rust-notices.ps1') -Folder $work -Launcher
        Add-LiltOfflineFile (Join-Path $work 'LauncherNotices.txt') 'LauncherNotices.txt'
    }else{
        Add-LiltOfflineFile (Join-Path $installer 'Preview.txt') 'zhiyin.txt'
    }
}
function New-LiltCabinet {
    $ddf=@('.OPTION EXPLICIT','.Set CabinetNameTemplate=engine.cab','.Set Cabinet=ON','.Set Compress=ON',
        '.Set CompressionType=MSZIP','.Set MaxDiskSize=0','.Set MaxCabinetSize=0',
        '.Set MaxDiskFileCount=0','.Set DiskDirectoryTemplate=.','.Set RptFileName=summary.txt','.Set InfFileName=engine.inf')
    $ddf+=$files.Id
    $ddf|Set-Content -LiteralPath (Join-Path $work 'engine.ddf') -Encoding ascii
    Push-Location -LiteralPath $work
    try {
        & (Join-Path $system 'makecab.exe') /V0 /F engine.ddf | Out-Null
        if(!(Test-Path -LiteralPath 'engine.cab' -PathType Leaf)){throw 'No cabinet generated.'}
    }finally{Pop-Location}
}
Push-Location -LiteralPath $project
try {
    # Reject previous builds before spending time compressing the client.
    $entry=Join-Path $bin "$appName.exe"
    $stamp=Join-Path $project 'target\dist-build\virtual-client.sha256'
    if(!(Test-Path -LiteralPath $stamp -PathType Leaf)){
        throw 'Rebuild the virtual microphone client with build-distribution.ps1.'
    }
    $clientHash=[IO.File]::ReadAllText($stamp).Trim()
    Assert-LiltHash $entry $clientHash
    $null=New-LiltOfflineFolder $local
    $null=New-LiltOfflineFolder $packageDir
    $null=New-LiltOfflineFolder $work
    $files=[Collections.Generic.List[object]]::new()
    $fileNames=[Collections.Generic.List[string]]::new()
    Add-LiltOfflineFile $entry "$appName.exe" $clientHash
    foreach($line in Get-Content -LiteralPath (Join-Path $installer 'Engine.sha256')){
        if($line -cnotmatch '^([A-F0-9]{64})  (engine\\[A-Za-z0-9.\\_-]+)$'){throw 'Invalid engine manifest.'}
        $relative=$Matches[2]
        $hash=$Matches[1]
        # Explicitly allow runtimes and notices. Models and language-specific
        # data live outside the application's update and uninstall paths.
        $runtime=$relative -match '^engine\\(?:[^\\]+\.dll|whisper-cli\.exe|LICENSE-SPEECH\.txt|personal\\[^\\]+\.dll|languages\\runtime\\.+|languages\\translation\\(?:Argos-MIT\.txt|NOTICE\.md|OPUS-MT-CC-BY-4\.0\.txt))$'
        if(!$runtime -or
            $relative -match '^engine\\languages\\runtime\\(?:_ext\..+|ctranslate2\.dll|cudnn64_9\.dll|libiomp5md\.dll|vcruntime140(?:_1)?\.dll)$'){continue}
        Add-LiltOfflineFile (Join-Path $project $relative) $relative $hash
    }
    Write-LiltNotices
    if(@($fileNames | Where-Object {$_ -match '(?i)\.(onnx|bin|model|safetensors|gguf)(\.|$)|\\(?:vocab|token_scores)\.json$|\\tokens\.txt$'}).Count){
        throw 'A model or tokenizer entered the runtime-only payload.'
    }
    $version=(Select-String -LiteralPath 'Cargo.toml' -Pattern '^version = "(\d+\.\d+\.\d+)"$'|Select-Object -First 1).Matches[0].Groups[1].Value
    if($Format -ne 'Msi'){
        & (Join-Path $installer 'New-DirectBundle.ps1') -Work $work -Files $files.ToArray() -Version $version
        if($Format -eq 'Exe'){& (Join-Path $PSScriptRoot 'build-launcher.ps1')}
        return
    }
    $productCode=[guid]::NewGuid().ToString('B').ToUpperInvariant()
    $fileName="zhiyin-$version-windows-x64.msi"
    $msi=Join-Path $work $fileName
    if(!('Lilt.Build.OfflineMsi' -as [type])){Add-Type -Path (Join-Path $installer 'OfflineMsi.cs')}
    $db=[Lilt.Build.OfflineMsi]::new($msi,$true)
    try{
        & (Join-Path $installer 'New-OfflineTables.ps1') -Database $db -Work $work -Version $version -ProductCode $productCode -Files $files.ToArray()
        Write-Host "Compressing $($files.Count) files. Client and CPU runtimes only. Models download on demand."
        New-LiltCabinet
        $db.Save((Join-Path $work 'engine.cab'))
    }finally{$db.Dispose()}
    $image=New-LiltOfflineFolder (Join-Path $work 'image')
    if($CheckAdminImage){
        # /a only expands an administrative image. The AdminExecuteSequence
        # has no RegisterProduct, registry, launch or shortcut actions.
        if([Lilt.Build.OfflineMsi]::MsiQueryProductState($productCode) -ne -1){throw 'Unexpected existing product.'}
        $log=Join-Path $work 'admin.log'
        $arguments='/a "{0}" /qn /norestart TARGETDIR="{1}" /L*v "{2}"' -f $msi,$image,$log
        $process=Start-Process -FilePath (Join-Path $system 'msiexec.exe') -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
        if($process.ExitCode -ne 0){throw "Administrative image error $($process.ExitCode) at $log"}
        if([Lilt.Build.OfflineMsi]::MsiQueryProductState($productCode) -ne -1){throw 'Unexpected product registration.'}
        $appFolder=Join-Path $image 'Programs\zhiyin'
    }else{
        $cab=Join-Path $image 'extracted.cab'
        $reader=[Lilt.Build.OfflineMsi]::new($msi,$false)
        try{$reader.ExtractCabinet($cab)}finally{$reader.Dispose()}
        Assert-LiltHash $cab (Get-FileHash -LiteralPath (Join-Path $work 'engine.cab')).Hash
        & (Join-Path $system 'expand.exe') $cab '-F:*' $image | Out-Null
        $appFolder=New-LiltOfflineFolder (Join-Path $image 'Programs\zhiyin')
        foreach($file in $files){
            $path=Join-Path $appFolder $file.Relative
            $null=New-LiltOfflineFolder (Split-Path -Parent $path)
            [IO.File]::Move((Join-Path $image $file.Id),$path)
        }
    }
    Test-LiltOfflineImage $appFolder $files.ToArray()
    $result=Join-Path $packageDir ([IO.Path]::GetFileName($msi))
    if((Test-Path -LiteralPath $result) -and ((Get-Item -LiteralPath $result).Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Refusing to replace a linked MSI.'}
    $digest=(Get-FileHash -LiteralPath $msi).Hash
    [IO.File]::Move($msi,$result,$true)
    Assert-LiltHash $result $digest
    $checksumFile=$result+'.sha256'
    if((Test-Path -LiteralPath $checksumFile) -and ((Get-Item -LiteralPath $checksumFile).Attributes -band [IO.FileAttributes]::ReparsePoint)){
        throw 'Refusing to replace a linked checksum.'
    }
    [IO.File]::WriteAllText($checksumFile,($digest.ToLowerInvariant()+'  '+$fileName+[Environment]::NewLine),[Text.Encoding]::ASCII)
    $total=($files | Measure-Object -Property Length -Sum).Sum
    $personal=($files | Where-Object {$_.Relative -match '^engine\\personal\\[^\\]+$'} | Measure-Object -Property Length -Sum).Sum
    [pscustomobject]@{Installer=$result;Sha256=$digest;Bytes=(Get-Item -LiteralPath $result).Length;UnpackedBytes=$total;
        PersonalBytes=$personal;Files=$files.Count;AdminImage=[bool]$CheckAdminImage;Source=$Source;AppSha256=$files[0].Hash}
}finally{
    $env:Path=$oldPath
    Pop-Location
    if(Test-Path -LiteralPath $work){
        $resolved=(Resolve-Path -LiteralPath $work).Path
        if((Split-Path -Parent $resolved) -eq $local -and (Split-Path -Leaf $resolved) -match '^offline-msi-[a-f0-9]{32}$' -and
            -not ((Get-Item -LiteralPath $work).Attributes -band [IO.FileAttributes]::ReparsePoint)){
            $log=Join-Path $work 'admin.log'
            if((Test-Path -LiteralPath $log) -and (Test-Path -LiteralPath $packageDir)){
                Copy-Item -LiteralPath $log -Destination (Join-Path $packageDir 'admin-image.log') -Force
            }
            Remove-Item -LiteralPath $resolved -Recurse -Force
        }
    }
}
