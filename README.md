# 知音 zhiyin

**各说各的话，听懂彼此。**

知音是一款 Windows 游戏语音翻译工具。平时队友听到你的原声。按住鼠标侧键说话，松开后，知音把这句话翻译成你选的语言，再通过虚拟麦克风发给队友。识别、翻译和语音合成都在本机完成。

[**产品主页与语音试听**](https://lucasprox.github.io/zhiyin/) · [**下载 Windows x64 安装包**](https://github.com/LucasProX/zhiyin/releases/download/v1.0.0/zhiyin-1.0.0-windows-x64.msi) · [v1.0.0 发布说明](https://github.com/LucasProX/zhiyin/releases/tag/v1.0.0) · [SHA-256 校验文件](https://github.com/LucasProX/zhiyin/releases/download/v1.0.0/zhiyin-1.0.0-windows-x64.msi.sha256) · [报告问题](https://github.com/LucasProX/zhiyin/issues)

> **首次使用**　只想听翻译效果，打开「本机试听」即可。要把声音发给 Steam、游戏或通话软件，请另装 [VB-CABLE 标准版](https://vb-audio.com/Cable/)，并在需要翻译的应用里选择 **CABLE Output (VB-Audio Virtual Cable)**。知音不会改变 Windows 默认音频设备。

<p align="center">
  <img src="assets/zhiyin-virtual.png" width="296" alt="知音主界面，可选择翻译方向与音色">
  &nbsp;
  <img src="assets/zhiyin-cable.png" width="296" alt="开启翻译后，提示在 Steam 或游戏中选择 CABLE Output">
</p>

## 第一次使用

1. 在 Windows 10 或 11 x64 上安装知音，从开始菜单打开 **zhiyin**。安装包尚未签名，建议从本仓库的 [Releases](https://github.com/LucasProX/zhiyin/releases) 下载并核对 SHA-256。运行需要 [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) 和 [Visual C++ x64 运行库](https://aka.ms/vs/17/release/vc_redist.x64.exe)。
2. 点「说」和「译成」选择语言，按提示下载缺少的组件。先用「本机试听」试一句。
3. 如果还没有 VB-CABLE，点「开启翻译」后可前往[厂商官网](https://vb-audio.com/Cable/)。下载并解压 Windows 驱动包，以管理员身份运行安装程序，重启后确认系统默认设备仍是常用麦克风和耳机。
4. 点「开启翻译」。知音会自动连接麦克风和虚拟线。在 Steam、游戏或通话软件的语音设置里，将**输入设备**选为 **CABLE Output (VB-Audio Virtual Cable)**。扬声器或耳机保持原来的选择。
5. 按住鼠标侧键 4 再说话，松开后发送译音。每句最长 15 秒，也可改用侧键 5 或 F8。黄色按钮收进托盘，红色按钮退出。

## 常见问题

**对方仍然听到原声怎么办？** 打开知音的「麦克风状态」，查看接收程序正在使用哪个输入。直接使用实体麦克风的程序仍会收到原声。改选 CABLE Output 后，可在该程序内重新开始录音。

**语音消息为什么只有一段静音？** 请先在应用中开始录音，再按住翻译键说话。松开翻译键后，等知音发送完译音再结束录音。游戏如果需要按键发言，可在「语音与发言」中设置游戏发言键，等译音就绪后再按住该键发送。

**关闭知音后为什么没声音？** 关闭翻译或退出知音会停止向虚拟麦克风送音。要继续通话，可以在接收应用中切回原麦克风，或让知音保持开启，不按翻译键。

## 语言和本人音色

可选 **99 种输入语言、43 种输出语言**。支持中文名、当地名称和语言代码搜索。只有支持反向翻译的组合才可交换。输入和输出使用不同的模型，已安装的组件会复用。中文和英语的默认发音需要相应 Windows 桌面语音。日语、希伯来语和马来语输出需要相应 Windows 系统语音。

[在目标语言列表里](assets/zhiyin-languages.png)可筛选「仅看支持本人音色」。英语、西班牙语、法语、德语、意大利语、葡萄牙语和荷兰语可共用一份样音。打开「本人音色」后按提示下载相应模型，自然朗读约 8 到 10 秒，试听并确认保存。合成失败、超时或接近静音时会改用默认音色并显示原因。

俄语、中文等标有「不支持本人音色」的目标直接使用默认发音，跳过本人音色模型。切回支持的语言后，保留之前的开关设置。非英语语言之间的翻译经英语中转。不同语言的识别和翻译质量有差异，可能读错方向、数量或人称。建议用常说的短句试听。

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

上述命令在 `dist/windows/` 中生成虚拟麦克风版安装包。构建会将 MSI 展开到临时目录，复核文件，进行只读设备检查并用合成样例验证翻译。仅编译可传入 `-BuildOnly`，此时还需配套的引擎目录才能运行。用 `zhiyin.exe --check-virtual` 可只读检查引擎、当前声音来源、虚拟设备和录音程序。

[Windows 打包说明](tools/installer/README.md) · [语言包清单](src/packs.rs) · [虚拟麦克风原理](notes/虚拟麦克风.md) · [实体麦克风方案归档](notes/实体麦克风方案归档.md) · [翻译模型](notes/SpanishTranslation.md) · [西班牙语音色](notes/SpanishVoices.md)

## 使用许可

原创部分允许非商业使用、研究、修改和再分发，禁止未经授权的商业用途。详见 [LICENSE](LICENSE)。这是公开源码的非商业项目。第三方代码、模型和运行库各自遵循原有条款，见[语音引擎](LICENSE-SPEECH.txt)和[语音组件与署名](LICENSE-PERSONAL.md)。
