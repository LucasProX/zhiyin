# zhiyin Windows x64 安装包

在 Windows x64 上按[构建说明](../../README.md#从源码构建)准备语音资源，然后运行以下命令。

```powershell
pwsh -NoProfile -File .\tools\build-distribution.ps1
```

公开预览版的文件名是 `dist/windows/zhiyin-0.2.0-windows-x64.msi`。程序按用户安装到 `%LOCALAPPDATA%\Programs\zhiyin`，同时创建开始菜单快捷方式。MSI 使用标准 Windows Installer 操作，不注册音频组件、驱动、证书或后台服务。未签名。卸载会保留用户设置、下载的组件、样音和原有的麦克风音效。

## 预览版组成

- `zhiyin.exe`、配套的只读设备助手和独立兼容性检查器。
- Whisper、Silero VAD、SenseVoice、英语及西班牙语 Pocket TTS、中文及西班牙语文字模型、Python 嵌入运行时、SentencePiece 及随附许可。
- 预览包不内嵌微软 VC++ 运行库、CTranslate2 原生扩展及其依赖，也不内嵌 Piper 的西语音色和 eSpeak 数据。VC++ x64 运行库通过[微软官方安装程序](https://aka.ms/vs/17/release/vc_redist.x64.exe)提供。首次需要时在软件里确认下载 CTranslate2 或西语语音组件，下载文件按固定摘要复核。见[语言包清单](../../src/packs.rs)和[翻译脚本](../../src/translate_local.py)。

## 验收范围

构建入口核对 [Engine.sha256](Engine.sha256)，只复制清单内文件，运行时文件和应用程序目录分离。展开安装包时使用 Windows Installer 管理映像，逐一核对所有文件。测试借用临时目录中的配套组件模拟下载后的状态，不使用真人样音。合成样例和只读设备枚举不能证明游戏内送音可用。升级、卸载和全新机器的语音设备还需单独验收。

开发用完整离线包仍可通过 `package-adaptive.ps1` 生成，不作为公开预览版上传。该选项需要受支持的 VC++ 运行库来源，见[再分发说明](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files?view=msvc-170)。构建时可传入 `-RedistFolder` 指定目录。
