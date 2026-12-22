# Lilt · Star Y360 测试版

目标是让固定使用 Star Y360 的录音机和游戏在原输入上收到英语，免去逐个应用选择虚拟线。专用版与 0.2.0 独立构建，共用单实例保护。当前开发机已安装本机版录音组件。打开桌面「Lilt · Star Y360」或 `.local/star-target/release/lilt.exe`，等界面显示「原声直通」。录音机和游戏可以继续选 Star Y360。按住鼠标侧键 4 再开始说中文，说完松开，等英语发送完毕。未按键时原声直通。已在运行的录音应用如果仍绑定安装前的旧设备编号，请先关闭并重新打开它。

**本机实测**　普通录音与通信录音各自通过 48 kHz 单声道测试，按住期间每路至少验证了 4,800 帧静音，松开后收到顺序正确的三段标记。另一次同时开启 RAW、普通和通信录音流，以合成中文样例「左边有两个人，我们一起过去」驱动本地翻译和英语语音合成。普通和通信两路都通过了整句分段比对，未出现缓冲超限。连续两次开启和关闭应用音频模块后都释放了录音会话，并保持六个默认角色不变。未录制真人语音，未在游戏或 Windows 录音机中模拟用户按键。

**系统影响**　安装程序保留了原有 USB 音频驱动、播放设备和六个默认角色，Windows 重新生成了录音和播放端点的内部编号。当前录音端的普通共享流从双声道改为单声道，底层麦克风仍是单声道。原有 Windows 语音清晰度效果包未与 Lilt 同时加载。关闭或退出 Lilt 会释放麦克风并让录音原声直通，但设备组件保留，通话降噪和回声抑制可能与安装前不同。参见微软的[语音清晰度与设备音效说明](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/pkey-devices-audiodevice-microphone-eqcoefficientsdb)。

打开「本机试听」后，在 Lilt 窗口前台按住侧键或界面按钮，等显示「正在聆听」再说话。松开后只在本机播放英语。离开前台会取消这次试听。这个功能不会为其他程序静音，建议先退出通话。点击「试听示例」则只使用内置中文样例。

## 接入条件

应用先按 USB 硬件 ID、产品名、驱动服务和 RAW 能力找到唯一的 Star Y360。只有对应录音端存在预期的模式音效（MFX），而且控制端连续观察到实际音频回调，才会进入开启状态。检查失败不会切换默认设备、改应用偏好或自动启动虚拟线。连接活跃时，应用列表仅说明哪些程序打开了这个设备，无法逐个确认收到的内容。

根据微软的[音频处理模式](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/audio-signal-processing-modes)和 [APO 架构](https://learn.microsoft.com/en-us/windows-hardware/drivers/audio/audio-processing-object-architecture)，录音 RAW 路径应保留原始信号。这里选择在默认、通信、语音和媒体这四种非 RAW 模式处理。使用 RAW、独占、禁用音效或绕过 Windows 音频引擎的程序仍可能收到中文。选了另一只麦克风的程序也不会受影响。游戏自己的按键发言须开到英语播放完成。

## 工作方式

1. 应用开启后，在同一个实体端点上打开两条共享流。普通流维持音效运行，所有数据包直接释放。独立 RAW 流按音频时间戳截取按键区间，平时丢弃数据。
2. 按下侧键 4 时，控制线程先关闭各接入模式的原声，再开始截取短句。松手后保留约 45 毫秒静音，避免积压的音频包带出尾音。超出 15 秒或取消时丢弃当前短句，维持静音至松手。
3. 本地 Whisper 翻译一次，Windows 英语语音合成一次。音效组件在每个模式按各自的采样率和声道数读取相同的英语。松手恢复原声后继续说话，声音会与英语重叠。下一次按下会使过时的译音失效。
4. 控制线程退出、心跳超过约 500 毫秒或连接失效时，效果回到原声直通。此保护避免长期无声，也意味着失联时不再保证原声被拦截。
5. 仅经过合成的英语和控制状态进入跨进程共享区。原始中文只在本机应用和离线语音引擎的内存与管道间传递。设备版限定到本机的录音端和指定 Windows 用户，拒绝普通桌面程序创建的同名映射。不要公开分发这个设备 DLL。

## 复现

在 NewApp 根目录使用 PowerShell 7，先准备主项目的 Windows Rust 构建环境和离线语音引擎。以下命令不安装驱动。第一条默认使用内置样例，追加 `-CheckDevice` 可额外对实体设备做 WASAPI 初始化，不启动录音。

```powershell
.\tools\test-endpoint.ps1 -CheckDevice
cargo build --release --features star-pilot --locked --offline --target-dir .local/star-target
& .\.local\star-target\release\lilt.exe --check-star-y360 | ConvertFrom-Json
```

- 开发版使用同目录下的 `engine/`。自检运行本机的离线模型和 SAPI 合成，既不播放也不录音。检查结果中 `effectRegistered` 只表示注册项存在，`graphVerified` 在这个只读检查中始终为假。
- 两个独立测试进程使用 48 kHz 单声道和双声道加载实验 DLL。它们核对按住期间每帧静音、按键前后原声一致，以及英语与引擎合成结果逐样本一致。另有一次故意停止心跳的恢复测试。日志和合成样例位于 `.local/endpoint-qa/`。这些结果无法代替 Windows 录音机和游戏的实测。
- [设备包说明](driver/README.md)包含硬件范围、独立构建、WDK 校验与签名检查。应用包不会带出设备 DLL 或实验 DLL。[音效组件说明](apo/README.md)列出同一份 Rust 代码的两种构建方式。

## 验收与恢复

如需完全恢复安装前的音效，请退出 Lilt，停止 Star Y360 上的录音和播放，包括可能正在使用扬声器的动态壁纸。双击 [Restore-StarY360.cmd](driver/Restore-StarY360.cmd)，通过预检后由 Windows 请求管理员确认。它只处理此次成功试装且文件完全匹配的两个 Lilt 设备包。还原操作会短暂中断设备，Windows 可能再次生成新的端点编号。已有只读校验结果，尚未对当前保留的版本执行卸载。

若只想看状态，使用 PowerShell 7 运行 `./endpoint/driver/Restore-StarY360.ps1 -DryRun`。输出中的 `IntegrityVerified` 表示已核实安装身份，`Ready` 表示能否在当前音频使用状态下进行还原。

本机开发试装使用限时本机签名。签名后即删除私钥，在实机回读前已移除临时信任。此结果仅适用于本机当前环境，尚未验证重启或更换 USB 接口后的加载。设备安装记录和测试日志位于 `.local/endpoint-qa/`，请勿公开或提前删除。在其他电脑上试验前应先取得相应的[可信设备包签名](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/catalog-files)，再在获得安装授权的测试设备上验证。保留安装前的输入、输出、系统音效和设备包记录。只在确认音频引擎已经加载组件之后，用固定选择 Star Y360 的录音机与游戏同时验证原声、按键静音、英语、下一句、取消、程序失联及 USB 拔插。另行测试 Voice Clarity、扬声器、RAW 和独占录音。若有异常，停止 Lilt，按安装时记下的包身份撤销此次扩展和组件，保留系统 USB 音频驱动，再核对全部录音与播放角色。
