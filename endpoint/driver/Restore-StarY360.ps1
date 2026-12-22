#Requires -Version 7.0
# Default invocation is read-only. Only the user-facing -Restore action can
# request a UAC transaction. No trust, audio-routing or service changes.
[CmdletBinding()]
param(
    [switch]$Restore,
    [switch]$DryRun,
    [Parameter(DontShow)][string]$ApprovedRun,
    [Parameter(DontShow)][string]$ApprovedUser,
    [Parameter(DontShow)][string]$ApprovedPlan
)
Set-StrictMode -Version Latest
$ErrorActionPreference='Stop'
if(!$IsWindows -or ![Environment]::Is64BitProcess -or ($DryRun -and $Restore)){throw '需要 Windows x64 PowerShell 7。只读检查和卸载请分开运行。'}
$user=[Security.Principal.WindowsIdentity]::GetCurrent()
$admin=[Security.Principal.WindowsPrincipal]::new($user).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if($admin -and $Restore -and (!$ApprovedRun -or $ApprovedUser -ne $user.User.Value)){
    throw '请用原桌面用户在普通窗口启动还原，并以同一用户确认 UAC。'
}
if($admin){$env:PSModulePath="$PSHOME\Modules;$([Environment]::SystemDirectory)\WindowsPowerShell\v1.0\Modules"}
$native=[Environment]::SystemDirectory
$windows=[Environment]::GetFolderPath('Windows')
$pnp=Join-Path $native 'pnputil.exe'
$repository=Join-Path $native 'DriverStore\FileRepository'
$qa=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\.local\endpoint-qa'))
$dll='lilt_capture_mfx_2.dll'
$clsid='{DC3B55CB-B040-45E3-8707-2BC829D7B1F4}'
$swc='SWC\VEN_LILT&CID_Y360_CAPTURE_MFX'
$hwid='USB\VID_0D8C&PID_0012&REV_0100&MI_00'
$voiceKey='{9e6136e0-57ab-4949-b57a-3627be142855},100'
$scope=Import-PowerShellDataFile -LiteralPath "$PSScriptRoot\StarY360Scope.psd1"
if($scope.extension.file -ne 'LiltY360Ext.inf' -or $scope.component.file -ne 'LiltCapture.inf' -or
   $scope.extension.sha -ne '4E4A043B91FC5289FB02A389F9F3BAC93BAB188157B60065C43B505FCD7F64FD' -or
   $scope.component.sha -ne 'FD5BB4D3825EFF05A7D7275EB3796EBDD90731E4BDD1B438B2827715DC5EFAC3'){
    throw '此还原工具仅适用于已验证的 Star Y360 0.3.0.2 开发版。'
}
function Read-LiltRestoreSource([string]$Name,[string]$Digest){
    $src=[IO.File]::ReadAllText((Join-Path $PSScriptRoot $Name)).Replace("`r`n","`n")
    if([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($src))) -ne $Digest){
        throw "$Name 已变化，停止还原。"
    }
    return $src
}
$inspect=[scriptblock]::Create((Read-LiltRestoreSource 'Inspect-StarY360.ps1' 'B1B2FFD18D7D7A329FE21E7883F8AC79B3503F7F0D56F7299D8B6814211926A7'))
. ([scriptblock]::Create((Read-LiltRestoreSource 'StarY360Roles.ps1' 'E4EE3A682F0FC73AB27D354308D303BF2B535B3E43F9E62EC86B2C279EBB2789')))
Add-Type -TypeDefinition (Read-LiltRestoreSource 'TrialAudioState.cs' '7278E8EE12778B176854B41974317BBB757B228ABA1A0AE5F24C819F16521846')
function Assert-LiltSystemTool([string]$Tool){
    $s=Get-AuthenticodeSignature -LiteralPath $Tool
    if($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notmatch '(^|, )O=Microsoft Corporation,'){throw '系统工具签名校验失败。'}
}
function Read-LiltRestoreRoles {
    $ids=[LiltTrialAudioState]::ReadRoleIds()
    if($ids.Count -ne 6){throw '未读取到六个默认音频角色。'}
    $i=0
    $rows=foreach($direction in 'input','output'){
        foreach($role in 'console','media','communications'){
            [pscustomobject]@{flow=$direction;role=$role;id=$ids[$i++]}
        }
    }
    $rows | ConvertTo-Json -Compress
}
function Get-LiltRestoreBlockers($Device){
    if(Get-Process -Name 'lilt*' -ErrorAction SilentlyContinue){'请先完全退出 Lilt，包括托盘中的 Lilt。'}
    if(![LiltTrialAudioState]::IsIdle($Device.CaptureId,$Device.RenderId)){'请先停止 Star Y360 的录音和播放，关闭正在占用它的应用。'}
}
function Get-LiltFileDigest([string]$Path){
    $item=Get-Item -LiteralPath $Path -Force
    if($item.PSIsContainer -or !$item.Length -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)){throw '文件缺失或存在链接，停止还原。'}
    return (Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash
}
function Get-LiltInstalledInf([string]$Part){
    $inf=$scope[$Part].file
    $expected=$scope[$Part].sha
    $size=(Get-Item -LiteralPath "$work\signed\$Part\$inf").Length
    foreach($file in (Get-ChildItem -LiteralPath "$windows\INF" -Filter 'oem*.inf' -File)){
        if($file.Name -match '^oem[0-9]+\.inf$' -and $file.Length -eq $size -and
            (Get-LiltFileDigest $file.FullName) -eq $expected){$file.Name}
    }
}
function Confirm-LiltPackage([string]$Part){
    $inf=$scope[$Part].file
    $cat=[IO.Path]::ChangeExtension($inf,'cat')
    $names=@(Get-LiltInstalledInf $Part)
    $stores=@(Get-ChildItem -LiteralPath $repository -Directory -Filter "$($inf)_amd64_*")
    if($names.Count -ne 1 -or $stores.Count -ne 1 -or $stores[0].LinkType){throw "$Part 没有唯一匹配的 OEM 包，或存在其他版本。"}
    $oem=$names[0]
    $entry=@($log | Where-Object {$_ -match '^PnPUtil /add-driver status=(0|3010) ' -and $_ -match [regex]::Escape($inf)})
    if($entry.Count -ne 1 -or $entry[0] -notmatch ('(?<![a-z0-9])'+[regex]::Escape($oem)+'(?![a-z0-9])')){throw "$Part 的 OEM 名和成功试装记录不符。"}
    $store=$stores[0].FullName
    $files=@($inf,$cat)
    if($Part -eq 'component'){$files+=$dll}
    foreach($name in $files){
        $copy=Get-LiltFileDigest "$work\signed\$Part\$name"
        if((Get-LiltFileDigest "$store\$name") -ne $copy){throw "$name 与已安装文件不符。"}
        # Inf2Cat's original CAT digest predates the local signature. Compare
        # the signed CAT directly to the installed CAT; never trust a receipt alone.
        if($name -ne $cat){
            $row=@($receipt.Files | Where-Object Path -eq "$Part\$name")
            if($row.Count -ne 1 -or $row[0].SHA256 -ne $copy){throw "$name 与构建清单不符。"}
        }
        if($name -eq $inf -and $copy -ne $scope[$Part].sha){throw "未审核的 $inf。"}
    }
    [pscustomobject]@{Published=$oem;Store=$store;CatHash=(Get-LiltFileDigest "$store\$cat")}
}
function Get-LiltPnpData([string]$Id,[string]$Name){
    (Get-PnpDeviceProperty -InstanceId $Id -KeyName "DEVPKEY_Device_$Name" -ErrorAction Stop).Data
}
function Assert-LiltCurrentBinding {
    # /uninstall can touch every device that uses a package. Refuse even a
    # disconnected second matching device or an ambiguous software component.
    $targets=@(Get-PnpDevice -Class MEDIA | Where-Object {
        $_.InstanceId -like 'USB\VID_0D8C&PID_0012&MI_00\*' -and
        (Get-LiltPnpData $_.InstanceId 'HardwareIds') -contains $hwid
    })
    if($targets.Count -ne 1 -or $targets[0].InstanceId -ne $live.Parent){throw 'USB 设备并非唯一或已发生变化。'}
    $children=@(Get-PnpDevice -Class AudioProcessingObject | Where-Object {
        (Get-LiltPnpData $_.InstanceId 'HardwareIds') -contains $swc
    })
    if($children.Count -ne 1 -or $children[0].Status -ne 'OK'){throw '未找到唯一运行中的 Lilt 录音组件。'}
    $id=$children[0].InstanceId
    $owner=@($live.FxValues | Where-Object Name -eq "$clsid,100")
    if($owner.Count -ne 1 -or $owner[0].Kind -ne 'String' -or $owner[0].Value -ne $id -or
       $id -notlike 'SWD\DRIVERENUM\{1048A388-F340-499B-9A3E-A8D4DC61BEFD}#LILTCAPTUREMFX&*' -or
       (Get-LiltPnpData $id 'Parent') -ne $live.Parent -or
       (Get-LiltPnpData $id 'DriverInfPath') -ne $component.Published -or
       (Get-LiltPnpData $id 'DriverVersion') -ne '0.3.0.2'){throw '录音端点、软件组件和 USB 父设备关联不符。'}
    $sub=Get-LiltPnpData $id 'Driver'
    if($sub -notmatch '^\{5989FCE8-9CD0-467D-8A6A-5419E31529D4\}\\\d{4}$'){throw '组件设备类不符。'}
    $reg=Get-Item -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Control\Class\$sub\Classes\CLSID\$clsid\InProcServer32"
    try {
        if($reg.GetValue('') -ne (Join-Path $component.Store $dll)){throw '当前 COM 组件未指向经核实的 DLL。'}
    } finally {$reg.Dispose()}
    # Without /drivers this lists only the actual function driver and its
    # associated extensions. Do not parse the localized display labels.
    $details=& $pnp /enum-devices /instanceid $live.Parent 2>&1
    $attached=[regex]::Matches(($details -join ' '),'(?i)\boem\d+\.inf\b')
    if($LASTEXITCODE -ne 0 -or $attached.Count -ne 1 -or $attached[0].Value -ne $extension.Published){
        throw '该 USB 设备的在用扩展与试装记录不一致。'
    }
}

Assert-LiltSystemTool $pnp
$work=[IO.File]::ReadAllText("$qa\last-trial.txt").Trim()
if(![IO.Path]::IsPathFullyQualified($work) -or [IO.Path]::GetDirectoryName($work) -ne $qa -or
   [IO.Path]::GetFileName($work) -notmatch '^test-[a-f0-9]{32}$'){throw '找不到本项目上一次试装目录。'}
$run=[IO.Path]::GetFileName($work).Substring(5)
foreach($dir in @($qa,$work,"$work\signed","$work\signed\component","$work\signed\extension")){
    if([IO.File]::GetAttributes($dir) -band [IO.FileAttributes]::ReparsePoint){throw '试装目录包含链接。'}
}
$log=@(Get-Content -LiteralPath "$work\status.log")
if([IO.File]::ReadAllText("$work\passed") -cne '1' -or [IO.File]::Exists("$work\failed") -or
    $log[-1] -cne 'TRANSACTION_END 0' -or $log -cnotcontains 'Live verification passed without temporary trust'){
    throw '上一次试装没有完整的成功记录。'
}
$receipt=Get-Content -LiteralPath "$work\signed\Verification.json" -Raw | ConvertFrom-Json
$original=Get-Content -LiteralPath "$work\before-device.json" -Raw | ConvertFrom-Json
$installed=Get-Content -LiteralPath "$work\after-device.json" -Raw | ConvertFrom-Json
$voice=@($original.FxValues | Where-Object Name -eq $voiceKey)
if(!$original.HardwareMatch -or $original.HardwareId -ne $hwid -or $original.PriorLiltInterface -or
   $original.EffectRegistered -or $original.EffectsDisabled -or !$original.VoiceClarityPresent -or
   $voice.Count -ne 1 -or $voice[0].Kind -ne 'String' -or $voice[0].Value -notlike 'SWD\DRIVERENUM\*#VocaEffectPack&*' -or
   !$installed.EffectRegistered -or $installed.Parent -ne $original.Parent -or
   $installed.KsInstance -ne $original.KsInstance -or $receipt.Files.Count -ne 5 -or $receipt.Profile -ne 'Star Y360 non-RAW MFX'){
    throw '硬件、原始 Voice Clarity 或安装快照不匹配。'
}
$extension=Confirm-LiltPackage 'extension'
$component=Confirm-LiltPackage 'component'
$live=& $inspect -ObserveTrial -ExpectedParent $original.Parent
if(!$live.PriorLiltInterface -or !$live.EffectRegistered -or $live.KsInstance -ne $original.KsInstance -or
   $live.HardwareId -ne $hwid -or $live.EffectsDisabled -or
   ($live.FxValues | ConvertTo-Json -Depth 6 -Compress) -ne ($installed.FxValues | ConvertTo-Json -Depth 6 -Compress)){
    throw '当前麦克风效果已变化，拒绝自动还原。'
}
Assert-LiltCurrentBinding
$roles=Read-LiltRestoreRoles
Assert-LiltStarRoles $live $live $roles $roles
$blockers=@(Get-LiltRestoreBlockers $live)
$facts=@($run,$extension.Published,$component.Published,$extension.CatHash,$component.CatHash,
    (Get-LiltFileDigest (Join-Path $component.Store $dll)),$live.Parent,$live.KsInstance,$roles)
$plan=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes(($facts -join '|'))))
if(!$Restore){
    [pscustomobject]@{DryRun=$true;Device=$live.DeviceName;Version='0.3.0.2';Extension=$extension.Published;
        Component=$component.Published;IntegrityVerified=$true;RolesChecked=6;Ready=($blockers.Count -eq 0);Blockers=$blockers}
    return
}
if($blockers.Count){if($admin){exit 22};throw ($blockers -join ' ')}
if(!$admin){
    $shell=Join-Path $PSHOME 'pwsh.exe'
    Assert-LiltSystemTool $shell
    Write-Host '将仅移除上次成功试装的 Lilt 录音组件和设备扩展。Star Y360 声音会短暂停顿。'
    $argsList=@('-NoProfile','-NonInteractive','-File',('"'+$PSCommandPath+'"'),'-Restore','-ApprovedRun',$run,
        '-ApprovedUser',$user.User.Value,'-ApprovedPlan',$plan)
    $child=Start-Process -FilePath $shell -ArgumentList $argsList -WorkingDirectory $native -Verb RunAs -WindowStyle Hidden -PassThru -Wait
    if($child.ExitCode -ne 0){
        $why=switch($child.ExitCode){
            21 {'设备、默认角色或安装包发生变化，未开始卸载。'}
            22 {'设备正忙，请退出 Lilt 并停止录音与播放后重试。'}
            23 {'Windows 要求重新启动。已停止进一步修改，请正常重启后检查设备状态。'}
            24 {'Windows 未完成两个包的精确卸载，请检查设备状态。'}
            25 {'未能确认原有音效或默认角色已恢复，请检查声音设置。'}
            default {'还原检查未通过或 Windows 拒绝了请求。请先运行只读检查。'}
        }
        throw $why
    }
    Write-Host '已移除 Lilt 开发版音效。已核对六个默认角色和原有 Voice Clarity 配置。'
    return
}
if($ApprovedRun -cne $run -or $ApprovedPlan -cne $plan){exit 21}

# The remaining code can run only in the explicitly requested UAC child.
# Open the exact, existing interface state. Never remove a device, change
# permissions, edit endpoint caches or touch MSFX and other effect stores.
function Clear-LiltTrialAssociation {
    $settings=& $inspect -ObserveTrial -ExpectedParent $live.Parent
    if($settings.KsInstance -ne $live.KsInstance){throw 'USB interface changed.'}
    if(!$settings.PriorLiltInterface){return}
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;
public static class LiltY360Interface {
    [DllImport("cfgmgr32.dll", EntryPoint="CM_Open_Device_Interface_KeyW", ExactSpelling=true, CharSet=CharSet.Unicode)]
    private static extern uint Open(string path, uint access, uint disposition, out SafeRegistryHandle key, uint flags);
    public static RegistryKey OpenExisting(string path) {
        // KEY_READ | KEY_WRITE, RegDisposition_OpenExisting.
        uint rc = Open(path, 0x2001f, 1, out SafeRegistryHandle handle, 0);
        if (rc != 0) throw new InvalidOperationException("Cannot open the original audio interface.");
        try { return RegistryKey.FromHandle(handle); }
        catch { handle.Dispose(); throw; }
    }
}
'@
    $baseKey=[LiltY360Interface]::OpenExisting($live.KsPath)
    try {
        $fx=$baseKey.OpenSubKey('FX',$true)
        if(!$fx){return}
        try {
            if($fx.ValueCount -ne 0 -or $fx.SubKeyCount -ne 1 -or $fx.GetSubKeyNames()[0] -ne '0'){throw 'Unrelated FX keys.'}
            $entry=$fx.OpenSubKey('0',$true)
            try {
                $expected=@{
                    '{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},0'='{DFF21BE1-F70F-11D0-B917-00A0C9223196}'
                    '{D04E05A6-594B-4FB6-A80D-01AF5EED7D1D},6'=$clsid
                    '{D3993A3F-99C2-4402-B5EC-A92A0367664B},6'=@(
                        '{C18E2F7E-933D-4965-B7D1-1EEF228D2AF3}','{98951333-B9CD-48B1-A0A3-FF40682D73F7}',
                        '{FC1CFC9B-B9D6-4CFA-B5E0-4BB2166878B2}','{4780004E-7133-41D8-8C74-660DADD2C0EE}')
                }
                if(!$entry -or $entry.ValueCount -ne 3 -or $entry.SubKeyCount){throw 'Unexpected FX shape.'}
                foreach($keyName in $expected.Keys){
                    $type=if($expected[$keyName] -is [array]){'MultiString'}else{'String'}
                    if($entry.GetValueKind($keyName) -ne $type -or
                       ($entry.GetValue($keyName) -join '|') -ne ($expected[$keyName] -join '|')){throw 'Effect values changed.'}
                }
                foreach($keyName in $expected.Keys){$entry.DeleteValue($keyName,$true)}
                if($entry.ValueCount -or $entry.SubKeyCount){throw 'Other effect data appeared.'}
            } finally {if($entry){$entry.Dispose()}}
            $fx.DeleteSubKey('0',$true)
            if($fx.ValueCount -or $fx.SubKeyCount){throw 'Other effect registrations appeared.'}
        } finally {$fx.Dispose()}
        $baseKey.DeleteSubKey('FX',$true)
    } finally {$baseKey.Dispose()}
}
function Confirm-LiltRestored {
    $end=[DateTime]::UtcNow.AddSeconds(45)
    do {
        try {
            $now=& $inspect -ObserveTrial -ExpectedParent $original.Parent
            $restored=Read-LiltRestoreRoles
            Assert-LiltStarRoles $live $now $roles $restored
            $voiceNow=@($now.FxValues | Where-Object Name -eq $voiceKey)
            if($now.PriorLiltInterface -or $now.EffectRegistered -or !$now.VoiceClarityPresent -or
               $now.EffectsDisabled -or $voiceNow.Count -ne 1 -or $voiceNow[0].Kind -ne $voice[0].Kind -or
               $voiceNow[0].Value -ne $voice[0].Value -or
               @($now.FxValues | Where-Object {$_.Name -notin @($voiceKey,'{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5')}).Count){
                throw 'Waiting for original Voice Clarity properties.'
            }
            return $true
        } catch {Start-Sleep -Milliseconds 750}
    } while([DateTime]::UtcNow -lt $end)
    return $false
}

try {
    $PSNativeCommandUseErrorActionPreference=$false
    foreach($part in 'extension','component'){
        $approved=if($part -eq 'extension'){$extension}else{$component}
        $actual=Confirm-LiltPackage $part
        if($actual.Published -ne $approved.Published -or $actual.Store -ne $approved.Store -or
           $actual.CatHash -ne $approved.CatHash){exit 24}
        if($part -eq 'extension'){
            Assert-LiltCurrentBinding
            if((Read-LiltRestoreRoles) -cne $roles){exit 21}
            if(@(Get-LiltRestoreBlockers $live).Count){exit 22}
        }
        $null=& $pnp /delete-driver $approved.Published /uninstall 2>&1
        if($LASTEXITCODE -eq 3010){exit 23}
        if($LASTEXITCODE -ne 0 -or @(Get-LiltInstalledInf $part).Count){exit 24}
    }
    if(@(Get-LiltInstalledInf 'extension').Count -or @(Get-LiltInstalledInf 'component').Count){exit 24}
} catch {exit 24}
try {
    $until=[DateTime]::UtcNow.AddSeconds(25)
    do {
        try {
            $stable=& $inspect -ObserveTrial -ExpectedParent $live.Parent
            if($stable.KsInstance -ne $live.KsInstance){throw 'Device changed.'}
            break
        } catch {
            if([DateTime]::UtcNow -ge $until){throw}
            Start-Sleep -Milliseconds 600
        }
    } while($true)
    Clear-LiltTrialAssociation
    if(!(Confirm-LiltRestored)){exit 25}
} catch {exit 25}
exit 0
