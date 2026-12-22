# zhiyin

**各说各的话，听懂彼此。**

zhiyin（知音）是一款面向 Windows 游戏语音的按键翻译工具。按住侧键说一句，松手后生成译音。语音识别、翻译和合成都在电脑上完成。支持中文、英语、西班牙语两两互译。

[下载 Windows x64 预览版](https://github.com/LucasProX/zhiyin/releases/tag/v0.2.0-preview.1) · [报告问题](https://github.com/LucasProX/zhiyin/issues) · [非商业使用许可](LICENSE)

> **请先确认麦克风支持范围。** 预览版可用于本机试听和设备检测。在游戏中沿用实体麦克风发送译音，需要该录音端已经安装并验证过兼容的音频处理组件（APO）。安装包不含面向新设备的受信任 APO。首次安装到新电脑时，不会自动接管游戏麦克风。

<p align="center">
  <img src="assets/zhiyin.png" width="322" alt="zhiyin 主界面，已接入麦克风时可选择翻译方向与音色">
  &nbsp;
  <img src="assets/zhiyin-pack.png" width="322" alt="缺失组件的下载确认界面">
</p>

## 开始使用

1. 在 Windows 10/11 x64 上安装 `zhiyin-0.2.0-windows-x64.msi`，从开始菜单打开 **zhiyin**。预览版尚未签名，请从本仓库 Releases 下载并核对 SHA-256。需要 [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) 和 [Microsoft Visual C++ x64 运行库](https://aka.ms/vs/17/release/vc_redist.x64.exe)。
2. 选择「说」和「译成」。首次译成中文需下载约 20 MB 的翻译引擎，首次译成西班牙语还需要约 21 MB 的默认语音。已经安装的组件会复用。中文和英语的默认发音需要相应的 Windows 桌面语音。
3. 先在「本机试听」用内置示例测试，或者按住鼠标侧键 4 说话，松开后听译音。快捷键可换成侧键 5 或 F8。每句最长 15 秒，整句结束后才开始翻译。
4. 打开「本人音色」后，自然朗读约 8 到 10 秒，试听并确认保存。英语和西班牙语共用这份样音。模型可能读错或漏词，合成后直接使用。合成失败、超时或接近静音时会改用默认音色并显示原因。
5. 在「偏好设置 → 设备检测与适配」查看设备。已完成适配的录音端在正常共享录音中平时传原声，按住翻译键时拦截本句。RAW、独占、关闭系统音效或未接入的录音程序仍可能收到原声。黄色按钮收进托盘，红色按钮退出。

中西互译会经英语中转。不同语言、声线和设备的效果会有差异。请先试听再用于实际对话。

## 隐私与卸载

只录制和使用自己的声音。只有点击「保存并开启」后，样音才会用 Windows 当前账户的 DPAPI 加密保存在本机。日常翻译不保存录音。下载组件时会连接指定的上游地址，不会发送样音或译文。模型装好后可以离线使用。

可在「我的音色」中删除样音。在 Windows「设置 → 应用」卸载时，用户设置、语音包及已保存的样音会保留。程序不会替换 Windows 默认音频设备。

## 从源码构建

在 Windows x64 上准备 Rust MSVC、Windows SDK、Visual C++ 构建工具和 64 位 PowerShell 7。以下命令在仓库根目录运行。模型和运行库按固定版本下载并校验，不放进 Git 仓库。

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
pwsh -NoProfile -File .\tools\prepare-speech.ps1
pwsh -NoProfile -File .\tools\prepare-personal.ps1 -WithCallouts
pwsh -NoProfile -File .\tools\prepare-languages.ps1
pwsh -NoProfile -File .\tools\build-distribution.ps1
```

安装包输出到 `dist/windows/`。构建会将 MSI 展开到临时目录，复核文件、进行只读设备检查，并用合成样例验证翻译。不会安装驱动或注册应用。仅编译可传入 `-BuildOnly`，此时还需配套的引擎目录才能运行。

[Windows 打包说明](tools/installer/README.md) · [语言包清单](src/packs.rs) · [音频处理架构](endpoint/universal.md) · [翻译模型](notes/SpanishTranslation.md) · [西班牙语音色](notes/SpanishVoices.md)

## 使用许可

原创部分允许非商业使用、研究、修改和再分发，禁止未经授权的商业用途。详见 [LICENSE](LICENSE)。这是公开源码的非商业项目。第三方代码、模型和运行库各自遵循原有条款，见[语音引擎](LICENSE-SPEECH.txt)和[语音组件与署名](LICENSE-PERSONAL.md)。
