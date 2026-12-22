#Requires -Version 7.0
# Per-user Windows x64 MSI. Never downloads, signs, installs, starts
# the GUI, provisions a microphone, or reads Lilt's user data directory.
[CmdletBinding()]
param(
    [ValidateSet('verification','adaptive','distribution')][string]$Source='verification',
    [string]$RedistFolder,
    [switch]$PublicPreview,
    [switch]$CheckAdminImage,
    [switch]$Quick
)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
Set-StrictMode -Version Latest
if(!$IsWindows -or ![Environment]::Is64BitProcess){throw 'Use 64-bit PowerShell 7 on Windows.'}
$project=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$installer=Join-Path $PSScriptRoot 'installer'
$local=Join-Path $project '.local'
$work=Join-Path $local ('offline-msi-'+[guid]::NewGuid().ToString('N'))
$packageDir=Join-Path $local 'offline'
if($PublicPreview){
    if($Source -ne 'distribution' -or $Quick){throw 'A public preview requires an audited distribution build and full package checks.'}
    $packageDir=Join-Path $project 'dist\windows'
}
$appName=if($Source -eq 'distribution'){'zhiyin'}else{'Lilt'}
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
    try{
        if($PublicPreview){
            # Supply the same verified optional packs a user can fetch in-app.
            # Keep these fixtures outside the MSI and away from the user's data.
            $env:LOCALAPPDATA=New-LiltOfflineFolder (Join-Path $work 'fixture-user')
            $packs=New-LiltOfflineFolder (Join-Path $env:LOCALAPPDATA 'Lilt\packs')
            $engine=New-LiltOfflineFolder (Join-Path $packs 'ctranslate2-4.6.0-cp312')
            foreach($name in @('_ext.cp312-win_amd64.pyd','ctranslate2.dll','cudnn64_9.dll','libiomp5md.dll')){
                Copy-Item -LiteralPath (Join-Path $project "engine\languages\runtime\$name") -Destination $engine
            }
            Copy-Item -LiteralPath (Join-Path $project 'engine\languages\voices') -Destination (Join-Path $packs 'es-davefx-v1') -Recurse
        }
        $lang=Get-LiltOfflineReport $app @('--check-languages')
    }finally{$env:LOCALAPPDATA=$userData}
    if(!$lang.offline -or $lang.captureStarted -or $lang.playbackStarted -or $lang.cases.Count -ne 2 -or
       $lang.cases[0].to -ne 'es' -or $lang.cases[1].to -ne 'zh'){throw 'Spanish voice package check failed.'}
    Write-Host 'Offline Mandarin and Spanish speech verified in both directions.'
    if($Quick){return}
    $inventory=Get-LiltOfflineReport $app @('--check-inputs')
    $helper=Get-LiltOfflineReport (Join-Path $Folder "$appName.DeviceHost.exe") @('--inventory')
    $checker=Get-LiltOfflineReport (Join-Path $Folder "$appName.Compatibility.exe") @('--report')
    if(!$inventory.enginePresent -or $inventory.defaultsChanged -or $inventory.captureStarted -or
        $inventory.graphVerified -or $inventory.adapter.trusted -or $helper.canInstall -or
        !$helper.inventoryOnly -or $helper.captureStarted -or !$checker.inventoryOnly -or
        $checker.error -or $checker.captureStarted -or $checker.installAttempted -or
        $inventory.adapter.devices.Count -ne $helper.devices.Count){
        throw 'The unpacked desktop, inventory and checker must agree without touching any devices.'
    }
    $voice=Get-LiltOfflineReport $app @('--check-speech','--synthetic-personal')
    if(!$voice.offline -or $voice.captureStarted -or $voice.syntheticVoice -cne 'matched' -or $voice.englishMs -lt 500){
        throw 'Bundled Whisper + Pocket TTS failed the synthetic speech check.'
    }
    $profile=Get-LiltOfflineReport $app @('--check-voice-profile')
    if(!$profile.storageRoundtrip -or !$profile.syntheticReference -or $profile.captureStarted -or $profile.playbackStarted -or
        !$profile.auditionVerified -or $profile.cases[0].selected.source -ne 'personal'){
        throw 'The offline package could not reload and synthesize its encrypted synthetic sample.'
    }
    Write-Host 'Offline image verified encrypted profile, English preview and saved-voice playback selection.'
    $terms=Get-LiltOfflineReport $app @('--check-game-voice')
    if(!$terms.synthetic -or $terms.captureStarted -or !$terms.cases[0].matched){throw 'Bundled SenseVoice check failed.'}
    Write-Host "Unpacked offline checks passed. Matched audio $($voice.englishMs) ms. No microphone capture."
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
function Get-LiltRuntimeDirectory {
    if($RedistFolder){return (Resolve-Path -LiteralPath $RedistFolder).Path}
    # Use the cached x64 VC redistributable as source, never System32.
    $cabHash='FDC1722B704BDD0AA487F00A830BEBD8AC698E2406099B424BFB5C873DC39E22'
    $cab=Get-ChildItem -Path (Join-Path $env:ProgramData 'Package Cache\*\packages\vcRuntimeMinimum_amd64\cab1.cab') -File -ErrorAction SilentlyContinue |
        Where-Object {(Get-FileHash -LiteralPath $_.FullName).Hash -ceq $cabHash} | Select-Object -First 1
    if(!$cab){throw 'Provide a local x64 Visual C++ redistributable directory with -RedistFolder. No downloads are performed.'}
    $runtime=New-LiltOfflineFolder (Join-Path $work 'redist')
    & (Join-Path $system 'expand.exe') $cab.FullName '-F:*.dll_amd64' $runtime | Out-Null
    foreach($name in $runtimeFiles){Copy-Item -LiteralPath (Join-Path $runtime ($name+'_amd64')) -Destination (Join-Path $runtime $name)}
    $runtime
}
function Add-LiltRuntimes {
    $runtimeFiles=@('vcruntime140.dll','vcruntime140_1.dll','msvcp140.dll','msvcp140_1.dll','vcomp140.dll')
    $runtimeDir=Get-LiltRuntimeDirectory
    foreach($name in $runtimeFiles){
        $path=Join-Path $runtimeDir $name
        $signature=Get-AuthenticodeSignature -LiteralPath $path
        if($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(^|, )O=Microsoft Corporation(,|$)'){
            throw "A Microsoft-signed x64 Visual C++ runtime is required for $name"
        }
        $bytes=[IO.File]::ReadAllBytes($path)
        $pe=[BitConverter]::ToInt32($bytes,60)
        if([BitConverter]::ToUInt16($bytes,$pe+4) -ne 0x8664){throw "Expected a Windows x64 runtime $name"}
        $hash=(Get-FileHash -LiteralPath $path).Hash
        # Whisper is a separate process. LoadLibraryEx for Pocket TTS searches
        # the module's own directory and System32, not the working directory.
        foreach($prefix in @('','engine\','engine\personal\','engine\languages\runtime\')){
            if($prefix -eq 'engine\languages\runtime\' -and $name -notin @('msvcp140.dll','msvcp140_1.dll')){continue}
            if($name -eq 'vcomp140.dll' -and $prefix -ne 'engine\'){continue}
            Add-LiltOfflineFile $path ($prefix+$name) $hash
        }
    }
}
function Write-LiltNotices {
    $env:Path="$Home\.cargo\bin;$env:Path"
    # The existing notice writer uses the pilot target. Prove that its set
    # of runtime crates is identical, and stop if a future feature diverges.
    $cargoFlags=@('--locked','--offline','--target','x86_64-pc-windows-msvc','--edges','normal','--prefix','none','--format','{p}')
    $pilot=@(& cargo tree @cargoFlags --features star-pilot | Sort-Object -Unique)
    $adaptive=@(& cargo tree @cargoFlags --features universal | Sort-Object -Unique)
    if(Compare-Object $pilot $adaptive){throw 'The adaptive build needs updated Rust dependencies in its notice generator.'}
    & (Join-Path $PSScriptRoot 'write-rust-notices.ps1') -Folder $work -Pilot
    Add-LiltOfflineFile (Join-Path $work 'ThirdPartyNotices.txt') 'ThirdPartyNotices.txt'
    foreach($name in @('LICENSE','LICENSE-PERSONAL.md','LICENSE-SPEECH.txt','notes\SpanishTranslation.md','notes\SpanishVoices.md','notes\licenses\FunASR-MODEL-LICENSE.txt',
        'notes\licenses\ONNX-Runtime-MIT.txt','notes\licenses\ONNX-Runtime-Notices.txt',
        'notes\licenses\PocketTTS-CC-BY-4.0.txt','notes\licenses\Sherpa-ONNX-Apache-2.0.txt')){
        Add-LiltOfflineFile (Join-Path $project $name) $name
    }
    $intro=if($PublicPreview){'Preview.txt'}else{'Offline.txt'}
    Add-LiltOfflineFile (Join-Path $installer $intro) 'zhiyin.txt'
}
function New-LiltCabinet {
    $ddf=@('.OPTION EXPLICIT','.Set CabinetNameTemplate=engine.cab','.Set Cabinet=ON','.Set Compress=ON',
        '.Set CompressionType=MSZIP','.Set MaxDiskSize=0','.Set MaxCabinetSize=0',
        '.Set MaxDiskFileCount=0','.Set DiskDirectoryTemplate=.','.Set RptFileName=summary.txt','.Set InfFileName=engine.inf')
    if($Quick){$ddf[3]='.Set Compress=OFF'}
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
    $null=New-LiltOfflineFolder $local
    $null=New-LiltOfflineFolder $packageDir
    $null=New-LiltOfflineFolder $work
    $files=[Collections.Generic.List[object]]::new()
    $fileNames=[Collections.Generic.List[string]]::new()
    foreach($name in @("$appName.exe","$appName.DeviceHost.exe","$appName.Compatibility.exe")){
        Add-LiltOfflineFile (Join-Path $bin $name) $name
    }
    foreach($line in Get-Content -LiteralPath (Join-Path $installer 'Engine.sha256')){
        if($line -cnotmatch '^([A-F0-9]{64})  (engine\\[A-Za-z0-9.\\_-]+)$'){throw 'Invalid engine manifest.'}
        $relative=$Matches[2]
        $hash=$Matches[1]
        if($PublicPreview -and ($relative.StartsWith('engine\languages\voices\') -or
            $relative -match '^engine\\languages\\runtime\\(?:_ext\..+|ctranslate2\.dll|cudnn64_9\.dll|libiomp5md\.dll|vcruntime140(?:_1)?\.dll)$')){continue}
        Add-LiltOfflineFile (Join-Path $project $relative) $relative $hash
    }
    if(!$PublicPreview){Add-LiltRuntimes}
    Write-LiltNotices
    $version=(Select-String -LiteralPath 'Cargo.toml' -Pattern '^version = "(\d+\.\d+\.\d+)"$'|Select-Object -First 1).Matches[0].Groups[1].Value
    $productCode=[guid]::NewGuid().ToString('B').ToUpperInvariant()
    $fileName=if($PublicPreview){"zhiyin-$version-windows-x64.msi"}else{"zhiyin-$version-Offline-x64.msi"}
    $msi=Join-Path $work $fileName
    if(!('Lilt.Build.OfflineMsi' -as [type])){Add-Type -Path (Join-Path $installer 'OfflineMsi.cs')}
    $db=[Lilt.Build.OfflineMsi]::new($msi,$true)
    try{
        & (Join-Path $installer 'New-OfflineTables.ps1') -Database $db -Work $work -Version $version -ProductCode $productCode -Files $files.ToArray()
        Write-Host "Compressing $($files.Count) files. Whisper, Pocket TTS, SenseVoice and CPU libraries are local."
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
