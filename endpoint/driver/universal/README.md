# Lilt 通用录音组件的部署实验

这组文件只服务于 Windows x64 开发验证。默认操作读取录音设备和音效配置，不打开麦克风、不申请管理员权限、不加载 DLL。使用项目根目录下的 PowerShell 7 运行。

```powershell
pwsh -NoProfile -File .\endpoint\driver\universal\Set-LiltCapture.ps1 -Json
pwsh -NoProfile -File .\endpoint\driver\universal\Set-LiltCapture.ps1 -Restore -Json
pwsh -NoProfile -File .\endpoint\driver\universal\Test-CapturePlan.ps1
```

第一条列出当前活动的录音端点。第二条只列出通用版已记录的绑定及可否撤销。第三条只运行内存模拟，不加载 Windows 注册表后端。花再还在特定免提接口上登记了音效，第二条只反映端点记录，完整恢复请用下文的专用工具。可用 `-EndpointId` 加完整录音端点 ID（形如 `{0.0.1.00000000}.{…}`）查看某一项。设备标识属于本机信息，无需公开上传。

| 结果 | 含义 |
| --- | --- |
| `Candidate` | 静态检查未发现冲突，签名、文件、系统权限和音频回读都还需验证 |
| `Skipped` | 设备不匹配、已有音效、绑定归属不明或配置漂移，具体原因见 `Reason` |
| `Bound` | 注册和绑定记录相符，未确认 Windows 已经加载 |
| `WouldRestore` | 已记录的自有项目匹配，可以尝试撤销 |
| `Registered` / `Restored` | 配置变更已提交，仍需另行验证音频流 |

所有结果的 `GraphVerified` 均为 false。状态检查不能代替真实录音回读。

## 适配条件

- 目标位于 Windows 的录音设备集合，已激活。解析完整的 KS 路径和麦克风插孔类型，有线范围为 USB、HDAUDIO、INTELAUDIO 的标准话筒、阵列和耳麦节点。蓝牙范围需要匹配原生 BTHHFENUM 免提驱动、Wave 接口、耳麦节点与微软代理。此检查不要求有独立 RAW 通道。
- 有线输入只允许已经存在、增强未禁用且无已注册效果的端点音效存储。兼容精确匹配的现有话筒关联和数值为零的禁用标志。其他顶层音效或未知设置一律跳过，所有子项保持原样。跳过现有 Star Y360 专用组件、原厂效果、Voice Clarity、旧式效果与组合效果，不接管虚拟线或不匹配的蓝牙设备。
- 同一份 DLL 可关联多条独立绑定。安装一次只处理一个明确的录音端点。每条绑定保存本机控制台用户 SID、KS 路径、话筒类型和 DLL 指纹，未在 DLL 内写死用户或硬件。只启用默认、通信、语音和媒体四种模式，不接管 RAW 或独占录音。

## 蓝牙耳麦的录音端与播放端

检查器和新版助手区分两种原生免提录音端。专用麦克风节点 `KSNODETYPE_PERSONAL_MICROPHONE` 仍走原有的检查路径。对于本机 AirPods Pro 上出现的 `KSNODETYPE_HEADSET`，录音和播放端的接口路径及类别相同。只允许把 Windows 录音设备集合中的精确端点列为候选。需要有配对的播放端、匹配的驱动和容器、原微软代理及未被占用的 Wave 音效配置。

- 新版助手返回 `HeadsetCaptureOnly` 和 `CaptureEndpointOnly`。匿名报告的 `graphVerified` 仍为假。本机开发版没有为新设备提供签名安装组件。
- 适配策略仅允许尝试录音端。没有收到回调时撤销尝试，禁止新建、修改或删除共用 Wave 音效配置。旧版脚本缺少配对检查，因此返回 `HeadsetRequiresEndpointOnly` 并跳过。
- 本机的这副 AirPods Pro 已经通过独立的录音端试装和普通、通信共享录音回读。其余新耳麦仍须单独验证。检查器只报告静态登记状态，详见[本机验收](../../../notes/本机验收.md)。

## AirPods Pro 本机记录与恢复

本机运行过 `Test-HeadsetOnDevice.ps1`、`Invoke-HeadsetTrial.ps1` 和 `Set-HeadsetDuplex.ps1`。设备注册仅针对这一支麦克风、当前 Windows 账户和独立签名 DLL。保留微软原代理，新增的两个值为 MFX 类标识及支持的处理模式。直接登记后系统未加载音效，重新启用这一个逻辑录音端后才收到回调。没有重启免提硬件实例、整个蓝牙适配器、音频服务或电脑。签名私钥已销毁，临时证书信任已移除。勿重新导入测试证书。驱动更新、重新配对、重启及系统保护策略变化后都需要重新检查。

请保留 `.local/headset-trials/` 下的本机记录，其中包含设备标识，不能作为匿名报告发给他人。已同意的防卡顿选项保存在当前用户的 `%LOCALAPPDATA%\Lilt\hfp-duplex.txt`，只含配对端点及格式版本。应用根据精确端点、录音端绑定和当前接口进行核对，录音时只在免提播放端发送静音。单纯打开设置或检查器不会开麦或播放。关掉翻译后停止静音流。若系统自动选中其他端点，程序不会改回默认设备。此次试装经单独许可，只恢复了被 Windows 自动改选的通信默认项。单次解除麦克风静音和将输入音量设为 80% 也经单独许可，程序本身只读音量。

### 只读检查

在项目根目录、PowerShell 7 执行。该命令不会打开音频流、安装、卸载或提升权限。

```powershell
pwsh -NoProfile -File .\endpoint\driver\universal\Restore-Headset.ps1
```

`State=Installed` 和 `VerifiedTrialImage=True` 表示已核对本机成功记录、设备指纹、注册和文件签名。Lilt 正在运行时有线麦克风可能被占用，因此 `IdleAndNonDefault` 可能为假。只想保留原声时关闭翻译即可。

### 仅停用这副耳机的自动静音播放

退出 Lilt 后，在原账户的普通 PowerShell 7 中执行下方命令。它只会删除完全匹配的应用选项，不会更改驱动或音量。下次只有麦克风工作时，蓝牙录音可能再度停顿。如果有多个成功记录，须选择与当前耳机一致的那一份。重新启用时使用 `-Enable`，并保持耳机已连接。

```powershell
$ok = @(Get-ChildItem -LiteralPath .local\headset-trials -Directory | Where-Object {
    (Test-Path -LiteralPath "$($_.FullName)\passed") -and
    (Test-Path -LiteralPath "$($_.FullName)\status.log") -and
    (Get-Content -LiteralPath "$($_.FullName)\status.log") -contains 'TRANSACTION_END 0'
})
if ($ok.Count -ne 1) { throw '请先核对本机成功记录。' }
pwsh -NoProfile -File .\endpoint\driver\universal\Set-HeadsetDuplex.ps1 -Trial $ok[0].Name -Disable
```

### 明确要移除耳机音效时

先退出 Lilt 并停用上面的用户选项。保持 AirPods 已连接且空闲，停止其他录音和通话。只读检查必须显示正确的安装记录和空闲状态，且这副耳机不得是默认设备。以下命令在原账户的管理员 PowerShell 7 中执行，移除本机这副耳机的录音端关联及单独注册，并短暂刷新这个录音端。可选的 `-RecoverCommunications` 仅在此前三项录音和播放均为原 Star Y360 且 Windows 自动改选为这副耳机时，尝试恢复相应的两个通信角色。不会改动其他默认角色。

```powershell
pwsh -NoProfile -File .\endpoint\driver\universal\Restore-Headset.ps1 -Restore -RecoverCommunications
```

`Detached` 表示目标已恢复。若结果为 `DetachedImagePending`，说明登记已移除，系统可能仍占用未注册的文件。下次正常重启后先做只读检查，再用同一恢复命令清理匹配的旧文件。不要强制结束音频进程。恢复工具已在最终安装上进行只读验证，试装前几轮已实际回滚。最终这份可用安装按要求保留，没有在它上面实测完整卸载。

开发验收使用显式指定配对端点的回读命令，录音数据只用来计算静音、时钟及合成句子相关性。两进程测试 `verify_paired_passive_app` 在设备空闲且获授权时才可运行。它在录音应用启动后验证静音播放的进程归属、语音回读及关闭后的输入恢复。

## 花再本机试装与恢复

本机的 **花再 Halo Soundbar Hands-Free** 已通过普通和通信共享流回读。单独登记端点的 MFX 后，第一次测试没有收到音效回调，已撤销。最终只在这台设备的免提 Wave 接口添加匹配麦克风节点的 `FX\0`，同时保留原微软端点代理。原 `MSFX`、播放端音效和其他蓝牙设备均未写入。微软的 [APO 实现说明](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/implementing-audio-processing-objects)列出了设备接口效果的匹配优先级。

试装由 `Test-HaloOnDevice.ps1` 与 `Invoke-HaloTrial.ps1` 配合，限明确授权的开发验证。短期本机签名的私钥和临时信任均已清除。撤销信任后，不应为使旧证书重新显示受信任而重新导入它。普通 Windows 注册表事务读取曾返回错误 6801，花再试装使用限制写入路径、逐项撤销的 `TrialJournal`。这种补偿机制不能保证突然断电时原子恢复。不要把这个本机试装过程作为公开安装程序。

**只检查当前安装**时，在项目根目录运行以下命令。无需管理员权限，不开麦，不会卸载或重启设备。

```powershell
pwsh -NoProfile -File .\endpoint\driver\universal\Restore-Halo.ps1
```

`Mode=ReadOnly`、`State=Installed` 和 `VerifiedTrialImage=True` 表示工具识别了本机的完整安装。若花再忙碌，先结束使用花再的通话、录音或播放。检测到其他设备共用注册、文件指纹改变、设备重新枚举、微软代理变化或身份不符时，工具会停止。它要求保留本机 `.local/hfp-trials/` 下的成功记录，日志不应上传。

**仅当确定要移除花再组件时**，退出 Lilt，保持花再已连接且空闲。在原安装账户下通过 Windows 管理员确认打开 PowerShell 7，进入项目根目录后执行下方命令。该操作会短暂中断这台花再的免提音频。只想暂停翻译时，在 Lilt 内关闭即可。

```powershell
pwsh -NoProfile -File .\endpoint\driver\universal\Restore-Halo.ps1 -Restore
```

- 工具在两个受限撤销记录内检查并移除本次 Wave 关联、端点值和单一绑定及其自有注册。步骤失败时尝试逆序恢复。仅在确认没有其他注册使用它们时移除空的管理项。不会处理 Star Y360 专用组件。
- 只有在确认实例、设备容器、原生驱动、播放端和默认角色后，才使用 [PnPUtil](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-command-syntax) 刷新这一台花再的免提实例。不会重启蓝牙适配器、音频服务或电脑。
- 随后核实原生配置和默认角色，删除匹配的试装 DLL 与空目录。若 DLL 仍被系统占用，工具会保留文件并报告。下次正常重启后先做只读预览，确认 `Detached` 和 `WouldRemoveDetachedTrialImage` 再执行相同的恢复命令。不要强退音频进程。
- 当前成功安装已执行只读预览。联合恢复逻辑已经过内存模拟，之前的试装也曾在真机撤销。为保留当前可用组件，未在成功安装上执行这条卸载命令。

## 普通有线端点的开发接口

以下接口供已获授权的测试环境使用。花再应使用上面的专用恢复工具，直接撤销端点绑定可能留下 Wave 关联。

1. 开发者预置受信任且已嵌入 Authenticode 签名的通用设备 DLL 到固定位置 `%ProgramFiles%\Lilt\Audio\LiltCaptureUniversal.dll`。签名后通过独立的可信构建记录取得 SHA-256。脚本不复制组件、不接收任意 DLL 路径、不导入证书。拒绝路径重定向、非受保护目录、错误体系结构、实验宿主及专用版镜像。哈希用于锁定准确构建，通用标记只用来防止装错版本。
2. 经授权后，使用当前控制台账户本身的管理员令牌运行 `Set-LiltCapture.ps1 -EndpointId $id -Apply -ExpectedSha256 $pin`。不使用其他账户代为提升，不自动申请权限。每个目标独立提交，不能成批修改。安装器不重启音频服务、不更改默认设备、不覆盖现有注册项、不更改已有 ACL。
3. 写入采用 [Windows 注册表事务](https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-regopenkeytransactedw)。脚本在事务内重新取设备信息，仅给两个事先不存在的 MFX 属性写入 CLSID 与模式列表，原始状态均记录为“缺失”。关联记录在 `HKLM\SOFTWARE\Lilt\Capture\Bindings\{guid}`，与共享 COM、APO 注册及端点变更同时提交。失败时回滚，平台或访问权限不支持事务时直接中止。不会降低安全设置进行重试。
4. 注册不会强制中断已有通话。音频图重建后，再在授权的独立环境中验证真实录音客户端、按下时静音、译音回读、关闭直通以及系统音频状态。注册成功不能证明即时生效，音频图验证失败也不会触发后台自动修改。
5. 撤销前可运行 `Set-LiltCapture.ps1 -EndpointId $id -Restore` 预览。获得相同管理员权限后，使用 `-Restore -EndpointId $id -Apply` 只移除匹配记录的自有值。最后一条绑定撤销后连同共享类一起移除。无需加载或信任磁盘上的 DLL 即可撤销。保留预置文件和空的管理父目录，交给负责放置文件的程序清理。若 Windows 更新、拔插重建或其他程序改变了端点身份、绑定记录、原本写入的值或共享注册，脚本拒绝盲目删除。

这是一种试验性的逐端点注册方法。微软正式说明的[组件化 APO 设备安装](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/implementing-audio-processing-objects#componentized-apo-installation)采用设备关联的 INF。这里直接配置端点的方式尚未证明能在不同系统上可靠加载、跨升级保留，或与受保护音频图兼容。它不会替代现有 Y360 专用版或被当前桌面程序自动执行。

## 验证边界

内存测试覆盖两支麦克风共用注册、最后一条绑定撤销、原厂音效冲突、归属和接口变化、花再 Wave 与录音端点联合恢复，以及 180 个模拟中断点。真实录音验证和剩余限制详见[通用版记录](../../universal.md)。
