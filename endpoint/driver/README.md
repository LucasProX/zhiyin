# Star Y360 录音组件候选包

供 Windows 11 24H2 及更新版本的 x64 电脑进行本机开发验证。**构建生成的两个目录文件均未签名，不能据此确认已接入声卡。** 脚本只读设备信息、编译项目并生成私有候选目录。它不会安装、注册、启动音频流或切换默认设备。

## 重现

在 NewApp 根目录的 PowerShell 7 中运行。仅检查本机时执行第一行即可。

```powershell
& .\endpoint\driver\Inspect-StarY360.ps1 | Select-Object DeviceName, HardwareMatch, MixFormat, VoiceClarityPresent
if (Test-Path .\.local\env.ps1) { . .\.local\env.ps1 }
$candidate = & .\endpoint\driver\Build-StarY360.ps1
$candidate.Folder
```

构建脚本使用已核验的项目私有 WDK，分别执行 InfVerif /h 和 Inf2Cat /os:10_GE_X64。首次准备工具可能需要访问微软和 NuGet。构建时独立使用 `.local/y360-apo-target`，仅启用设备版本，并验证 DLL 能经 COM 类工厂创建、卸载，且绑定当前 USB 音频接口和桌面用户。结果在 `.local/y360-candidates/unsigned-*/` 下，以生成 Verification.json 表示本次检查完整结束。清单含两个子包中五个文件的 SHA-256。每次产生新目录，不会覆盖之前的结果。

**严禁公开或分发本机候选目录、设备版 DLL、构建缓存和包含设备标识的完整检查输出。** 上面的检查命令只显示摘要。完整结果中的 `CaptureId`、`RenderId`、`KsInstance` 和 `Parent` 属于本机。构建脚本把已核验的 USB 音频接口路径和当前桌面用户的安全标识符编入 DLL。Windows 在应用扩展或卸载时可能重建录音和播放端点。DLL 在初始化时核对接口路径、录音方向和麦克风节点，再用实时取得的录音端点 ID 建立连接。换用户或更换 USB 接口后需要重新核对并构建。公开源码和虚构测试数据不含这些本机标识。

## 只读签名验收

在上面的 PowerShell 会话中运行下列命令。指定的是含有 `Verification.json`、`extension` 和 `component` 的候选包根目录。

```powershell
& .\endpoint\driver\Test-SignedStarY360.ps1 -Folder $candidate.Folder
```

直接检查刚生成的包时，预期会收到两个 CAT 均为 `NotSigned` 的终止错误。脚本会拒绝缺失、额外、空白或重解析项目。构建和验收共用 `StarY360Scope.psd1` 中已审核的两个 INF 摘要。验收还会比对清单中的两个 INF 和 DLL 的 SHA-256。清单只记录构建时的文件，无法证明签名可信。签名会改变 CAT 的字节，因此验收以实际 CAT 的签名及其成员为准。若 DLL 本身也需要添加嵌入签名，须另行核对最终 DLL 和重新生成目录前的构建记录，否则验收会因摘要不符而终止。

两份 CAT 都通过本机信任检查后，脚本使用已安装且微软签名有效的 Windows SDK 10.0.26100.0 x64 [SignTool](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/signtool) 验证 CAT 签名。再使用默认驱动验证策略，指定 `/o 2:10.0.26100` 和对应的 `/c` 目录，逐一核验扩展 INF、组件 INF 和 DLL。任意验证失败或警告都会终止。全部通过时才会返回 `Verified = True`，并列出签名者、证书指纹和 CAT 摘要。脚本不会执行候选 DLL、下载工具、安装驱动或改动证书和音频设置。通过验收仍需另行确认硬件、安装授权和实机效果。

## 绑定范围

- 扩展仅匹配 `USB\VID_0D8C&PID_0012&REV_0100&MI_00`，保留微软原有的 wdma_usb.inf 与 usbaudio 服务。硬件 ID 可能被其他品牌复用。预检要求一台唯一匹配、状态正常且名称为 Star Y360 的实体设备，并要求它有且仅有一个录音端点和一个播放端点。脚本从该设备的子节点读取端点 ID，核对格式、父子关系、音频类别接口、物理节点及下列音效条件后才返回 `CaptureId`，不依赖系统默认输入设备。发现多个匹配设备时停止检查。
- 扬声器和麦克风使用同一个 KSCATEGORY_AUDIO GLOBAL 接口。扩展的 FX 关联只指定 KSNODETYPE_MICROPHONE。没有为播放节点、任意类别、系统 MSFX 或其他硬件设置值。预检发现既有自定义 FX、被禁用的系统效果或不符合核实结果的属性就停止。
- 设备属性中记录的引擎格式为 48 kHz 单声道 Float32，设备格式为 48 kHz 单声道 PCM16。本机初始化时，WASAPI 的 RAW 共享流协商为 48 kHz 单声道，普通共享流为 48 kHz 双声道。两种声道数都纳入了独立进程回读。候选包仅登记默认、通信、语音和媒体模式的录音 MFX。不同软件最终使用的模式由 Windows 和设备决定。RAW、独占或直接硬件读取不在覆盖范围。
- 组件标识为 `SWC\VEN_LILT&CID_Y360_CAPTURE_MFX`。组件使用设备范围内的 HKR COM 注册信息和 Driver Store 的目录 13，不替换实体设备驱动。两个 INF 的规范化 ASCII 文件有固定摘要。修改后需重新核对作用范围与 DLL 提供的属性，再刷新相应摘要。
- 实机试装后，四个微软内置播放配置仍然存在，普通及通信录音均报告 Lilt 为活跃效果。录音端未再关联之前的 Voice Clarity，原来协商为双声道的普通流变为单声道。参见[当前已知影响及测试边界](../README.md)。InfVerif 和 Inf2Cat 只验证配置和目录生成。

## 本机开发验证

`Test-StarY360OnDevice.ps1 -LocalTrial` 是对实体设备的安装测试，须有明确授权和管理员确认。它只对核验过的私有副本签名，签名后移除用户证书和私钥。试装期间临时信任相应公钥，在回读前撤销信任。脚本核对驱动仓库文件、实时端点及六个默认角色。只有回读通过才保留组件，失败时按本次记录回滚。设备版的数据传输和诊断都不包含原始麦克风录音。诊断只收集 Lilt 自身的初始化步骤编号、顺序及进程号，不改变系统音频保护。更新 DLL 时应一并更新版本、文件名和类标识，避免与运行中旧组件的加载路径重叠。

还原入口为 [Restore-StarY360.cmd](Restore-StarY360.cmd)。它会先确认设备空闲、上一次安装记录有效、系统中的组件和正在使用的扩展都与该次试装一致。在上述条件满足并确认 UAC 之后，仅卸载本次安装的两个包，核查关联项和此前的语音清晰度效果。不要删除 `.local/endpoint-qa/` 下的试装记录。直接运行 `Restore-StarY360.ps1 -DryRun` 只检查，不提权或卸载。

## 设计依据

微软的[音频处理模式](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/audio-signal-processing-modes)限定了 RAW 采集允许的处理。[APO 架构](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/audio-processing-object-architecture)说明同一模式的多个录音流可共用 MFX，EFX 则会影响 RAW。[组件化 APO 与节点匹配](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/implementing-audio-processing-objects)说明了设备关联、效果配置优先级和节点类别筛选。配置结构参照微软 [SysVAD 示例](https://github.com/microsoft/Windows-driver-samples/tree/main/audio/sysvad/TabletAudioSample)。
