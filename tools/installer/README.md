# zhiyin Windows x64 安装包

在 Windows x64 上按[构建说明](../../README.md#从源码构建)准备语音资源，然后运行以下命令。

```powershell
pwsh -NoProfile -File .\tools\build-distribution.ps1
```

生成的正式版为 `dist/windows/zhiyin-1.0.0-windows-x64.msi`，同目录的 `.msi.sha256` 文件记录校验值。应用按用户安装到 `%LOCALAPPDATA%\Programs\zhiyin`，开始菜单中会出现 **zhiyin**。MSI 尚未签名。关闭正在运行的旧版再升级。卸载后保留个人偏好、下载的语音组件、加密样音及单独安装的 VB-CABLE。

## 在游戏和聊天软件中使用

1. 从开始菜单打开知音。无需任何虚拟设备就能用「本机试听」。
2. 要把译音送给其他应用，电脑需先安装 [VB-CABLE](https://vb-audio.com/Cable/)。这部分由用户从厂商官网下载，安装驱动需要管理员确认。按厂商说明完成安装及必要的重启。检查 Windows 默认的麦克风和扬声器仍为原来的设备。
3. 点「开启翻译」，知音自动连接虚拟麦克风。在 Steam、游戏或通话软件的**输入设备**里选 **CABLE Output (VB-Audio Virtual Cable)**。扬声器或耳机仍用原来的设备。CABLE Input 是知音送入音频的播放端。
4. 平时传原声，按住翻译键说话，松开后才发送译音。录语音消息或使用游戏按键发言时，请把录音或发言通道保持到译音结束。目标软件如果仍然选择实体麦克风，就会收到原声。
5. 停止翻译或退出知音后，CABLE Output 不再收到知音的音频。需要直接通话时，在目标软件中选回原麦克风。

## 安装包内容

- `zhiyin.exe`、Whisper、Silero VAD、SenseVoice、英语和西班牙语 Pocket TTS、中文和西班牙语文字模型、Python 嵌入运行时、SentencePiece 及随附许可。
- 需要系统提供 WebView2 和 [Visual C++ x64 运行库](https://aka.ms/vs/17/release/vc_redist.x64.exe)。可选翻译和语音组件在首次选择目标语言后确认下载。额外的本人音色模型由用户点击开关后确认下载。文件按固定摘要复核。详见[语言支持表](../../src/catalog.rs)和[语言包清单](../../src/packs.rs)。
- 安装包只使用标准 Windows Installer 操作，不安装 VB-CABLE、实体麦克风音效、设备助手、后台服务或证书，不改变系统默认音频设备。旧版实体麦克风方案见[技术归档](../../notes/实体麦克风方案归档.md)。

## 验收范围

构建时使用 `distribution` 功能集生成主程序和 Rust 依赖声明。添加 `-BuildOnly` 可以先生成 `target/distribution/zhiyin.exe`，然后单独打包。

```powershell
pwsh -NoProfile -File .\tools\package-adaptive.ps1 -Source distribution -PublicPreview -CheckAdminImage
```

脚本按 [Engine.sha256](Engine.sha256) 核对引擎资源，使用 Windows Installer 管理映像展开 MSI，复核文件数和每个文件的摘要，不执行安装。所有诊断在临时用户数据目录运行，不开麦、不播放、不要求安装 VB-CABLE。双向中西语测试在临时目录放入相应的可选组件。测试用的组件及样音不会进入安装包。

- `zhiyin.exe --check-virtual` 核对虚拟麦克风模式、引擎和虚拟线是否可用。未安装 VB-CABLE 时允许本机试听。
- `zhiyin.exe --check-catalog` 核对输入语言、输出语言及本人音色支持情况。
- `--check-languages`、`--check-voice-profile`、`--check-game-voice` 用合成样音检查翻译、音色和游戏术语。

这些检查不覆盖真实通话。实机验收时，在目标程序里用同一条录音依次检查原声、按住时的静音、松键后的译音及发送完成后的原声。
