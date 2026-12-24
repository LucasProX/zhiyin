# 知音 zhiyin

**各说各的话，听懂彼此。**

知音是一款 Windows 游戏语音翻译工具。平时队友听到你的原声。按住鼠标侧键说话，松开后，知音把这句话翻译成你选的语言，再通过虚拟麦克风发给队友。识别、翻译和语音合成都在本机完成。

[**下载 zhiyin.exe（Windows x64，21.3 MB）**](https://github.com/LucasProX/zhiyin/releases/download/v1.1.0/zhiyin.exe) · [EXE 校验文件](https://github.com/LucasProX/zhiyin/releases/download/v1.1.0/zhiyin.exe.sha256) · [MSI 安装版（20.1 MB）](https://github.com/LucasProX/zhiyin/releases/download/v1.1.0/zhiyin-1.1.0-windows-x64.msi) · [产品主页与试听](https://lucasprox.github.io/zhiyin/) · [发布说明](https://github.com/LucasProX/zhiyin/releases/tag/v1.1.0) · [报告问题](https://github.com/LucasProX/zhiyin/issues)

> **v1.1.0 轻量版**　EXE 约 21.3 MB，MSI 约 20.1 MB，均不含预装模型。先选语言、按提示下载，再用「本机试听」试一句。要把声音发给 Steam、游戏或通话软件，请另装 [VB-CABLE 标准版](https://vb-audio.com/Cable/)，并在需要翻译的应用里选择 **CABLE Output (VB-Audio Virtual Cable)**。知音不会改变 Windows 默认音频设备。

<p align="center">
  <img src="assets/zhiyin-virtual.png" width="296" alt="知音主界面，可选择翻译方向与音色">
  &nbsp;
  <img src="assets/zhiyin-cable.png" width="296" alt="开启翻译后，提示在 Steam 或游戏中选择 CABLE Output">
</p>

## 第一次使用

1. 在 Windows 10 或 11 x64 上下载并双击 **zhiyin.exe**。首次启动会展开并校验约 50 MB 的应用文件。为应用预留约 100 MB 空间，另为所选模型和下载临时文件预留空间。以后双击同一份 EXE 即可。
2. 点「说」和「译成」选择语言，然后点「下载翻译组件」。确认清单和大小后再下载。下载完成后可用「本机试听」，不会自动开启麦克风。
3. 如果还没有 VB-CABLE，点「开启翻译」后可前往[厂商官网](https://vb-audio.com/Cable/)。下载并解压 Windows 驱动包，以管理员身份运行安装程序，重启后确认系统默认设备仍是常用麦克风和耳机。
4. 点「开启翻译」。知音会自动连接麦克风和虚拟线。在 Steam、游戏或通话软件的语音设置里，将**输入设备**选为 **CABLE Output (VB-Audio Virtual Cable)**。扬声器或耳机保持原来的选择。
5. 按住鼠标侧键 4 再说话，松开后发送译音。每句最长 15 秒，也可改用侧键 5 或 F8。黄色按钮收进托盘，红色按钮退出。

两个版本均未签名。请从 [GitHub Releases](https://github.com/LucasProX/zhiyin/releases) 获取文件并核对对应的 SHA-256。EXE 会检查 [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) 和 [Visual C++ x64 运行库](https://aka.ms/vc14/vc_redist.x64.exe)。如缺组件，请按提示完成微软官方安装程序，再点「重新检测」。

## 常见问题

**需要先装运行环境吗？** 先双击 EXE。缺少 WebView2 或 Visual C++ x64 时，按提示从微软安装后重新检测。无需另装 Python、Rust 或 CUDA。按需下载使用 Windows 自带的 `curl.exe` 和 `tar.exe`，需要能连接对应的模型来源。

**选 EXE 还是 MSI？** 只需选一个。EXE 直接启动，无需 Windows Installer，也不需要为知音本身提权。若希望使用开始菜单快捷方式及 Windows 卸载入口，可选 MSI 安装版。MSI 安装完成不会自动打开主界面，请在开始菜单搜索 `zhiyin`。

**对方仍然听到原声怎么办？** 打开知音的「麦克风状态」，查看接收程序正在使用哪个输入。直接使用实体麦克风的程序仍会收到原声。改选 CABLE Output 后，可在该程序内重新开始录音。

**语音消息为什么只有一段静音？** 请先在应用中开始录音，再按住翻译键说话。松开翻译键后，等知音发送完译音再结束录音。游戏如果需要按键发言，可在「语音与发言」中设置游戏发言键，等译音就绪后再按住该键发送。

**关闭知音后为什么没声音？** 关闭翻译或退出知音会停止向虚拟麦克风送音。要继续通话，可以在接收应用中切回原麦克风，或让知音保持开启，不按翻译键。

## 语言和本人音色

可选 **99 种输入语言、43 种输出语言**。支持中文名、当地名称和语言代码搜索。只有支持反向翻译的组合才可交换。99 种输入语言共用约 191 MB 的识别模型，切换输入无需重复下载。以英语为目标时默认使用系统发音。其他目标按需下载共用翻译引擎、对应文字模型和发音组件。已装组件会复用。中文和英语的默认发音需要相应 Windows 桌面语音。日语、希伯来语和马来语输出需要相应 Windows 系统语音。

[在目标语言列表里](assets/zhiyin-languages.png)可筛选「仅看支持本人音色」。英语、西班牙语、法语、德语、意大利语、葡萄牙语和荷兰语可共用一份样音。打开「本人音色」后按提示下载相应模型，自然朗读约 8 到 10 秒，试听并确认保存。合成失败、超时或接近静音时会改用默认音色并显示原因。

俄语、中文等标有「不支持本人音色」的目标直接使用默认发音，跳过本人音色模型。切回支持的语言后，保留之前的开关设置。非英语语言之间的翻译经英语中转。不同语言的识别和翻译质量有差异，可能读错方向、数量或人称。建议用常说的短句试听。

## 隐私与卸载

下载的模型独立保存在 `%LOCALAPPDATA%\Lilt\packs`，EXE 和 MSI 共用，升级应用不需重下。识别到 v1.0.0 本机已有模型时，会只读校验并复用可用文件。「游戏术语」中的中文报点模型仅在手动开启时下载。

只录制和使用自己的声音。只有点击「保存并开启」后，样音才会用 Windows 当前账户的 DPAPI 加密保存在本机。日常翻译不保存录音。下载组件时会连接指定的上游地址，不会发送样音或译文。模型装好后可以离线使用。

可在「我的音色」中删除样音。清理 EXE 版时，退出知音，删除下载的 EXE 和 `%LOCALAPPDATA%\zhiyin\Runtime` 文件夹。MSI 版可在 Windows「设置 → 应用」中卸载。两者均保留用户设置、语音包、加密样音和单独安装的 VB-CABLE。程序不会替换 Windows 默认音频设备。

## 从源码构建

在 Windows x64 上准备 Rust MSVC、Windows SDK、Visual C++ 构建工具和 64 位 PowerShell 7。以下命令在仓库根目录运行。模型和运行库按固定版本下载并校验，不放进 Git 仓库。

```powershell
cargo fetch --locked --target x86_64-pc-windows-msvc
cargo fetch --locked --manifest-path tools\launcher\Cargo.toml --target x86_64-pc-windows-msvc
pwsh -NoProfile -File .\tools\prepare-speech.ps1 -RuntimeOnly
pwsh -NoProfile -File .\tools\prepare-personal.ps1 -RuntimeOnly
pwsh -NoProfile -File .\tools\prepare-languages.ps1 -RuntimeOnly
pwsh -NoProfile -File .\tools\build-distribution.ps1
```

默认生成 `dist/windows/zhiyin.exe` 及校验文件。构建会使用独立测试目录，验证首次展开、逐文件 SHA-256、再次启动复用和只读设备检查。加 `-Format Msi` 可单独生成 MSI。`-BuildOnly` 只编译主程序，不能把这个小文件单独发给用户。用 `zhiyin.exe --check-runtime` 检查运行库，用 `zhiyin.exe --check-virtual` 检查引擎和虚拟设备。

[Windows 打包说明](tools/installer/README.md) · [语言包清单](src/packs.rs) · [虚拟麦克风原理](notes/虚拟麦克风.md) · [实体麦克风方案归档](notes/实体麦克风方案归档.md) · [翻译模型](notes/SpanishTranslation.md) · [西班牙语音色](notes/SpanishVoices.md)

## 使用许可

原创部分允许非商业使用、研究、修改和再分发，禁止未经授权的商业用途。详见 [LICENSE](LICENSE)。这是公开源码的非商业项目。第三方代码、模型和运行库各自遵循原有条款，见[语音引擎](LICENSE-SPEECH.txt)和[语音组件与署名](LICENSE-PERSONAL.md)。
