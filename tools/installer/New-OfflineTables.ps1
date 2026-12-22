# Build-only helper. Standard Windows Installer actions only. No executable
# custom action, auto-launch, background service, device or certificate setup.
param(
    [Parameter(Mandatory)]$Database,
    [Parameter(Mandatory)][string]$Work,
    [Parameter(Mandatory)][object[]]$Files,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$ProductCode
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version Latest
$cp=[Text.Encoding]::GetEncoding(936,[Text.EncoderFallback]::ExceptionFallback,[Text.DecoderFallback]::ExceptionFallback)
$newline=[string][char]13+[char]10
$tab=[char]9
function Import-LiltTable([string]$Name,[string]$Fields,[string]$Types,[string]$Key,[string[]]$Rows) {
    $columns=$Fields.Split(' ').Length
    if($Types.Split(' ').Length -ne $columns){throw "Malformed table $Name"}
    $data=@($Fields.Replace(' ',$tab),$Types.Replace(' ',$tab),($Name+$tab+$Key.Replace(' ',$tab)))
    foreach($line in $Rows){
        # A semicolon separates IDT cells. A vertical bar belongs to the
        # Windows Installer short|long filename representation.
        if ($line.Split(';').Length -ne $columns) {throw "Malformed $Name entry $line"}
        $data+=$line.Replace(';',$tab).Replace('%3B',';')
    }
    $path=Join-Path $Work "$Name.idt"
    [IO.File]::WriteAllText($path,($data -join $newline)+$newline,$cp)
    try {$Database.Import($path)} catch {throw "Cannot import $Name table. $_"}
}
function Get-LiltComponentId([string]$Resource) {
    $identity='Lilt.Offline.x64.per-user.v1/'+$Resource.ToLowerInvariant()
    $bytes=[Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($identity))
    $bytes[7]=($bytes[7] -band 0x0f) -bor 0x80
    $bytes[8]=($bytes[8] -band 0x3f) -bor 0x80
    [guid]::new([byte[]]$bytes[0..15]).ToString('B').ToUpperInvariant()
}
$cpPath=Join-Path $Work 'Cp.idt'
[IO.File]::WriteAllText($cpPath,($newline+$newline+'936'+$tab+'_ForceCodepage'+$newline),[Text.Encoding]::ASCII)
$Database.Import($cpPath)
$upgrade='{FC294008-F6B5-44CF-AD68-F88A12BA67DB}'
Import-LiltTable Property 'Property Value' 's72 l0' Property @(
    'ProductName;zhiyin',"ProductCode;$ProductCode","UpgradeCode;$upgrade","ProductVersion;$Version",
    'ProductLanguage;2052','Manufacturer;zhiyin','LIMITUI;1','ARPNOMODIFY;1','INSTALLLEVEL;1',
    'SecureCustomProperties;LILTPREVIOUS%3BLILTNEWER'
)
$folders=@{''='LiltInstall';'engine'='Engine';'engine\personal'='Personal';'engine\personal\mandarin'='Mandarin';'notes'='Notes';'notes\licenses'='Licenses'}
$dirs=@(
    'TARGETDIR;;SourceDir','LocalAppDataFolder;TARGETDIR;.','LiltPrograms;LocalAppDataFolder;Programs',
    'LiltInstall;LiltPrograms;zhiyin','ProgramMenuFolder;TARGETDIR;.',
    'Engine;LiltInstall;engine','Personal;Engine;personal','Mandarin;Personal;mandarin',
    'Notes;LiltInstall;notes','Licenses;Notes;licenses'
)
# Each directory is derived from the pinned package manifest, including
# all nested language model, runtime, and pronunciation subdirectories.
foreach($file in $Files){
    $parent=''
    $path=[IO.Path]::GetDirectoryName($file.Relative)
    if(!$path){continue}
    foreach($name in $path.Split('\')){
        $key=if($parent){"$parent\$name"}else{$name}
        if(!$folders.ContainsKey($key)){
            if(!$key.StartsWith('engine\languages') -or $name -notmatch '^[A-Za-z0-9_-]+$'){throw "Invalid directory $key"}
            $id='LangDir{0:D3}' -f $folders.Count
            $short='LD{0:D4}' -f $folders.Count
            $dirs+="$id;$($folders[$parent]);$short|$name"
            $folders[$key]=$id
        }
        $parent=$key
    }
}
Import-LiltTable Directory 'Directory Directory_Parent DefaultDir' 's72 S72 l255' Directory $dirs
Import-LiltTable Feature 'Feature Feature_Parent Title Description Display Level Directory_ Attributes' 's38 S38 L64 L255 I2 i2 S72 i2' Feature @(
    'Offline;;zhiyin;离线语音翻译与本人音色;1;1;LiltInstall;24'
)
Import-LiltTable Upgrade 'UpgradeCode VersionMin VersionMax Language Attributes Remove ActionProperty' 's38 S20 S20 S255 i4 S255 s72' 'UpgradeCode VersionMin VersionMax Language Attributes' @(
    "$upgrade;;$Version;;512;;LILTPREVIOUS","$upgrade;$Version;;;2;;LILTNEWER"
)
Import-LiltTable LaunchCondition 'Condition Description' 's255 l255' Condition @(
    'Installed OR (VersionNT64 AND NOT ALLUSERS);请使用当前用户在 64 位 Windows 上安装 zhiyin。',
    'Installed OR NOT LILTNEWER;已安装较新的 zhiyin。'
)
$components=@()
$registry=@()
$features=@()
$entries=@()
foreach($file in $Files){
    $directory=$folders[[IO.Path]::GetDirectoryName($file.Relative)]
    if(!$directory){throw "Invalid installation directory $($file.Relative)"}
    $id=$file.Id
    $guid=Get-LiltComponentId $file.Relative
    $baseName=[IO.Path]::GetFileName($file.Relative)
    if($baseName -in 'Lilt.exe','zhiyin.exe'){$main=$id}
    $shortName=$id+[IO.Path]::GetExtension($baseName)
    if($shortName.Length -gt $id.Length+4){$shortName=$id+'.dat'}
    $components+="C$id;$guid;$directory;260;;R$id"
    $registry+="R$id;1;Software\Lilt\OfflineInstaller;$guid;[ProductVersion];C$id"
    $features+="Offline;C$id"
    $entries+="$id;C$id;$shortName|$baseName;$($file.Length);;;512;$($file.Sequence)"
}
Import-LiltTable Component 'Component ComponentId Directory_ Attributes Condition KeyPath' 's72 S38 s72 i2 S255 S72' Component $components
Import-LiltTable Registry 'Registry Root Key Name Value Component_' 's72 i2 l255 L255 L0 s72' Registry $registry
Import-LiltTable FeatureComponents 'Feature_ Component_' 's38 s72' 'Feature_ Component_' $features
Import-LiltTable File 'File Component_ FileName FileSize Version Language Attributes Sequence' 's72 s72 l255 i4 S72 S20 I2 i2' File $entries
Import-LiltTable Media 'DiskId LastSequence DiskPrompt Cabinet VolumeLabel Source' 'i2 i4 L64 S255 S32 S72' DiskId @(
    "1;$($Files.Count);;#engine.cab;;"
)
Import-LiltTable Shortcut 'Shortcut Directory_ Name Component_ Target Arguments Description Hotkey Icon_ IconIndex ShowCmd WkDir' 's72 s72 l128 s72 s72 S255 L255 I2 S72 I2 I2 S72' Shortcut @(
    "LiltMenu;ProgramMenuFolder;ZHIYIN|zhiyin;C$main;[#$main];;zhiyin 语音翻译;;;;1;LiltInstall"
)
# Remove only empty folders owned by this package. Settings and recorded
# voices are in the separate LocalAppData\Lilt data directory.
$remove=$folders.Values|Sort-Object|ForEach-Object {"Empty$_;C$main;;$_;2"}
Import-LiltTable RemoveFile 'FileKey Component_ FileName DirProperty InstallMode' 's72 s72 L255 s72 i2' FileKey $remove
Import-LiltTable InstallExecuteSequence 'Action Condition Sequence' 's72 S255 I2' Action @(
    'FindRelatedProducts;NOT Installed;25','LaunchConditions;;100','CostInitialize;;800','FileCost;;900','CostFinalize;;1000',
    'InstallValidate;;1400','InstallInitialize;;1500','RemoveExistingProducts;NOT Installed;1501','ProcessComponents;;1600',
    'UnpublishFeatures;;1800','RemoveRegistryValues;;2600','RemoveShortcuts;;3200','RemoveFiles;;3500',
    'RemoveFolders;;3600','CreateFolders;;3700','InstallFiles;;4000','CreateShortcuts;;4500','WriteRegistryValues;;5000',
    'RegisterUser;;6000','RegisterProduct;;6100','PublishFeatures;;6300','PublishProduct;;6400','InstallFinalize;;6600'
)
Import-LiltTable AdminExecuteSequence 'Action Condition Sequence' 's72 S255 I2' Action @(
    'CostInitialize;;800','FileCost;;900','CostFinalize;;1000','InstallValidate;;1400','InstallInitialize;;1500',
    'InstallAdminPackage;;3900','InstallFiles;;4000','InstallFinalize;;6600'
)
