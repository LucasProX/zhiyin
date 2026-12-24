# zhiyin Windows x64 分发

在 Windows x64 上按[构建说明](../../README.md#从源码构建)准备语音资源，然后运行以下命令。

```powershell
cargo fetch --locked --manifest-path tools\launcher\Cargo.toml --target x86_64-pc-windows-msvc
pwsh -NoProfile -File .\tools\build-distribution.ps1
pwsh -NoProfile -File .\tools\build-distribution.ps1 -Format Msi
```

## 单文件 EXE

第一条构建命令生成 `dist/windows/zhiyin.exe` 和 `zhiyin.exe.sha256`。只需向用户分发这一份 EXE。它包含静态链接 C 运行库的 Rust 启动器、主程序、推理运行库和第三方许可。EXE 和 MSI 都不包含模型。启动器不更改系统默认设备，不注册开机启动或快捷方式。

- 启动器检测 WebView2 注册信息与 x64 语音引擎需要的 Visual C++ DLL。如缺失，用户可点「从微软下载」，运行官方安装程序后重新检测。
- 启动器只展开构建时写入清单的相对路径。它将内容流式写入当前用户的 `%LOCALAPPDATA%\zhiyin\Runtime`，逐文件校验大小和 SHA-256，完成后在同一文件系统内重命名。版本与内容摘要决定缓存目录。并发启动按包加锁，中断时不会将未完成的目录视为可用。
- 再次打开时会检查准备标记、文件大小和修改时间，并重新校验可执行文件、库和脚本。缓存缺失或损坏可从 EXE 重新展开。启动器会等到主窗口可见再退出。退出程序后可删除 EXE 及 Runtime 目录清理本地副本，设置与音色保存在其他目录。
- `--check-runtime` 仅报告两个运行库的检测结果。`--prepare-only` 展开或复用文件并输出 JSON。`--check-virtual` 和 `--check-catalog` 调用展开后的客户端做只读检查。这些选项都不打开麦克风。
- 只改启动器时，可以在准备过完整资源后执行 `pwsh -File tools/build-launcher.ps1`。改动主程序、资源、依赖或许可后应重新执行完整构建。仅需刷新压缩内容时可执行 `pwsh -File tools/package-adaptive.ps1 -Format Payload`。
- 生成新文件前会在独立的空白测试目录验证首开、缓存复用、逐文件摘要与引擎状态。构建需要 Windows SDK 的 `rc.exe` 位于 PATH 中。不要直接分发 `target/distribution/zhiyin.exe` 或 `target/launcher` 下的启动器。

## MSI 安装版

第二条构建命令生成 `dist/windows/zhiyin-1.1.0-windows-x64.msi` 和校验文件。应用按用户安装到 `%LOCALAPPDATA%\Programs\zhiyin`。安装结束后请从开始菜单打开 **zhiyin**。两个版本均未签名。升级前请退出知音。卸载后保留个人偏好、下载的语音组件、加密样音和单独安装的 VB-CABLE。

## 在游戏和聊天软件中使用

1. 双击 EXE 或从开始菜单打开已安装的知音。无需任何虚拟设备就能用「本机试听」。
2. 要把译音送给其他应用，电脑需先安装 [VB-CABLE](https://vb-audio.com/Cable/)。这部分由用户从厂商官网下载，安装驱动需要管理员确认。按厂商说明完成安装及必要的重启。检查 Windows 默认的麦克风和扬声器仍为原来的设备。
3. 点「开启翻译」，知音自动连接虚拟麦克风。在 Steam、游戏或通话软件的**输入设备**里选 **CABLE Output (VB-Audio Virtual Cable)**。扬声器或耳机仍用原来的设备。CABLE Input 是知音送入音频的播放端。
4. 平时传原声，按住翻译键说话，松开后才发送译音。录语音消息或使用游戏按键发言时，请把录音或发言通道保持到译音结束。目标软件如果仍然选择实体麦克风，就会收到原声。
5. 停止翻译或退出知音后，CABLE Output 不再收到知音的音频。需要直接通话时，在目标软件中选回原麦克风。

## 安装包内容

- 包含 `zhiyin.exe`、whisper.cpp、sherpa-onnx、ONNX Runtime、嵌入式 Python、SentencePiece 及随附许可。三个准备脚本使用 `-RuntimeOnly` 时只准备分发需要的文件。打包时再次筛选允许的文件，避免将开发用模型加入安装包。
- 所有输入语言共用约 191 MB 的 Whisper 和 Silero VAD。非英语目标再补充共享翻译引擎、相应文字模型和所需的发音组件。中文转英语的游戏报点（SenseVoice）和本人音色（Pocket TTS）分别由用户打开开关后选装。
- 下载器使用系统的 `curl.exe` 和 `tar.exe`，下载后检查 SHA-256，通过后放入 `%LOCALAPPDATA%\Lilt\packs`。EXE 和 MSI 共用这个目录。能找到 v1.0.0 旧版模型时，只读校验并复用匹配的数据文件。移除旧版后如缺少模型，在界面重新下载即可。
- 需要系统提供 WebView2 和 [Visual C++ x64 运行库](https://aka.ms/vc14/vc_redist.x64.exe)。可选翻译和语音组件在首次选择目标语言后确认下载。额外的本人音色模型由用户点击开关后确认下载。文件按固定摘要复核。详见[语言支持表](../../src/catalog.rs)和[语言包清单](../../src/packs.rs)。
- 安装包只使用标准 Windows Installer 操作，不安装 VB-CABLE、实体麦克风音效、设备助手、后台服务或证书，不改变系统默认音频设备。旧版实体麦克风方案见[技术归档](../../notes/实体麦克风方案归档.md)。

## 验收范围

构建时使用 `distribution` 功能集生成主程序和 Rust 依赖声明。添加 `-BuildOnly` 可以先生成 `target/distribution/zhiyin.exe`，然后单独打包。

```powershell
pwsh -NoProfile -File .\tools\package-adaptive.ps1 -Source distribution -PublicPreview -CheckAdminImage
```

脚本按 [Engine.sha256](Engine.sha256) 核对引擎资源，使用 Windows Installer 管理映像展开 MSI，复核文件数和每个文件的摘要，不执行安装。打包检查使用空白用户目录，确认初始状态没有模型，默认英语方向只需下载 190,970,585 字节。检查不会开麦、播放声音、下载模型或要求安装 VB-CABLE。

- `zhiyin.exe --check-virtual` 核对虚拟麦克风模式、引擎和虚拟线是否可用。未安装 VB-CABLE 时允许本机试听。
- `zhiyin.exe --check-catalog` 核对输入语言、输出语言及本人音色支持情况。
- 安装对应模型后，可在已展开的主程序上运行 `--check-languages`、`--check-voice-profile`、`--check-game-voice`，用合成样音检查翻译、音色和游戏术语。

这些检查不覆盖真实通话。实机验收时，在目标程序里用同一条录音依次检查原声、按住时的静音、松键后的译音及发送完成后的原声。
